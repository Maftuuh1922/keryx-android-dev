# Android Agent Native VMM

Eksperimen mesin virtual untuk Android Agent for Linux. Jalur ini terpisah dari rilis desktop v0.2.0: rilis tersebut memakai Android Emulator resmi; kode di folder ini tidak.

- **Host awal:** Linux x86-64 dengan virtualisasi CPU aktif dan akun yang dapat mengakses `/dev/kvm`. Mesin virtual dan penanganan perangkat ditulis dalam Rust. [KVM](https://docs.kernel.org/virt/kvm/api.html) adalah antarmuka akselerasi kernel Linux, bukan emulator tambahan yang harus dipasang.
- **Tidak memakai:** Android Emulator, Android Studio, AVD, QEMU, crosvm, atau Waydroid untuk menjalankan tes ini.
- **Sistem guest yang ditargetkan:** [AOSP dari Google](https://source.android.com/docs/setup/about), tanpa Google Play/GMS dalam image awal. Target papan virtual x86-64 untuk VMM ini perlu dibangun dan diuji secara terpisah.
- **Batas tahap ini:** perangkat virtual minimal untuk program uji dan boot kernel Linux ke proses awal PID 1. Tidak ada boot Android AOSP, tampilan ponsel, APK, jaringan, disk virtual, atau GApps. Hasil pengujian Linux tidak menunjukkan kompatibilitas atau performa Android.

## Uji dari sumber

```bash
cargo test --locked --offline --manifest-path native-vmm/Cargo.toml
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- doctor
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- smoke
```

Uji lanjutan menggunakan kernel Linux dan initramfs **fixture CI** yang disiapkan sesuai workflow:

```bash
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- linux-smoke \
  --kernel /path/ke/linux --initramfs /path/ke/native-pid1.cpio
```

Lihat [workflow CI](../.github/workflows/native-vmm.yml) untuk mendapatkan kernel terverifikasi dan membuat initramfs. Jangan gunakan ROM Android atau image dari perangkat fisik dengan perintah tersebut.

Jalankan sebagai pengguna biasa di Linux. Jika perangkat KVM tidak ada atau tidak dapat diakses, perintah akan gagal dengan pesan yang bisa ditindaklanjuti. Tidak ada mode cadangan yang memanggil emulator lain.

## Uji pertama AOSP

`aosp-init-smoke` menerima kernel dan ramdisk dari paket AOSP resmi yang diverifikasi CI. Program hanya mencari log startup dari `init` AOSP asli melalui keluaran serial guest. Untuk uji ini, image sistem, vendor, dan userdata tidak dipasang. SDK hanya sumber file guest; tidak ada Google Android Emulator, AVD, atau paket host Cuttlefish yang dipasang atau dijalankan.

```bash
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- aosp-init-smoke \
  --kernel /path/ke/stock-kernel --initramfs /path/ke/stock-ramdisk.cpio
```

Lihat [protokol bukti AOSP](../docs/aosp-init-evidence.md) dan [workflow terpisah](../.github/workflows/native-vmm-aosp.yml). Jangan menjalankan kernel atau ramdisk tak tepercaya. Uji ini tidak menguji Home, input, APK, performa Android, atau instalasi aplikasi.

## Uji disk virtual baca-saja

`storage-smoke` menambahkan sebuah disk perangkat uji lewat VirtIO MMIO. Kernel Linux guest harus membuka disk dan membaca penanda yang hanya dimuat dari file disk. Tidak ada mount atau penulisan disk fisik di host. Fixture adalah file raw biasa yang ukurannya dibatasi; ini bukan jalur membuka image Android produksi.

```bash
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- storage-smoke \
  --kernel /path/ke/linux --initramfs /path/ke/storage-fixture.cpio --disk /path/ke/fixture.raw
```

Lihat [workflow uji disk](../.github/workflows/native-vmm-storage.yml) dan [kontrak penyimpanan AOSP](../docs/aosp-storage-contract.md). Bukti baca disk Linux berbeda dari boot AOSP tahap kedua. Image Android resmi membutuhkan layout dan transport penyimpanan yang cocok serta tetap menggunakan mekanisme verifikasi Android.

## Uji disk lewat PCI

`pci-storage-smoke` menguji jalur VirtIO-blk PCI modern terpisah dari jalur MMIO. Guest Linux mencari fungsi `0000:00:06.0`, lalu membaca sektor uji. Backend file baca-saja memakai pembacaan berdasarkan offset, sehingga image besar tidak dimuat utuh ke RAM. File yang diberikan harus file biasa dan bukan perangkat blok host.

```bash
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- pci-storage-smoke \
  --kernel /path/ke/linux --initramfs /path/ke/pci-fixture.cpio --disk /path/ke/fixture.raw
```

Satu endpoint uji belum memenuhi layout beberapa disk pada Android stok. Lihat [rencana perangkat PCI AOSP](../docs/aosp-pci-plan.md).

## Dua disk PCI dan uji mount AOSP

Uji dua disk membedakan fungsi PCI `00:03.0` (sistem, file baca-saja) dari `00:06.0` (metadata, file scratch khusus). Penulisan dilakukan hanya ke scratch, dengan kapasitas tetap. File blok fisik, symlink, dan scratch yang ternyata inode disk stok yang sama ditolak. Jangan memberikan data yang ingin dipertahankan sebagai scratch.

- `pci-dual-storage-smoke --kernel FILE --initramfs FILE --disk FILE --metadata FILE` menjalankan uji dual-disk Linux dengan fixture CI.
- `aosp-mount-probe` memakai opsi file yang sama, tetapi dengan kernel dan ramdisk AOSP resmi plus bootconfig standar. Uji ini memerlukan bukti mount asli dari guest, bukan sekadar init, deteksi PCI, pembacaan GPT, atau keberhasilan uji Linux.

Uji dilakukan pada artefak yang dipercaya dan dipin. Lihat [rencana PCI AOSP](../docs/aosp-pci-plan.md). Bukti mount tahap awal, bila terpenuhi, belum membuktikan boot Android selesai, Home, APK, atau integrasi agen.

## Cara membaca hasil

- Uji `smoke` memverifikasi operasi CPU dan I/O saja.
- Uji boot Linux baru lulus setelah proses `/init` di dalam guest membuktikan bahwa PID-nya 1 dan mengirim penanda melalui port I/O. UART dipakai untuk log. Waktu boot dan RSS di CI hanya kalibrasi untuk kernel dan initramfs pengujian.
- Jangan menjalankan kernel atau initramfs tak tepercaya. Uji ini tidak menerbitkan image Android dan bukan mesin untuk tamu tak tepercaya.

Lihat [riset emulator dan tolok ukur](../docs/emulator-research.md), [tahapan boot Android](../docs/native-android-milestones.md), dan [peta target AOSP x86‑64](../docs/aosp-guest-target.md).
