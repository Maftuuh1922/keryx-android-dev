#!/usr/bin/env bash
# Installs only the optional desktop launcher for the current account.
set -euo pipefail
fail() { printf 'Keryx: %s\n' "$*" >&2; exit 1; }
usage() { echo 'Penggunaan: ./setup-desktop.sh install | uninstall'; }
[[ $# == 1 ]] || { usage; exit 2; }
case "$1" in install|uninstall) ;; -h|--help) usage; exit 0;; *) usage; exit 2;; esac
[[ $EUID != 0 ]] || fail 'Jalankan sebagai pengguna desktop biasa, tanpa sudo.'
src=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
data=${XDG_DATA_HOME:-$HOME/.local/share}
# Exec fields have their own quoting/field-code rules. Never silently insert
# unusual paths that could be interpreted differently by desktop launchers.
[[ $data == /* && ! $data =~ [[:cntrl:]] ]] || fail 'XDG_DATA_HOME harus berupa path absolut biasa.'
case "$data" in *'"'*|*'\'*|*'$'*|*'`'*|*'%'*) fail 'Path memuat karakter khusus yang tidak didukung oleh pintasan desktop.';; esac
id=io.github.keryx.AndroidDev
home="$data/keryx-android-dev-menu"
desktop="$data/applications/$id.desktop"
icon="$data/icons/hicolor/scalable/apps/$id.svg"
owned_link() { [[ -L $1 && $(readlink -- "$1") == "$2" ]]; }
absent() { [[ ! -e $1 && ! -L $1 ]]; }
if [[ $1 == install ]]; then
  command -v zenity >/dev/null || fail 'Menu grafis memerlukan Zenity. Pasang zenity dari distro atau gunakan mode CLI.'
  [[ -f $src/keryx-android && -f $src/assets/keryx-android-dev.svg ]] || fail 'Sumber launcher atau ikon tidak ditemukan.'
  absent "$home" && absent "$desktop" && absent "$icon" || fail 'Lokasi tujuan telah terisi. Tidak ada berkas yang ditimpa.'
  mkdir -p -- "$(dirname -- "$desktop")" "$(dirname -- "$icon")"
  mkdir -m 700 -- "$home"
  # Roll back only the artifacts that this specific attempt created.
  made_icon=0; made_desktop=0
  cleanup() {
    rc=$?
    if (( rc != 0 )); then
      if (( made_desktop )) && owned_link "$desktop" "$home/launcher.desktop"; then unlink "$desktop"; fi
      if (( made_icon )) && owned_link "$icon" "$home/icon.svg"; then unlink "$icon"; fi
      for f in SHA256SUMS launcher.desktop icon.svg keryx-android; do [[ ! -f $home/$f ]] || unlink "$home/$f"; done
      rmdir -- "$home" || :
    fi
    return "$rc"
  }
  trap cleanup EXIT
  install -m 755 -- "$src/keryx-android" "$home/keryx-android"
  install -m 644 -- "$src/assets/keryx-android-dev.svg" "$home/icon.svg"
  cat > "$home/launcher.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Android Agent for Linux
Comment=Pilih dan jalankan Android Virtual Device
Exec="$home/keryx-android" choose
Icon=$id
Terminal=false
Categories=Development;
StartupNotify=false
DESKTOP
  (cd -- "$home" && sha256sum keryx-android icon.svg launcher.desktop > SHA256SUMS)
  ln -sT -- "$home/icon.svg" "$icon"; made_icon=1
  ln -sT -- "$home/launcher.desktop" "$desktop"; made_desktop=1
  printf 'Terpasang: Android Agent for Linux di menu aplikasi. Android SDK, image dan AVD dipasang terpisah.\n'
else
  if absent "$home" && absent "$desktop" && absent "$icon"; then echo 'Pintasan belum terpasang.'; exit 0; fi
  [[ -d $home && ! -L $home && -f $home/SHA256SUMS && ! -L $home/SHA256SUMS ]] || fail 'Instalasi tidak dikenali. Tidak ada berkas yang dihapus.'
  owned_link "$desktop" "$home/launcher.desktop" && owned_link "$icon" "$home/icon.svg" || fail 'Pintasan berubah. Tidak ada berkas yang dihapus.'
  # Verify only the known files, never follow paths from an arbitrary manifest.
  for f in keryx-android icon.svg launcher.desktop; do
    [[ -f $home/$f && ! -L $home/$f ]] || fail 'Isi instalasi berubah.'
  done
  (cd -- "$home" && sha256sum keryx-android icon.svg launcher.desktop | cmp -s - SHA256SUMS) || fail 'Berkas integrasi berubah. Tidak ada berkas yang dihapus.'
  unlink "$desktop"; unlink "$icon"
  for f in launcher.desktop keryx-android icon.svg SHA256SUMS; do unlink "$home/$f"; done
  rmdir -- "$home" || echo 'Folder integrasi disisakan karena masih berisi berkas lain.'
  printf 'Pintasan dihapus. AVD, SDK, APK dan data emulator tidak diubah.\n'
fi
