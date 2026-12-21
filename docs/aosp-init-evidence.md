# Bukti yang dicari: AOSP `init` tahap pertama

Target uji ini **AOSP Android 17 x86-64**, bukan AOSPA. Kernel dan ramdisk resmi Google dipakai sebagai **data guest**. Yang menjalankannya adalah VMM Rust proyek ini dengan KVM. Android Emulator, AVD, QEMU, dan runtime emulator pihak lain tidak dipasang atau dijalankan untuk bukti ini.

## Fixture dan asalnya

[Katalog SDK resmi Google](https://dl.google.com/android/repository/sys-img/android/sys-img2-3.xml) mendaftarkan `system-images;android-37.2;default;x86_64`, kanal stabil, revisi 8. [Arsip resmi `x86_64-37.2_r08.zip`](https://dl.google.com/android/repository/sys-img/android/x86_64-37.2_r08.zip) berukuran **1.122.332.599 byte** dengan SHA-1 katalog `68d95745ade605eebc270bf36df8cfc8a1219349`. Seluruh ZIP sudah cocok dengan hash resmi. SHA-256 yang dihitung pada arsip utuh adalah `8c64fba67c1ddd296c57fbe1ce2f487bafb99792ff28a10337b714a058113475`. Kedua bagian ramdisk berhasil didekompresi tanpa mengubah isi. `source.properties` menyebut revisi 8, tag `default`, dan ABI `x86_64`; `build.prop` mengidentifikasi Android 17, SDK utama 37, SDK penuh 37.2, dan `preview_sdk=0`.

| Data guest | Hasil pemeriksaan fixture |
| --- | --- |
| `x86_64/kernel-ranchu` | 23.749.632 byte. Kernel 6.12.81; boot flag `0xAA55`, `HdrS`, protokol boot x86 `0x020f`, `xloadflags=0x23`. SHA-256 `b044f78db74915d62f87d70824538e6061c923883c808af88b905af41cee12be`. Nama file tidak berarti host harus menggunakan Android Emulator. |
| `x86_64/ramdisk.img` | 2.327.818 byte, dua aliran LZ4 legacy berurutan (magic dalam byte `02 21 4c 18`). SHA-256 `a6ee489afea9e28428ceb83d8a0cb55e4ab08cfc755ae2d1f34aff35e1e55038`. |
| Ramdisk setelah dekompresi | Dua arsip CPIO `newc` berurutan, 3.667.712 dan 1.134.336 byte. Pertahankan keseluruhan **4.802.048 byte** tanpa repack. SHA-256 gabungan `f0af9dca8a9203ab5d2fa7fde7800027cd5877533f4e1048beefd6b6e689d274`. |
| `/init` di CPIO pertama | File biasa dengan bit eksekusi, ELF64 x86-64 statis tanpa `PT_INTERP`, 3.666.016 byte. SHA-256 `e41ea86f7ec9a396099d988459e2648d35345ca9bf48e4ac1d0058c7e386caa2`. Teks asli `init first stage started!` ada dalam biner. Tidak mengganti, menyisipkan wrapper, atau memodifikasi `/init`. |
| CPIO kedua dan parameter | Berisi `first_stage_ramdisk/fstab.ranchu`, daftar dan modul VirtIO, serta `system/bin/modprobe`. `x86_64/kernel_cmdline.txt` berisi `8250.nr_uarts=1 clocksource=pit`. Boot uji mengarahkan keluaran kernel ke COM1; `console=ttyS0,115200 loglevel=7` membantu membawa pesan `init` ke log serial. |

## Kriteria bukti boot

[Sumber AOSP `FirstStageMain`](https://android.googlesource.com/platform/system/core/+/refs/heads/main/init/first_stage_init.cpp) menyiapkan logging kernel lalu mengeluarkan `init first stage started!` dari proses Android, sebelum upaya mount sistem tahap pertama. [Protokol boot Linux x86](https://docs.kernel.org/arch/x86/boot.html) menentukan cara pemuat menyerahkan kernel dan initramfs. Bukti lulus adalah **pesan asli tersebut pada log serial guest dari mesin Rust/KVM**, dengan identitas fixture dan hasil uji tercatat. Keberadaan teks di file ELF atau keluaran host yang dibuat sendiri bukan bukti eksekusi guest.

Uji ini sengaja tidak menyediakan disk sistem/vendor. Setelah titik bukti, tahap mount dan tahap lanjut bisa gagal atau berhenti karena partisi guest tidak ada. Jangan melewati SELinux atau Verified Boot untuk mengubah hasil. Marker belum membuktikan Android selesai boot, muncul Home/GPU, APK berjalan, atau kompatibilitas AOSPA. Arsip SDK dan komponennya tetap tunduk pada lisensi Google; jangan membundelkannya dengan kode proyek.

## Hasil terverifikasi

[GitHub Actions run 50759552928](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50759552928) lulus pada Linux x86-64 dengan KVM. UART guest mencatat:

```text
[    0.781389] init: init first stage started!
```

Angka tersebut adalah timestamp kernel guest pada checkpoint, bukan waktu boot Android sampai siap digunakan. Mount sistem/vendor, second-stage init, framework, Home, input, APK, dan performa Android belum diuji. Tidak ada paket Android baru yang dirilis dari uji ini.
