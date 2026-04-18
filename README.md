# Process VirtualProtectEx

Process arası bellek manipülasyonu ve kod yürütme tekniklerini (code execution) simüle ediyor.

## Özellikler
- **Süreç Tespiti:** Hedef süreci isme göre tarar ve PID değerini alır.
- **Bellek Ayırma:** VirtualAllocEx ile hedef süreçte okuma-yazma (RW) yetkili bellek alanı açar.
- **Veri Yazma ve Doğrulama:** WriteProcessMemory ile payload yazar ve ReadProcessMemory ile bit seviyesinde doğrulama yapar.
- **Koruma Değişimi:** VirtualProtectEx kullanarak bellek izinlerini "Okunabilir/Yürütülebilir" (RX) moduna çeker.
- **Kod Yürütme:** CreateRemoteThread ile hedef süreç içerisinde belirtilen adresten yeni bir iş parçacığı başlatır.
- **RAII Güvenliği:** Snapshot, Process ve Thread handle'ları ile uzak bellek alanları RAII sarmalayıcıları sayesinde otomatik olarak temizlenir.

## Teknik Detaylar
- WinAPI etkileşimi için `windows-sys` kütüphanesi kullanılmıştır.
- Loglama işlemleri özel tanımlanmış makrolar (`log_info!`, `log_success!`, `log_error!`) üzerinden yürütülür.
- Hata yönetiminde `GetLastError` ile Win32 hata kodları raporlanır.

```bash
cargo run
