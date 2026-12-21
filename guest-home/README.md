# Android Agent Home

Home screen opsional yang berjalan **di dalam Android pada emulator**, bukan
jendela pengelola di Linux. Tampilannya memakai artwork orisinal bertema
blueprint, jam, tanggal, dock, dan laci aplikasi yang bisa dicari. Ikon
sistem umum punya gaya yang seragam; aplikasi lain tetap memakai ikon
Android masing-masing.

## Bangun APK

Gunakan JDK 17 atau lebih baru, `zip`, dan Android SDK resmi yang sudah
memiliki Platform API 35 atau lebih baru dan Build Tools stabil. Script
tidak mengunduh SDK, menerima lisensi, atau memasang app sendiri.

```sh
ANDROID_HOME="$HOME/Android/Sdk" ./guest-home/build.sh
```

Output: `guest-home/build/android-agent-home.apk`. Biner ditandatangani
dengan kunci debug khusus Agent Home yang dibuat di
`$ANDROID_USER_HOME/agenthome-debug.keystore` (default `~/.android`), di luar
repo. Jaga kunci yang sama untuk pembaruan instalasi lokal. Ini bukan APK
rilis produksi. Untuk memilih versi SDK secara eksplisit, atur
`AGENT_HOME_COMPILE_API=35` dan `AGENT_HOME_BUILD_TOOLS` ke versi stabil
yang memang sudah terpasang.

## Coba di emulator

1. Pasang APK pada AVD pilihan melalui panel aplikasi atau drag-and-drop
   APK ke jendela Android Emulator.
2. Buka **Android Agent Home** dari daftar aplikasi untuk melihatnya tanpa
   mengganti Home bawaan.
3. Ketuk **Home options** lalu pilih **Android Agent Home** jika memang
   ingin menjadikannya launcher utama. Tekan Home untuk kembali. Aplikasi
   tidak meminta akses akun, internet, notifikasi, atau instalasi paket.
4. Untuk kembali, buka **Home options** → pilih launcher bawaan dari
   pengaturan Android. Memilih Home tidak menghapus data atau aplikasi.

Launcher mendata aktivitas yang memang muncul di laci aplikasi Android.
Ukuran dock menyesuaikan aplikasi yang ada pada image; Google Play tidak
dibundel. Sistem Android tetap menangani status bar dan navigasi.
