use core::ptr;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, INVALID_HANDLE_VALUE, 
    WAIT_OBJECT_0, WAIT_TIMEOUT, WAIT_FAILED
};
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, VirtualQueryEx, VirtualProtectEx,
    MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, 
    PAGE_READWRITE, PAGE_EXECUTE_READ,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, CreateRemoteThread, WaitForSingleObject, GetExitCodeThread,
    PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, 
    PROCESS_VM_READ, PROCESS_VM_WRITE, LPTHREAD_START_ROUTINE,
};

// --- LOGGING ---
macro_rules! log_info { ($($arg:tt)*) => { println!("[INFO] {}", format_args!($($arg)*)) } }
macro_rules! log_success { ($($arg:tt)*) => { println!("[+SUCCESS] {}", format_args!($($arg)*)) } }
macro_rules! log_error { 
    // GetLastError bir FFI çağrısıdır, makro içinde her zaman unsafe kullanılmalıdır.
    ($msg:expr) => { eprintln!("[!ERROR] {} (Win32 Error: {})", $msg, unsafe { GetLastError() }) }
}

// --- RAII WRAPPERS ---
struct SnapshotHandle(isize);
impl Drop for SnapshotHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE { unsafe { CloseHandle(self.0) }; }
    }
}

struct ProcessHandle(isize);
impl Drop for ProcessHandle {
    fn drop(&mut self) {
        if self.0 != 0 { 
            unsafe { CloseHandle(self.0); }
            println!("[INFO] Process handle closed.");
        }
    }
}

struct ThreadHandle(isize);
impl Drop for ThreadHandle {
    fn drop(&mut self) {
        if self.0 != 0 { unsafe { CloseHandle(self.0) }; }
    }
}

struct RemoteMemory {
    process_handle: isize,
    address: *mut core::ffi::c_void,
}
impl Drop for RemoteMemory {
    fn drop(&mut self) {
        if !self.address.is_null() {
            unsafe {
                let status = VirtualFreeEx(self.process_handle, self.address, 0, MEM_RELEASE);
                if status != 0 { println!("[+SUCCESS] Remote memory released via RAII."); }
                else { eprintln!("[!ERROR] RAII Cleanup failed (Win32 Error: {})", GetLastError()); }
            }
        }
    }
}

// --- CORE LOGIC ---
fn get_process_id(name: &str) -> Result<u32, String> {
    unsafe {
        let snapshot = SnapshotHandle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
        if snapshot.0 == INVALID_HANDLE_VALUE { 
            return Err(format!("Snapshot failed. Win32 Error: {}", GetLastError())); 
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snapshot.0, &mut entry) != 0 {
            loop {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let pname = OsString::from_wide(&entry.szExeFile[..len]).to_string_lossy().into_owned();
                
                if pname.eq_ignore_ascii_case(name) {
                    return Ok(entry.th32ProcessID);
                }
                if Process32NextW(snapshot.0, &mut entry) == 0 { break; }
            }
        }
        Err(format!("Process '{}' not found.", name))
    }
}

fn verify_remote_allocation(handle: isize, addr: *mut core::ffi::c_void, size: usize, expected_prot: u32) -> bool {
    unsafe {
        let mut mbi: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let result = VirtualQueryEx(handle, addr, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>());
        
        if result == 0 {
            log_error!("VirtualQueryEx failed during verification");
            return false;
        }

        let is_committed = mbi.State == MEM_COMMIT;
        let has_prot = (mbi.Protect & expected_prot) != 0;
        let size_ok = mbi.RegionSize >= size;

        log_info!("Validation -> Commit: {}, Prot Match: {}, Size OK: {}", is_committed, has_prot, size_ok);
        is_committed && has_prot && size_ok
    }
}

fn main() {
    let target = "test.exe";
    let size = 4096;
    let payload: [u8; 2] = [0xEB, 0xFE];

    log_info!("Starting pipeline for: {}", target);

    let pid = match get_process_id(target) {
        Ok(id) => { log_success!("PID found: {}", id); id },
        Err(e) => { eprintln!("[!] {}", e); return; }
    };

    unsafe {
        let handle = ProcessHandle(OpenProcess(
            PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ, 
            0, 
            pid
        ));

        if handle.0 == 0 {
            log_error!("OpenProcess failed with minimal privileges");
            return;
        }

        let remote_addr = VirtualAllocEx(handle.0, ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if remote_addr.is_null() {
            log_error!("VirtualAllocEx failed");
            return;
        }

        let remote_mem = RemoteMemory { process_handle: handle.0, address: remote_addr };
        log_success!("Memory reserved at: {:p}", remote_mem.address);

        if !verify_remote_allocation(handle.0, remote_mem.address, size, PAGE_READWRITE) {
            log_error!("Initial memory state validation failed");
            return;
        }

        let mut written = 0;
        let w_status = WriteProcessMemory(handle.0, remote_mem.address, payload.as_ptr() as _, payload.len(), &mut written);

        if w_status != 0 && written == payload.len() {
            log_success!("Write confirmed.");

            let mut read_buf = [0u8; 2];
            let mut read_len = 0;
            let r_status = ReadProcessMemory(handle.0, remote_mem.address, read_buf.as_mut_ptr() as _, read_buf.len(), &mut read_len);

            if r_status != 0 && read_len == payload.len() && read_buf == payload {
                log_success!("Read-back verification PASSED.");

                let mut old_prot = 0;
                let p_status = VirtualProtectEx(handle.0, remote_mem.address, size, PAGE_EXECUTE_READ, &mut old_prot);

                if p_status != 0 && verify_remote_allocation(handle.0, remote_mem.address, size, PAGE_EXECUTE_READ) {
                    log_success!("Protection flipped to RX.");

                    log_info!("Executing remote thread...");
                    
                    let thread_start: LPTHREAD_START_ROUTINE = Some(core::mem::transmute(remote_mem.address));
                    
                    let h_thread = ThreadHandle(CreateRemoteThread(
                        handle.0, 
                        ptr::null(), 
                        0, 
                        thread_start, 
                        ptr::null(), 
                        0, 
                        ptr::null_mut()
                    ));

                    if h_thread.0 != 0 {
                        log_success!("Remote thread created.");
                        
                        let wait_result = WaitForSingleObject(h_thread.0, 2000);
                        match wait_result {
                            WAIT_OBJECT_0 => log_info!("Thread finished."),
                            WAIT_TIMEOUT => log_info!("Thread still running (Expected: 0xEB 0xFE)."),
                            WAIT_FAILED => log_error!("WaitForSingleObject failed"),
                            _ => log_info!("Wait result: 0x{:X}", wait_result),
                        }

                        let mut exit_code = 0;
                        if GetExitCodeThread(h_thread.0, &mut exit_code) != 0 {
                            log_info!("Thread exit code: 0x{:X}", exit_code);
                        } else {
                            log_error!("Failed to get exit code");
                        }
                    } else {
                        log_error!("CreateRemoteThread failed");
                    }
                } else {
                    log_error!("VirtualProtectEx or RX verification failed");
                }
            } else {
                log_error!("Read-back verification FAILED.");
            }
        } else {
            log_error!("WriteProcessMemory failed or partial");
        }
    }
}