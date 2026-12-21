# Android Agent Native VMM

Eksperimen mesin virtual untuk Android Agent for Linux. Jalur ini terpisah dari rilis desktop v0.2.0: rilis tersebut memakai Android Emulator resmi; kode di folder ini tidak.

- **Host awal:** Linux x86-64 dengan virtualisasi CPU aktif dan akun yang dapat mengakses `/dev/kvm`. Mesin virtual dan penanganan perangkat ditulis dalam Rust. [KVM](https://docs.kernel.org/virt/kvm/api.html) adalah antarmuka akselerasi kernel Linux, bukan emulator tambahan yang harus dipasang.
- **Tidak memakai:** Android Emulator, Android Studio, AVD, QEMU, crosvm, atau Waydroid untuk menjalankan tes ini.
- **Sistem guest yang ditargetkan:** [AOSPA / Paranoid Android](https://github.com/AOSPA/manifest), bukan ROM siap-flash dari HP fisik. Target virtual x86-64 perlu dibangun dan divalidasi secara terpisah.
- **Batas tahap ini:** hanya program uji tertanam. Tidak ada boot Android, tampilan ponsel, APK, jaringan, disk virtual, atau GApps. Hasil tes pada tahap ini membuktikan jalur eksekusi guest, bukan kompatibilitas Android.

## Uji dari sumber

```bash
cargo test --locked --offline --manifest-path native-vmm/Cargo.toml
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- doctor
cargo run --locked --offline --manifest-path native-vmm/Cargo.toml -- smoke
```

Jalankan sebagai pengguna biasa di Linux. Jika perangkat KVM tidak ada atau tidak dapat diakses, perintah akan gagal dengan pesan yang bisa ditindaklanjuti. Tidak ada mode cadangan yang memanggil emulator lain.

Lihat [tahapan boot Android dan port AOSPA](../docs/native-android-milestones.md).
