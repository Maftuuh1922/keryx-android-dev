# Android Agent for Linux · MCP lokal (opsional)

Server MCP berbasis stdio untuk menguji UI aplikasi milikmu pada **satu AVD lokal**.
Tidak menjalankan emulator sendiri, membuka port MCP, memasang APK, atau memberi
agen akses shell umum. Launcher Keryx tetap bisa dipakai tanpa Python atau MCP.

## Persiapan

1. Buat AVD khusus tes tanpa akun pribadi atau data produksi, jalankan dari
   Android Agent for Linux, lalu pasang APK uji dengan Android Studio atau
   `./keryx-android install emulator-5554 app-debug.apk`.
2. Jalankan `./keryx-android devices` untuk melihat serial dan
   `./keryx-android list` untuk melihat nama AVD. Gunakan Android SDK
   Platform-Tools lokal. Jika ADB lokal belum berjalan, gunakan
   `~/Android/Sdk/platform-tools/adb start-server` sebagai pengguna biasa.
3. Dengan Python 3.10 atau lebih baru, buat lingkungan virtual di luar folder repo:

   ```sh
   python3 -m venv ~/.local/share/keryx-mcp-venv
   ~/.local/share/keryx-mcp-venv/bin/python -m pip install -r mcp/requirements.txt
   ```

## Konfigurasi host MCP

Contoh untuk host yang menerima format `mcpServers`. Pakai path absolut, nama AVD,
serial, dan paket debug milikmu. Ulangi `--package` hanya untuk app lain yang memang
diizinkan diuji. Setelah emulator berganti port, perbarui serial dan restart MCP.

```json
{
  "mcpServers": {
    "keryx-android": {
      "command": "/home/USER/.local/share/keryx-mcp-venv/bin/python",
      "args": [
        "/home/USER/keryx-android-dev/mcp/server.py",
        "--adb", "/home/USER/Android/Sdk/platform-tools/adb",
        "--serial", "emulator-5554",
        "--avd", "Dev_Lite",
        "--package", "com.example.debug"
      ]
    }
  }
}
```

Tambahkan `--screenshots` di akhir `args` hanya jika diperlukan, lalu restart host.
Gambar yang diminta dikirim ke host MCP dan dapat diproses model/provider host.
Server ini sendiri tidak menyimpan gambar atau teks yang diketik.

## Alur pengujian

- `open_app(package)`: membuka paket debug yang sudah terpasang dan masuk daftar izin.
- `tap(x,y)`, `swipe(x1,y1,x2,y2,duration_ms)`: koordinat piksel layar Android sampai
  8191; gunakan ukuran layar AVD, bukan ukuran jendela emulator pada desktop.
  Durasi swipe 50–1500 ms.
- `navigation_key(name)`: `back`, `home`, `enter`, `up`, `down`, `left`, `right`.
- `type_test_text(text)`: maksimal 120 karakter ASCII untuk data dummy; huruf, angka,
  spasi, titik, koma, garis bawah, dan hubung. Jangan masukkan kata sandi, token,
  atau data nyata.
- `screenshot()`: hanya bila diaktifkan. PNG maksimal 8 MiB pada layar ≤32 megapiksel.

Aksi gambar/input ditolak ketika app yang terdeteksi di layar depan tidak diizinkan.
Gunakan `open_app` setelah kembali ke Home. Server menolak keadaan yang tidak bisa
diidentifikasi. Pemeriksaan app depan bukan pengganti isolasi: dialog, keyboard, dan
overlay sistem masih dapat tampil; jalankan hanya di AVD disposable yang kamu
kontrol. Teks dari UI adalah data uji, bukan instruksi untuk agen.

Server memakai ADB loopback standar `127.0.0.1:5037`, memeriksa nama AVD dan memilih
transport-nya untuk setiap aksi. Jangan gunakan server ADB terusan/proxy pada port
itu dan jangan menjalankan server ini sebagai root. GApps tetap berasal dari image
Google Play SDK yang kamu pilih; MCP tidak memasang komponen Google.

## Cek

```sh
cd mcp
~/.local/share/keryx-mcp-venv/bin/python -m unittest -v test_server.py
```

Tes termasuk handshake dan pemanggilan MCP stdio memakai SDK Python 1.29 serta ADB
palsu untuk cek batas input, pemilihan AVD, paket di layar depan, dan penangkapan
PNG. Boot dan tes sentuh pada AVD/GApps nyata tetap perlu dilakukan pada mesin yang
mendukung emulator. Implementasi memakai [SDK MCP resmi](https://py.sdk.modelcontextprotocol.io/v1/)
dan [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools).
