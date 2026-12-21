<div align="center">
  <img src="assets/keryx-android-dev.svg" width="92" height="92" alt="Ikon Keryx Android Dev">
  <h1>Keryx Android Dev</h1>
  <p><strong>Jalankan emulator Android di Linux tanpa membuka Android Studio.</strong></p>
  <p>Launcher mandiri • Google Play opsional • ADB dan Logcat</p>
  <p><a href="#instalasi">Instalasi</a> · <a href="#pakai-untuk-development">Development</a> · <a href="#jika-ada-masalah">Bantuan</a></p>
</div>

Keryx membuka **Android Emulator resmi dari Google** dari terminal atau menu aplikasi. Pakai AVD yang sudah ada, pilih mode Lite atau headless, lalu pasang dan debug aplikasi dari IDE atau ADB. Keryx bukan mesin virtualisasi baru dan tidak menjalankan daemon sendiri.

<!-- SCREENSHOT: sertakan hanya hasil tangkapan asli dan labeli batas pengujian. -->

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

Unduh [Command-line Tools resmi untuk Linux](https://developer.android.com/studio#command-tools). Ekstrak isi folder `cmdline-tools` sehingga `bin/sdkmanager` ada di `$HOME/Android/Sdk/cmdline-tools/latest/bin/`. Siapkan JDK yang kompatibel dengan versi Command-line Tools; jika `sdkmanager` tidak menemukan Java, atur `JAVA_HOME`.

```bash
export ANDROID_HOME="$HOME/Android/Sdk"
TOOLS="$ANDROID_HOME/cmdline-tools/latest/bin"
"$TOOLS/sdkmanager" --list | grep 'system-images;android-.*;google_apis_playstore;x86_64'
```

Pilih satu ID paket dari hasil di atas. Contoh di bawah menggunakan API 35: ganti nilainya jika API tersebut tidak tersedia atau aplikasi memerlukan API lain.

```bash
IMAGE='system-images;android-35;google_apis_playstore;x86_64'
"$TOOLS/sdkmanager" --licenses
"$TOOLS/sdkmanager" --install 'platform-tools' 'emulator' "$IMAGE"
"$TOOLS/avdmanager" create avd --name Dev_Play --package "$IMAGE"
```

Baca dan pilih sendiri lisensi yang diminta. Saat ditanya apakah ingin membuat profil perangkat keras khusus, masukkan `no` untuk memakai profil bawaan.

[Panduan sdkmanager](https://developer.android.com/tools/sdkmanager) · [Panduan avdmanager](https://developer.android.com/tools/avdmanager)

</details>

### 2. Ambil Keryx dan jalankan

```bash
git clone https://github.com/Maftuuh1922/keryx-android-dev.git
cd keryx-android-dev
chmod +x keryx-android setup-desktop.sh

./keryx-android doctor
./keryx-android list
./keryx-android run Dev_Play --lite
```

Ganti `Dev_Play` dengan nama persis dari `list`. Tanpa Git, pilih **Code → Download ZIP** di halaman repo dan jalankan baris mulai dari `chmod` di direktori hasil ekstrak.

**Lokasi SDK berbeda?** Jalankan `export ANDROID_HOME="/lokasi/sdk"` sebelum `doctor`. Lokasi standar yang dideteksi otomatis adalah `$HOME/Android/Sdk`; Keryx juga bisa menemukan `emulator` dan `adb` melalui `PATH`.

### 3. Tambahkan ke menu aplikasi (opsional)

```bash
./setup-desktop.sh install
```

Dengan Zenity terpasang, buka **Keryx Android Dev** dari menu aplikasi untuk memilih perangkat dan profil. Jika hanya mau mencoba dialog, gunakan `./keryx-android choose` dari terminal. Pintasan dipasang untuk akun pengguna saat ini, tanpa sudo. Hapus dengan `./setup-desktop.sh uninstall`; SDK dan AVD tidak ikut terhapus. Jika memakai SDK di lokasi khusus, pastikan `ANDROID_HOME` juga tersedia di sesi desktop, atau gunakan terminal.

## Pakai untuk development

| Opsi | Kapan dipakai |
| --- | --- |
| `run NAMA` | Standar: mengikuti konfigurasi AVD dengan pilihan GPU otomatis. |
| `--lite` | Meminta 2 vCPU dan RAM guest 2 GiB. Cocok sebagai titik awal ketika ingin membatasi alokasi, bukan batas total RAM host. |
| `--headless` | Tanpa jendela desktop; cocok untuk tes yang dikendalikan lewat ADB. |
| `--cold` | Tidak memuat snapshot lama. Bisa menyimpan snapshot baru saat keluar; tidak menghapus data AVD. |
| `--software` | Coba renderer perangkat lunak jika ada masalah GPU. Tidak menggantikan KVM. |

Gabungkan opsi bila perlu, misalnya `./keryx-android run Dev_Play --lite --headless`. Gunakan mode standar bila image atau beban pengujian memerlukan lebih banyak RAM.

**Build → pasang APK → baca log.** Dari proyek Android, buat APK debug dengan `./gradlew assembleDebug`. Setelah AVD selesai boot, buka terminal lain di direktori Keryx:

```bash
./keryx-android devices
./keryx-android install emulator-5554 "/lokasi/proyek/app/build/outputs/apk/debug/app-debug.apk"
./keryx-android logs emulator-5554 'ActivityManager:I' '*:S'
```

Gunakan serial emulator dengan status `device`. Perintah `install` dan `logs` meminta serial emulator secara eksplisit agar tidak salah arah ke ponsel fisik. Android Studio juga bisa memilih AVD yang sudah berjalan sebagai target **Run**. Untuk tes Gradle, jalankan `./gradlew connectedDebugAndroidTest` ketika hanya perangkat uji yang dimaksud tersambung. Hentikan mode headless dengan `adb -s emulator-5554 emu kill` memakai serial yang benar.

## Jika ada masalah

- **SDK atau AVD tidak ditemukan:** jalankan `./keryx-android doctor`, periksa `ANDROID_HOME`, dan pastikan AVD muncul di `./keryx-android list`.
- **KVM tidak bisa dipakai:** cek firmware dan izin `/dev/kvm` sesuai distro. Jika Linux dijalankan di VM, host perlu mendukung nested virtualization. Perangkat Android fisik bisa jadi alternatif untuk pengujian tanpa KVM.
- **Jendela kosong atau snapshot gagal:** tutup AVD, coba `--cold`. Jika masalah terkait driver grafis, coba `--software`; mode ini bisa lebih lambat.
- **Play Store tidak ada:** buat AVD baru dengan image **Google Play**; Keryx tidak menambahkan GApps ke AVD lama. Image Play resmi tidak mendukung `adb root`, dan aplikasi tertentu dapat menolak emulator.
- **Apakah semua laptop bisa?** Belum. ARM Linux, distro 32-bit, musl/Alpine, dan semua kombinasi GPU belum didukung atau diuji. Tidak ada klaim benchmark RAM/FPS. SDK dan image Google Play tidak dibundel; Keryx tidak berafiliasi dengan Google.

## Status pengujian

Tes otomatis menggunakan SDK, ADB dan Zenity tiruan untuk menguji peluncur asli, termasuk pilihan profil, filter log, penargetan emulator, dan APK dengan spasi pada nama berkas. Percobaan nyata memakai Android Emulator 37.3.10, ADB 37.0.3 dan AVD Google Play API 28 mencapai pemeriksaan awal emulator. **Boot penuh dan login Play Store belum terverifikasi** karena mesin uji tidak menyediakan KVM.

```bash
bash -n keryx-android && bash -n setup-desktop.sh
python3 tests/test_cli.py -v
```

[AVD dan Play Store](https://developer.android.com/studio/run/managing-avds) · [Opsi emulator resmi](https://developer.android.com/studio/run/emulator-commandline) · [ADB](https://developer.android.com/tools/adb)
