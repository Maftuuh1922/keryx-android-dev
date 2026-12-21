<div align="center">
  <img src="assets/keryx-android-dev.svg" width="92" height="92" alt="Ikon Android Agent for Linux">
  <h1>Android Agent for Linux</h1>
  <p><strong>Jalankan emulator Android di Linux tanpa membuka Android Studio.</strong></p>
  <p>Rust • Linux x86-64 • Google Play opsional • MCP lokal • MIT</p>
  <p><a href="#instalasi">Instalasi</a> · <a href="#pakai-untuk-development">Development</a> · <a href="#jika-ada-masalah">Bantuan</a></p>
</div>

Android Agent membuka **Android Emulator resmi dari Google** dari terminal atau menu aplikasi. Pilih Android Lite atau versi stabil terbaru, pasang APK debug, lalu cek Logcat atau uji UI lewat MCP lokal. Android Studio boleh ditutup setelah SDK siap. Launcher native ditulis dalam Rust tanpa crate eksternal. Tidak ada daemon Keryx; Android tetap berjalan di mesin emulator resmi.

### Uji nyata di cloud

<div align="center">
  <a href="docs/screenshots/cloud-launch-terminal.png"><img src="docs/screenshots/cloud-launch-terminal.png" width="590" alt="Log peluncuran Android Emulator resmi dan pemeriksaan KVM"></a>
  <a href="docs/screenshots/google-play-boot-splash.png"><img src="docs/screenshots/google-play-boot-splash.png" width="172" alt="Layar pembuka Android dari eksperimen tanpa KVM"></a>
</div>

**Kiri:** launcher menemukan image Google Play resmi. Boot standar berhenti karena KVM tidak tersedia. **Kanan:** eksperimen terpisah memakai emulasi CPU perangkat lunak mencapai layar pembuka Android, bukan Home atau login Play Store. Lihat [log uji](docs/cloud-kvm-test.txt).

## Instalasi

### 1. Siapkan SDK dan satu perangkat virtual

| Yang diperlukan | Keterangan |
| --- | --- |
| **Linux x86-64** | Target awal. Tidak harus Keryx Linux atau Arch. Gunakan Bash dan jalankan sebagai pengguna biasa, bukan root. |
| **KVM** | Aktifkan virtualisasi CPU di firmware (Intel VT-x atau AMD-V) dan pastikan pengguna bisa mengakses KVM. [Panduan Google untuk Linux](https://developer.android.com/studio/run/emulator-acceleration). |
| **Android SDK** | Pasang Android Emulator dan SDK Platform-Tools; sediakan ruang untuk image Android. Internet diperlukan saat mengunduh SDK dan image. |
| **Zenity** | Opsional, hanya untuk dialog pemilih dan pintasan desktop. Pasang dari repositori distro jika ingin fitur ini. |

**Paling mudah lewat [Android Studio](https://developer.android.com/studio):**

1. Buka **SDK Manager → SDK Tools**, centang **Android Emulator** serta **Android SDK Platform-Tools**, lalu klik **Apply**.
2. Buka **Device Manager → Create Virtual Device**. Pilih profil ponsel bertanda Play Store, lalu pilih system image **Google Play** dengan ABI **x86_64** dan API yang ingin diuji. Label **Google APIs** saja tidak berarti ada Play Store. Untuk uji tanpa layanan Google, pilih image AOSP terpisah.
3. Beri nama AVD, misalnya `Dev_Play`, lalu klik **Finish**. Setelah AVD dibuat, Android Studio boleh ditutup. AVD adalah profil perangkat virtual beserta image dan data aplikasinya.

<details>
<summary><strong>Alternatif: siapkan SDK dan AVD tanpa Android Studio</strong></summary>

Unduh [Command-line Tools resmi untuk Linux](https://developer.android.com/studio#command-tools). Ekstrak isi folder `cmdline-tools` sehingga `bin/sdkmanager` ada di `$HOME/Android/Sdk/cmdline-tools/latest/bin/`. Siapkan JDK yang kompatibel dengan versi Command-line Tools; jika `sdkmanager` tidak menemukan Java, atur `JAVA_HOME`. Command-line Tools baru bisa mengunduh Android CLI resmi saat pertama dipakai.

```bash
export ANDROID_HOME="$HOME/Android/Sdk"
TOOLS="$ANDROID_HOME/cmdline-tools/latest/bin"
"$TOOLS/sdkmanager" --list | grep -E 'system-images[;/]android-[0-9]+[;/]google_apis_playstore[;/]x86_64'
```

Pilih satu ID paket dari hasil di atas. Contoh di bawah menggunakan API 35: ganti nilainya jika API tersebut tidak tersedia atau aplikasi memerlukan API lain.

```bash
IMAGE='system-images;android-35;google_apis_playstore;x86_64'
"$TOOLS/sdkmanager" --install 'platform-tools' 'emulator' "$IMAGE"
"$TOOLS/avdmanager" create avd --name Dev_Play --package "$IMAGE"
```

Baca dan pilih sendiri lisensi yang diminta. Saat ditanya apakah ingin membuat profil perangkat keras khusus, masukkan `no` untuk memakai profil bawaan.

[Panduan sdkmanager](https://developer.android.com/tools/sdkmanager) · [Panduan avdmanager](https://developer.android.com/tools/avdmanager)

</details>

### 2. Ambil Android Agent dan jalankan

```bash
git clone https://github.com/Maftuuh1922/keryx-android-dev.git
cd keryx-android-dev
chmod +x keryx-android setup-avd.sh setup-desktop.sh

./keryx-android doctor
./keryx-android list
./keryx-android run Dev_Play --lite
```

Ganti `Dev_Play` dengan nama persis dari `list`. Tanpa Git, pilih **Code → Download ZIP** di halaman repo dan jalankan baris mulai dari `chmod` di direktori hasil ekstrak.

**Launcher native Rust.** Dengan Rust dan Cargo terpasang, build sekali:

```bash
cargo build --release --locked --manifest-path rust-cli/Cargo.toml
./rust-cli/target/release/android-agent doctor
./rust-cli/target/release/android-agent list
./rust-cli/target/release/android-agent run Dev_Play --lite
```

Gunakan nama AVD yang muncul dari perintah `list`. Launcher Rust mendukung perintah yang sama seperti skrip Bash. Skrip Bash di atas tetap tersedia bila kamu tidak ingin memasang toolchain Rust. Ukuran launcher rilis x86-64 pada build uji sekitar 347 KiB; itu bukan ukuran emulator atau RAM Android.

**Belum punya AVD?** Jika SDK Command-line Tools dan JDK sudah siap, jalankan:

```bash
./setup-avd.sh
```

- **Lite:** mengutamakan Android 11/API 30. Jika tidak tersedia, pilih image Google Play x86_64 dengan API paling rendah yang tersedia mulai API 28. Jalankan perintah `--lite` yang ditampilkan setelah setup.
- **Terbaru:** memilih API stabil tertinggi yang punya image Google Play x86_64 di katalog SDK. Gunakan ini untuk menguji API baru atau aplikasi dengan versi minimum Android lebih tinggi.

Setup menampilkan API, paket, dan nama AVD sebelum meminta konfirmasi. Lisensi tetap ditangani langsung oleh SDK Google. AVD yang sudah ada tidak ditimpa. Mode Lite mengubah alokasi saat diluncurkan dengan `--lite`, bukan membuat jaminan bahwa semua aplikasi lebih cepat.

**Lokasi SDK berbeda?** Jalankan `export ANDROID_HOME="/lokasi/sdk"` sebelum setup atau `doctor`. Lokasi standar adalah `$HOME/Android/Sdk`; launcher bisa menemukan `emulator` dan `adb` melalui `PATH`.

### 3. Tambahkan ke menu aplikasi (opsional)

```bash
./setup-desktop.sh install
```

Dengan Zenity terpasang, buka **Android Agent for Linux** dari menu aplikasi untuk memilih perangkat dan profil. Jika hanya mau mencoba dialog, gunakan `./keryx-android choose` dari terminal. Pintasan dipasang untuk akun pengguna saat ini, tanpa sudo. Hapus dengan `./setup-desktop.sh uninstall`; SDK dan AVD tidak ikut terhapus. Jika memakai SDK di lokasi khusus, pastikan `ANDROID_HOME` juga tersedia di sesi desktop, atau gunakan terminal.

## Pakai untuk development

| Opsi | Kapan dipakai |
| --- | --- |
| `run NAMA` | Standar: mengikuti konfigurasi AVD dengan pilihan GPU otomatis. |
| `--lite` | Meminta 2 vCPU dan RAM guest 2 GiB. Cocok sebagai titik awal ketika ingin membatasi alokasi, bukan batas total RAM host. |
| `--headless` | Tanpa jendela desktop; cocok untuk tes yang dikendalikan lewat ADB. |
| `--cold` | Tidak memuat snapshot lama. Bisa menyimpan snapshot baru saat keluar; tidak menghapus data AVD. |
| `--software` | Coba renderer perangkat lunak jika ada masalah GPU. Tidak menggantikan KVM. |

Gabungkan opsi bila perlu, misalnya `./keryx-android run Dev_Play --lite --headless`. Gunakan mode standar bila image atau beban pengujian memerlukan lebih banyak RAM.

**Build → pasang APK → baca log.** Dari proyek Android, buat APK debug dengan `./gradlew assembleDebug`. Setelah AVD selesai boot, buka terminal lain di direktori repo:

```bash
./keryx-android devices
./keryx-android install emulator-5554 "/lokasi/proyek/app/build/outputs/apk/debug/app-debug.apk"
./keryx-android logs emulator-5554 'ActivityManager:I' '*:S'
```

Gunakan serial emulator dengan status `device`. Perintah `install` dan `logs` meminta serial emulator secara eksplisit agar tidak salah arah ke ponsel fisik. Android Studio juga bisa memilih AVD yang sudah berjalan sebagai target **Run**. Untuk tes Gradle, jalankan `./gradlew connectedDebugAndroidTest` ketika hanya perangkat uji yang dimaksud tersambung. Hentikan mode headless dengan `adb -s emulator-5554 emu kill` memakai serial yang benar.

## Uji aplikasi dengan agen (opsional)

[MCP lokal](mcp/README.md) memberi agen alat untuk mencoba UI aplikasi debug pada satu AVD lokal. Alur singkat: buat APK → jalankan AVD dan pasang APK → ambil screenshot → tap atau swipe untuk mencoba skenario → ambil screenshot lagi dan cek Logcat. Pakai AVD tes tanpa akun pribadi dan aktifkan screenshot hanya jika dibutuhkan. Launcher juga tetap berfungsi tanpa MCP.

## Jika ada masalah

- **SDK atau AVD tidak ditemukan:** jalankan `./keryx-android doctor`, periksa `ANDROID_HOME`, dan pastikan AVD muncul di `./keryx-android list`.
- **KVM tidak bisa dipakai:** cek firmware dan izin `/dev/kvm` sesuai distro. Jika Linux dijalankan di VM, host perlu mendukung nested virtualization. Perangkat Android fisik bisa jadi alternatif untuk pengujian tanpa KVM.
- **Jendela kosong atau snapshot gagal:** tutup AVD, coba `--cold`. Jika masalah terkait driver grafis, coba `--software`; mode ini bisa lebih lambat.
- **Play Store tidak ada:** buat AVD baru dengan image **Google Play**; Android Agent tidak menambahkan GApps ke AVD lama. Image Play resmi tidak mendukung `adb root`, dan aplikasi tertentu dapat menolak emulator.
- **Apakah semua laptop bisa?** Belum. ARM Linux, distro 32-bit, musl/Alpine, dan semua kombinasi GPU belum didukung atau diuji. Tidak ada klaim benchmark RAM/FPS. SDK dan image Google Play tidak dibundel; proyek ini tidak berafiliasi dengan Google.

## Status pengujian

Tes otomatis menggunakan SDK, ADB dan Zenity tiruan untuk menguji peluncur asli, termasuk pilihan profil, filter log, penargetan emulator, dan APK dengan spasi pada nama berkas. Percobaan nyata memakai Android Emulator 37.3.10, ADB 37.0.3 dan AVD Google Play API 28 mencapai pemeriksaan awal emulator. **Boot penuh dan login Play Store belum terverifikasi** karena mesin uji tidak menyediakan KVM.

```bash
bash -n keryx-android && bash -n setup-avd.sh && bash -n setup-desktop.sh
python3 -m unittest discover -s tests -v
cargo test --locked --manifest-path rust-cli/Cargo.toml
python3 rust-cli/test_contract.py
```

[AVD dan Play Store](https://developer.android.com/studio/run/managing-avds) · [Opsi emulator resmi](https://developer.android.com/studio/run/emulator-commandline) · [ADB](https://developer.android.com/tools/adb)


## Lisensi

Source code dan dokumentasi asli proyek ini memakai [MIT](LICENSE). Lisensi ini tidak meliputi Android SDK, Android Emulator, image Google Play, atau merek dan visual pihak ketiga yang tampil dalam screenshot pengujian.
