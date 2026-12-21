# Rencana PCI untuk storage AOSP 37.2 ranchu

Target ini adalah fixture AOSP Android 17 x86-64, bukan AOSPA. Sumber ranchu upstream dipakai untuk membaca kontrak yang diharapkan guest; engine tetap VMM Rust/KVM proyek. Tidak ada Android Emulator, AVD, atau QEMU yang dijalankan untuk riset ini. Belum ada bukti mount Android.

## Alamat yang diketahui dan yang masih perlu diuji

| Peran | Alamat atau nama | Dasar |
| --- | --- | --- |
| Disk sistem stok (baca-saja) | PCI `0000:00:03.0`; lazim `vda` | [Sumber AVD Google](https://android.googlesource.com/platform/external/qemu/+/refs/heads/emu-master-dev/android/emu/avd/src/android/avd/info.c) secara eksplisit menyebut 03.0 untuk disk sistem x86 dan mengembalikan 03.0 plus 06.0 untuk discovery dynamic partitions. Disk r8 yang diperiksa adalah GPT mentah berisi `vbmeta` dan `super`, bukan filesystem terpisah. Gunakan GPT stok utuh dengan backing file baca-saja. |
| Disk metadata scratch (dapat ditulis) | PCI `0000:00:06.0`; partisi GPT `metadata` | Fstab asli di ramdisk r8 secara literal meminta `/dev/block/pci/pci0000:00/0000:00:06.0/by-name/metadata`, ext4 dan first-stage mount. [Fstab x86 Goldfish](https://android.googlesource.com/device/generic/goldfish/+/refs/tags/android-14.0.0_r18/fstab.ranchu.x86) memberi referensi upstream yang sama. Scratch file terpisah dari sistem; jangan menghubungkan block device host. |
| Userdata scratch (dapat ditulis, tahap lanjut) | `/dev/block/vdc` tepat di fstab r8; PCI `0000:00:05.0` **dugaan terarah**, belum terkonfirmasi untuk binary runtime r8 | [Sumber launch ranchu x86](https://android.googlesource.com/platform/external/qemu/+/refs/heads/emu-master-dev/android-qemu2-glue/main.cpp) mendaftarkan urutan system, cache, userdata, encryption/metadata lalu perangkat opsional; komentar sumber menjelaskan urutan x86 `vda`, `vdb`, `vdc`. Jika slot berurutan dari sistem pada 03.0, cache 04.0 dan userdata 05.0. Buktikan penemuan BDF dan nama blok dari log guest; jangan menyimpulkan BDF hanya dari nama `vdc`. |

Uji endpoint Linux tunggal pada **06.0** membuktikan I/O pada satu fungsi PCI, bukan dua disk Android yang tersedia serentak. Integrasi berikutnya perlu endpoint **03.0 baca-saja bagi disk sistem** dan **06.0 dapat ditulis bagi metadata scratch** pada boot yang sama. Urutan/nama daftar blok dipastikan lagi ketika perangkat late-mount userdata ditambahkan.

## Bootconfig dan integritas

- Sumber upstream memakai `androidboot.boot_devices` untuk mode dynamic partitions x86 dengan nilai tepat `pci0000:00/0000:00:03.0 pci0000:00/0000:00:06.0`. Sediakan kedua perangkat sesuai konfigurasi ini dan pastikan Android menemukan `super`/ `vbmeta` melalui symlink by-name dari uevent sesungguhnya. Pertahankan pemilihan hardware `ranchu` untuk kontrak fixture. [Penemuan perangkat Android](https://android.googlesource.com/platform/system/core/+/refs/heads/main/init/devices.cpp)
- Pada kernel dan image modern, ikuti [bootconfig Android](https://source.android.com/docs/core/architecture/bootloader/implementing-bootconfig): properti `androidboot.*` berada di data bootconfig di ekor initramfs, dengan trailer kernel yang sah dan parameter kernel `bootconfig`. Sumber launch upstream memperlihatkan jalur bootconfig ini. Pertahankan isi arsip initramfs resmi dan bangun konfigurasi yang sesuai dalam salinan sementara, bukan mengganti `/init` atau fstab.
- Fixture r8 memasok `VerifiedBootParams.textproto` asli, termasuk `androidboot.vbmeta.size`, `androidboot.vbmeta.hash_alg`, dan `androidboot.vbmeta.digest`. [Sumber pembuatan param resmi](https://android.googlesource.com/platform/build/+/refs/heads/main/core/Makefile) dan [AVB di fs_mgr](https://android.googlesource.com/platform/system/core/+/refs/heads/main/fs_mgr/libfs_avb/fs_avb.cpp) menjelaskan asal dan penggunaan. Gunakan metadata resmi dari artefak yang hash-nya sudah diverifikasi, dengan rantai kepercayaan yang benar. Mencocokkan CRC GPT, membaca magic `AVB0`, atau memuat teks bootconfig bukan verifikasi signature. Jangan mengarang status verified atau mematikan AVB, verity, maupun SELinux.

## Pemeriksaan lokal tanpa mount

`python3 tests/inspect-aosp-disk.py /path/to/system.img` memeriksa protective MBR, CRC kedua header/tabel GPT, batas partisi dan label, lalu magic `vbmeta`/geometri `super`. Hanya menerima file biasa dan membaca potongan kecil secara positional; tidak membuka device blok, tidak mount, dan tidak menulis. Tes sintetis menguji file valid serta penolakan CRC rusak, MBR hybrid, file terpotong, dan symlink. Pemeriksaan pada disk stok utuh berukuran 2.737.831.936 byte lulus CRC GPT primer dan cadangan, label `vbmeta` dan `super`, serta marker geometri. SHA-256 disk stok: `9ff93858f8162f25ba9b087ccd867a9332763ae9c6ac189eebc0068eec76e759`. Ini bukan verifikasi signature AVB. Lihat juga [kontrak storage](aosp-storage-contract.md). Bukti kelulusan Android tetap berupa enumerasi guest atas disk yang tepat, pemetaan logical partitions dan mount normal dengan pemeriksaan AVB yang sah pada VM itu.

## Hasil uji PCI pada Linux guest

[GitHub Actions run 50765701465](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50765701465) lulus. Kernel Alpine virt mengenali perangkat modern `1af4:1042` di `0000:00:06.0`, memeriksa asal `/dev/vda` lewat sysfs, dan membaca sektor 49.160 dari disk file-backed 32 MiB. Uji menolak disk dengan satu byte berbeda dan SHA-256 kedua file host tidak berubah. Ini bukan bukti bahwa stock Android memasang partisinya; pada Android nanti perangkat sistem menempati 03.0 dan metadata 06.0.

Setelah Android benar-benar mencapai Home dan membuka APK uji, verifikasi MCP secara end-to-end pada identitas VM native yang eksplisit: screenshot, tap, perubahan layar, lalu penolakan VM/paket yang salah. Guard MCP untuk Google Emulator/AVD lama tidak boleh dianggap otomatis kompatibel.

## Hasil probe Android stok

[GitHub Actions run 50766428583](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50766428583) lulus pada image resmi AOSP 37.2 r8. Guest mengirim baris `init: init first stage started!` dan perangkat `0000:00:03.0` menyelesaikan pembacaan delapan sektor dari LBA 0, termasuk sektor GPT LBA 1 dari disk stok yang cocok dengan hash. Hash file sistem tetap sama sebelum dan sesudah uji. Ini bukti Android memakai jalur blok native PCI, bukan bukti `system`/`vendor` terpasang atau AVB telah memverifikasi sistem.

Perangkat metadata terpisah yang dapat ditulis di 06.0, konfigurasi boot-device, dan verifikasi mount tahap pertama masih diperlukan. Tidak ada Home, APK atau MCP native yang diklaim dari probe ini.

## Persiapan bootconfig dan bukti mount guest

Jalankan `python3 tests/aosp-stock-bootconfig.py --archive /path/official.zip --initramfs /path/aosp-initramfs.cpio --output /path/aosp-stock-initramfs-bootconfig.cpio`. Alat memeriksa dua checksum ZIP lengkap yang dipatok dan hash CPIO asli, menolak format atau bidang tak terduga, lalu membuat **file baru**: CPIO asli byte demi byte, teks bootconfig, padding empat byte, panjang dan checksum kecil little-endian, serta magic standar. Simpan keluaran JSON untuk provenance. VMM harus memberi opsi kernel `bootconfig` dan panjang initramfs hasil append yang tepat; data console/level log tetap merupakan parameter kernel. [Format bootconfig Linux](https://docs.kernel.org/admin-guide/bootconfig.html) · [Bootconfig Android](https://source.android.com/docs/core/architecture/bootloader/implementing-bootconfig)

Fixture r8 mengaktifkan `DynamicPartition` dan `AndroidbootProps2` dalam feature config. [Pembentuk properti ranchu upstream](https://android.googlesource.com/platform/external/qemu/+/emu-master-dev/android/android-emu/android/userspace-boot-properties.cpp) menyatakan `androidboot.hardware=ranchu`. [Pemilih fstab QPR2](https://android.googlesource.com/platform/system/fs/fs_mgr/+/refs/heads/android17-qpr2-release/libfstab/fstab.cpp) mencoba `fstab_suffix` lalu `hardware`; nama hardware yang benar sudah memilih `fstab.ranchu`. Bootconfig memakai nilai `boot_devices` yang sesuai topologi aktual, serta hanya tiga bidang `vbmeta` yang disalin verbatim dari textproto asli. `ro.boot.dynamic_partitions` dapat berasal dari [properti build Soong](https://android.googlesource.com/platform/build/soong/+/main/scripts/gen_build_prop.py); jangan menebak parameter tambahan untuk mencapai mount. Alat tidak mengisi status keamanan atau menonaktifkan AVB/verity/SELinux. Jika proses normal meminta akar kepercayaan/dukungan firmware yang belum tersedia, berhenti di batas itu; JSON hasil alat bukan klaim signature AVB terverifikasi.

Bukti sukses yang dicari di log COM1 guest, sesudah marker init pertama: `__mount(source=…,target=/system,type=…)=0` **dan** satu baris terpisah dengan `target=/vendor` dan hasil nol. [`fs_mgr` Android 17 QPR2](https://android.googlesource.com/platform/system/fs/fs_mgr/+/refs/heads/android17-qpr2-release/fs_mgr.cpp#939) mencetak hasil setelah `mount(2)`; percobaan, nilai nonzero, atau pesan host bukan bukti. [Logika first-stage](https://android.googlesource.com/platform/system/core/+/refs/heads/main/init/first_stage_mount.cpp#445) menyiapkan logical block device dan DM-verity sebelum mount, lalu mengganti root setelah `/system`. Pada keberhasilan, laporkan mount saja, bukan Android siap dipakai atau trust chain firmware lengkap.

## Hasil uji dua disk dan init kedua

- [Uji dual PCI di Linux](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50769383597) lulus: guest membaca disk sistem baca-saja, menulis dan melakukan flush ke disk metadata terpisah, membaca kembali datanya, dan menolak backing yang ternyata file yang sama. Hash disk sistem tetap sama.
- [Uji AOSP stok awal](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50769383603) mencatat kedua perangkat dan disk metadata terbaca, SELinux dimuat, serta baris COM1 asli `init second stage started!`. Guest juga memuat modul dari `/system/lib/modules` dan `/vendor/lib/modules`. Uji ketat mount tidak lulus: log mount per partisi tidak teramati dan guest meminta I/O lebih besar dari batas awal. Jangan memakai checkpoint kedua ini untuk mengklaim mount per partisi, Android siap, atau Home/ADB berhasil.

## Mount AOSP stok terverifikasi

[Run hanya pada VMM Rust/KVM 50770181865](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50770181865) lulus 36 tes Rust dan menerima tiga hasil mount langsung dari COM1 guest:

- `/metadata` dari partisi pada PCI `0000:00:06.0`: ext4, hasil `0`.
- `/system` dari `/dev/block/dm-5`: ext4, hasil `0`.
- `/vendor` dari `/dev/block/dm-4`: ext4, hasil `0`.

Digest SHA-256 file sistem stok tetap cocok sebelum dan sesudah uji. Bootconfig hanya membawa properti discovery dan parameter vbmeta asli yang diekstrak dari ZIP resmi terpin; tidak ada argumen untuk menonaktifkan AVB/verity atau SELinux, dan tidak ada klaim sertifikasi rantai kepercayaan firmware. Pengujian berhenti pada checkpoint mount. Userdata, completion framework, Home, tampilan/input, instalasi APK, dan operasi MCP native tetap belum diverifikasi.
