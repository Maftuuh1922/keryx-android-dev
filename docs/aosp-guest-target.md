# Target sistem guest: AOSP x86-64

**Android Open Source Project dari Google**, bukan Paranoid Android. Ini pilihan sistem di dalam VM. Runtime host tetap Android Agent Native VMM: Rust memakai KVM Linux langsung, tanpa AVD, Google Android Emulator, QEMU, crosvm, Waydroid, atau host launcher Cuttlefish.

## Referensi dan batas

- Google menyediakan definisi produk virtual x86-64 `aosp_cf_x86_64_phone`. Gunakan [konfigurasi guest resminya](https://android.googlesource.com/device/google/cuttlefish/+/36ef482ba3f1780354b3362d35ba3187a2da55c8/vsoc_x86_64/phone/aosp_cf.mk) untuk memeriksa antarmuka perangkat, bukan sebagai klaim bahwa image itu bisa langsung boot di VMM lain.
- [Image GSI](https://source.android.com/docs/core/tests/vts/gsi) hanya mencakup sistem generik. Ia tidak menyediakan dukungan vendor, kernel dan driver yang cocok untuk setiap papan virtual. Untuk port, pin revisi AOSP, buat definisi produk yang sesuai, dan uji kecocokan kernel, ramdisk, partisi, serta HAL.
- [Google Play/GMS terpisah dari AOSP](https://source.android.com/docs/security/overview/reports/Google_Android_Enterprise_Security_Whitepaper_2020.pdf#page=19). Image awal menargetkan komponen terbuka yang lisensinya sudah ditinjau.

## Urutan pembuktian

1. Kernel/ramdisk AOSP x86-64 menjalankan `init` dengan log serial, tanpa menyatakan sistem sudah mencapai Home.
2. Perangkat blok virtual dan konfigurasi vendor memungkinkan mount partisi serta Android services berjalan, dengan SELinux dan Verified Boot sesuai target.
3. Hubungkan jalur tampilan 2D dan masukan guest. Bukti boot penuh: identitas build AOSP, `sys.boot_completed=1`, Home asli tampil, tap atau geser berhasil.
4. Uji APK yang ditandatangani dan ukur waktu cold boot, RAM host, serta latensi input pada profil tetap. Boot Debian bukan pengganti bukti AOSP atau pengukuran Android.

Fixture Android 17 resmi sudah mencapai [`init` tahap pertama](aosp-init-evidence.md) dan membuktikan mount [`/metadata`, `/system`, dan `/vendor`](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50770181865). Ini tidak membuktikan boot selesai atau Home berfungsi. [Kontrak penyimpanan guest](aosp-storage-contract.md) menjelaskan pekerjaan yang memisahkan verifikasi disk Linux dari mount partisi AOSP.
