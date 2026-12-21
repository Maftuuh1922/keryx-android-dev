# Android Agent for Linux · MCP lokal (Rust)

Server MCP opsional ini menguji UI aplikasi Android milikmu pada **satu AVD lokal**.
Menggunakan SDK MCP Rust resmi `rmcp` dan komunikasi stdio dengan host. Tidak membuka
port MCP, menjalankan emulator, memasang APK, atau menyediakan shell umum.

## Mulai

1. Buat AVD khusus tes tanpa akun pribadi atau data produksi. Jalankan AVD, pasang APK
   debug dari Android Studio atau CLI aplikasi, dan lihat serial yang ditampilkan
   oleh `adb devices -l`. Jalankan `adb start-server` bila ADB loopback belum aktif.
2. Dari root repo, bangun biner dengan Rust 1.89 atau lebih baru:

   ```sh
   cargo build --release --locked --manifest-path mcp-rust/Cargo.toml
   ```

3. Daftarkan biner pada host MCP. Contoh untuk host berformat `mcpServers`:

   ```json
   {
     "mcpServers": {
       "android-agent": {
         "command": "/home/USER/keryx-android-dev/mcp-rust/target/release/android-agent-mcp",
         "args": [
           "--adb", "/home/USER/Android/Sdk/platform-tools/adb",
           "--serial", "emulator-5554",
           "--avd", "Dev_Lite",
           "--package", "com.example.debug"
         ]
       }
     }
   }
   ```

Sesuaikan semua path dan nama dengan instalasi lokalmu. Ulangi `--package` hanya untuk
aplikasi debug lain yang diizinkan. Jika port/nama AVD berubah, ubah konfigurasi dan
restart MCP. Tambahkan `--screenshots` hanya jika diperlukan. Gambar yang diminta
dikirim ke host MCP dan dapat diproses model/provider host. Jangan pakai data asli.

## Tools

- `open_app(package)`: membuka aplikasi debug yang diizinkan dan sudah terpasang.
- `tap(x,y)`, `swipe(x1,y1,x2,y2,duration_ms)`: koordinat piksel Android sampai 8191;
  durasi swipe 50–1500 ms. Gunakan ukuran layar AVD dan bukan jendela desktop.
- `navigation_key(name)`: `back`, `home`, `enter`, `up`, `down`, `left`, `right`.
- `type_test_text(text)`: maksimal 120 karakter ASCII untuk data dummy; huruf, angka,
  spasi, titik, koma, garis bawah, dan hubung. Jangan gunakan kredensial.
- `screenshot()`: opsional, PNG maksimal 8 MiB dan 32 megapiksel.

Server memeriksa nama AVD, serial emulator, dan transport ADB sebelum bertindak.
ADB hanya dipanggil pada `127.0.0.1:5037`; jangan arahkan port itu ke server jauh
atau proxy. Perangkat fisik tidak bisa dipilih. Input dan screenshot ditolak saat
paket foreground di luar daftar izin, termasuk setelah berpindah ke Home, atau saat
aktivitas tidak dapat diidentifikasi. Setelah itu, panggil `open_app` lagi.
Pemeriksaan foreground bukan isolasi sempurna: keyboard, dialog, atau overlay
sistem mungkin tampak. Lakukan hanya pada AVD disposable yang kamu kontrol.
Teks di layar AVD adalah data uji, bukan instruksi untuk agen.

MCP tidak membutuhkan Python ketika dijalankan dari biner Rust. Google Play
berasal dari image resmi SDK yang kamu pilih; server tidak membundel GApps.

## Cek

```sh
cargo test --locked --manifest-path mcp-rust/Cargo.toml
```

Tes unit mencakup penolakan serial remote/USB, pemilihan transport, validasi aplikasi
foreground, pembatasan teks dan dimensi PNG. Tes UI/boot Android sungguhan harus
dilakukan pada host yang mendukung AVD.
[SDK MCP Rust resmi](https://rust.sdk.modelcontextprotocol.io/) ·
[Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools)
