## Android Agent for Linux 0.2.0

Aplikasi desktop **Rust** untuk membuat, menjalankan, dan mengelola HP virtual Android di Linux. Dibangun, dites serta dibuka pada desktop virtual melalui GitHub Actions. Paket juga menyertakan CLI, pengelola AVD, dan server MCP Rust opsional.

### Unduhan

| File | Isi |
| --- | --- |
| `Android-Agent-for-Linux-Desktop-x86_64.tar.gz` | Aplikasi desktop GTK 3, pemasang per akun dan alat Rust. Untuk Linux x86-64 dengan glibc 2.39 atau lebih baru. |
| `SHA256SUMS` | Checksum paket Linux. |

Ekstrak paket, masuk ke direktorinya, lalu jalankan `./desktop-app/target/release/android-agent-install install` sekali. Buka **Android Agent for Linux** dari menu aplikasi. Jika versi lama sudah terpasang, jalankan perintah yang sama dengan `uninstall` dulu. SDK dan data AVD tidak akan dihapus.

Ini paket **aplikasi desktop Linux**, bukan APK. Android SDK, emulator dan image Android dipasang terpisah; lihat petunjuk di README.
