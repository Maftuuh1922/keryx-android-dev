# Milestone runtime Android native: dari serial ke AOSP

Target: VMM Rust independen untuk host Linux x86-64. Runtime membuka `/dev/kvm` untuk menjalankan instruksi guest dengan virtualisasi CPU; kode kita sendiri menyiapkan mesin virtual, memuat guest, mengelola memori dan menangani perangkat serta siklus hidup VM. KVM adalah antarmuka kernel, bukan aplikasi emulator terpisah. Tahap awal tidak menyediakan penerjemahan CPU lintas arsitektur atau jalur software saat KVM tidak tersedia. [Dokumentasi API KVM](https://docs.kernel.org/virt/kvm/api.html)

## Target guest

**AOSP (Android Open Source Project)** adalah target guest. Pakai Android sumber terbuka dari Google, bukan Paranoid Android; lihat [peta target x86-64](aosp-guest-target.md). Google Play/GMS tidak dibundel. Definisi produk upstream jadi referensi perangkat, bukan bukti kompatibilitas dengan VMM kita. [Sumber AOSP](https://source.android.com/docs/setup/about)

## Urutan dan bukti yang dicari

| Tahap | Kerjakan | Bukti lulus |
| --- | --- | --- |
| **1. Guest instruksi tetap** | Buat satu VM dan vCPU, petakan RAM guest, jalankan byte instruksi tes yang tetap, tangani I/O port dan hentikan VM saat guest `HLT`. | Jalankan pada host dengan KVM; keluaran I/O dan alasan keluar cocok dengan fixture. Ini bukan bukti boot Linux atau Android. |
| **2. Linux dengan initramfs** | Tambah pemuat kernel x86-64: `boot_params`, peta memori, argumen kernel, alamat initramfs serta state CPU sesuai protokol. Tambah serial, timer dan interrupt sesuai kebutuhan kernel. Gunakan kernel dan initramfs sumber terbuka yang dapat direproduksi, tanpa jaringan atau disk host. | Log serial menunjukkan kernel mencapai PID 1 dan initramfs mencetak marker siap. Uji shutdown dan penolakan image yang tidak cocok. [Protokol boot Linux x86](https://docs.kernel.org/arch/x86/boot.html) |
| **3. Android init/recovery** | Definisikan papan virtual yang konsisten, konfigurasi kernel Android, discovery perangkat, block device yang diperlukan, ramdisk serta fstab sesuai target. Pakai Android init/recovery minimal sebagai fixture integrasi. Bangun target VM dari revisi AOSP terverifikasi; buat policy perangkat virtual dan image uji yang ditandatangani sesuai Verified Boot. | Log menunjukkan Android `init` dan mount partisi target berhasil, atau program recovery berjalan. Bukti AOSP memerlukan manifest, produk, fingerprint guest dan log boot yang cocok. [Android init](https://android.googlesource.com/platform/system/core/+/refs/heads/main/init/README.md) · [Header image boot Android](https://source.android.com/docs/core/architecture/bootloader/boot-image-header) · [Verified Boot](https://source.android.com/docs/security/features/verifiedboot) |
| **4. GUI dan input** | Tambah scanout 2D dan input virtual dengan kontrak guest yang jelas (misalnya VirtIO). Integrasikan driver serta komponen display/input Android, lalu naikkan system services, SystemUI dan launcher sebelum mempertimbangkan GPU 3D atau audio. | `sys.boot_completed=1`, layar Home asli, tap/geser menuju daftar aplikasi, dan tangkapan layar dari framebuffer guest pada run yang sama. [Spesifikasi VirtIO](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html) · [Grafik Android](https://source.android.com/docs/core/graphics) |
| **5. APK untuk developer** | Pada guest uji, sediakan ADB lokal dengan autentikasi normal dan pilih VM yang eksplisit. Pasang APK uji bertanda tangan melalui Android Package Manager; jangan menjalankan APK langsung di host. Batasi klaim ke API/ABI aplikasi yang diuji. | Buktikan APK terbuka, input sampai ke aplikasi dan log dapat dibaca; uji instal ulang serta penyimpanan data guest. APK dengan pustaka native khusus ARM tidak otomatis berjalan pada guest x86-64. [Panduan ADB](https://developer.android.com/tools/adb) · [Penandatanganan APK](https://developer.android.com/studio/publish/app-signing) |

Setiap baris mendefinisikan bukti yang harus dikumpulkan, bukan status selesai. Catat konfigurasi host dan versi image untuk tiap uji; jangan menyebutnya ringan atau kompatibel luas sebelum ada pengukuran dan hasil lintas perangkat.

## Grafis: pisahkan pembuktian perangkat dari boot Android

- **Smoke Linux:** tambahkan backend Rust VirtIO GPU 2D dengan region PCI, queue kontrol dan scanout terbatas. Buktikan driver DRM guest mengenali satu konektor, menulis buffer berpola, dan VMM membaca piksel yang sama setelah transfer dan flush. Ini bukti transport grafis, bukan screenshot Android.
- **Kompatibilitas guest Android:** image ranchu 37.2 r8 menyertakan Composer3 ranchu dan driver EGL/Vulkan yang khusus ekosistem emulator. Backend 2D saja tidak membuktikan RenderEngine, allocator, atau komposer image tersebut kompatibel. Evaluasi jalur software rendering dari produk AOSP yang secara sengaja dibangun untuk antarmuka VMM ini jika image stok memerlukan renderer desktop eksternal. Definisikan HAL display, policy, dan rantai penandatanganan pada konfigurasi produk; jangan ubah partisi stok secara diam-diam.
- **Syarat screenshot rilis:** tampilkan hanya piksel dari scanout guest Android yang benar-benar boot. Prototipe UI desktop dan hasil Linux diberi label sesuai asal.

## Status verifikasi saat ini (branch native-vmm)

| Komponen | Status |
| --- | --- |
| CPU/KVM, Linux PID 1, disk virtual dan PCI | Lulus pengujian GitHub Actions pada Linux x86-64 dengan KVM. |
| Guest Android 17 AOSP stok | Init tahap pertama/kedua, pembacaan disk, mount `/data` terenkripsi melalui HVC, pengenalan kontrol VirtIO GPU, dan pertukaran awal Goldfish/RenderControl terbukti. Belum boot lengkap; EGL saat ini melaporkan belum tersedia. |
| Renderer Rust | Fixture Linux KVM memverifikasi clear/scissor, shader terbatas, triangle, sampling tekstur RGBA dan alpha composition dari perintah guest nyata. Ini bukan implementasi lengkap GLES2/GLES3 atau bukti gambar Android. |
| Input | Fixture Linux evdev tervalidasi; input aktual Android belum. |
| SurfaceFlinger, SystemUI, startup Home | Belum lulus. |
| APK dan MCP di VM independen | Belum lulus. Desktop dan MCP SDK-backed di rilis lama bukan bukti untuk engine baru. |
| GApps/Play, distribusi, performa | Belum tersedia/belum diuji di engine independen. Lisensi dan distribusi Google tetap terpisah dari MIT project. |

Bukti aktual pengujian: [stock AOSP control](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50952176489),
[triangle](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50957368780),
[texture/composition](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50958755864).
Rincian kontrak ada di [stock Android graphics contract](stock-android-graphics-contract.md).

## Gerbang sebelum disebut siap pakai

1. Konfigurasi grafis yang sesuai dengan implementasi nyata, lifecycle buffer, sinkronisasi dan jalur presentation yang teruji; EGL/GLES hanya boleh mengiklankan fungsi yang benar-benar tersedia.
2. Boot Android asli sampai SurfaceFlinger, SystemUI, `sys.boot_completed=1` dan Home tampil pada scanout. Simpan screenshot dari guest asli, bukan mockup.
3. Install, launch, input dan penyimpanan ulang aplikasi uji dalam VM; MCP kemudian mengontrol VM yang dipilih dengan batas otorisasi jelas.
4. Desktop Rust menyajikan VM independen melalui aplikasi yang dapat dibuka dari menu Linux, bukan SDK emulator lama. Uji start/stop, reset, crash, diagnostik dan penanganan perangkat tanpa KVM.
5. Uji paket install/release, Linux lintas distribusi yang ditargetkan, arsitektur yang dinyatakan, serta pengukuran penggunaan RAM, waktu boot dan frame latency. Klaim GApps hanya jika distribusi dan boot benar-benar tersedia sesuai lisensi.

Rilis SDK-backed lama tidak boleh dipasarkan sebagai engine independen baru. Jangan menyatakan "semua laptop", "paling ringan", atau "100% siap pakai" berdasarkan fixture kecil ataupun hasil CI tunggal.
