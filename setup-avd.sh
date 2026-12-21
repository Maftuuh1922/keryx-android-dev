#!/usr/bin/env bash
# Guide first-time setup through Android SDK's own package and AVD tools.
set -euo pipefail

fail() { printf 'Android Agent Setup: %s\n' "$*" >&2; exit 1; }
cancel() { printf 'Dibatalkan. Tidak memasang paket atau membuat AVD.\n'; exit 0; }
usage() {
  printf '%s\n' 'Penggunaan: ./setup-avd.sh' \
    'Pilih Lite atau Android stabil terbaru dengan Google Play.' \
    'Perlu Linux x86-64, JDK kompatibel, dan SDK Command-line Tools resmi.'
}

case $* in
  -h|--help) [[ $# == 1 ]] || fail 'Gunakan --help tanpa argumen lain.'; usage; exit 0 ;;
esac
[[ $# == 0 ]] || fail 'Jalankan setup-avd.sh tanpa argumen.'
[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] || fail 'Setup ini hanya mendukung host Linux x86-64.'
[[ $EUID != 0 ]] || fail 'Jalankan sebagai pengguna biasa, tanpa sudo.'

sdk_root=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
[[ $sdk_root = /* ]] || fail 'ANDROID_HOME harus berupa path absolut ke direktori Android SDK.'
[[ -d $sdk_root ]] || fail 'Direktori SDK belum ada. Pasang Android SDK Command-line Tools resmi atau atur ANDROID_HOME.'
# Keep the tools and package root on the same SDK (do not fall back to a different SDK on PATH).
shopt -s nullglob
for dir in "$sdk_root/cmdline-tools/latest/bin" "$sdk_root"/cmdline-tools/*/bin; do
  if [[ -x $dir/sdkmanager && -x $dir/avdmanager ]]; then
    tools_dir=$dir
    break
  fi
done
[[ -n ${tools_dir:-} ]] || fail 'sdkmanager dan avdmanager tidak ditemukan. Pasang Android SDK Command-line Tools resmi.'
export ANDROID_HOME=$sdk_root
export ANDROID_SDK_ROOT=$sdk_root
sdkmanager=$tools_dir/sdkmanager
avdmanager=$tools_dir/avdmanager

cat <<'MENU'
Android Agent for Linux · Setup AVD
  1) Lite                 Android yang lebih lama, mengutamakan API 30
  2) Terbaru              API stabil tertinggi dengan image Google Play
  0) Batal
MENU
printf 'Pilih [1/2/0]: '
read -r choice || cancel
case $choice in
  1) mode=Lite ;;
  2) mode=Latest ;;
  0|'') cancel ;;
  *) fail 'Pilihan tidak dikenal. Pilih 1, 2, atau 0.' ;;
esac

printf 'Membaca katalog SDK jalur stabil Google ...\n'
packages=$(LC_ALL=C NO_COLOR=1 TERM=dumb "$sdkmanager" "--sdk_root=$sdk_root" --list --channel=0) ||
  fail 'Gagal membaca katalog SDK. Periksa Java, internet, dan lokasi SDK.'
lowest=0
highest=0
has30=0
in_available=0
old_row='^[[:space:]]*system-images;android-([1-9][0-9]{0,2});google_apis_playstore;x86_64[[:space:]]*\|'
new_row='^[[:space:]]*system-images/android-([1-9][0-9]{0,2})/google_apis_playstore/x86_64[[:space:]]+'
while IFS= read -r line; do
  # Both sdkmanager and its newer Android CLI wrapper print this section.
  # Exclude installed-only packages (which may have come from prerelease channels)
  # and legacy "Available Updates" rows even when their IDs look like stable ones.
  if [[ ${line,,} =~ ^[[:space:]]*available[[:space:]]+packages: ]]; then in_available=1; continue; fi
  if [[ ${line,,} =~ ^[[:space:]]*(installed[[:space:]]+packages|available[[:space:]]+updates): ]]; then in_available=0; continue; fi
  (( in_available )) || continue
  # Legacy sdkmanager lists semicolon IDs in a pipe-delimited table.
  # Android CLI uses slash IDs with whitespace-delimited columns.
  if [[ $line =~ $old_row || $line =~ $new_row ]]; then
    api=${BASH_REMATCH[1]}
    if (( api < 28 )); then continue; fi
    if (( lowest == 0 || api < lowest )); then lowest=$api; fi
    if (( api > highest )); then highest=$api; fi
    if (( api == 30 )); then has30=1; fi
  fi
done <<< "$packages"
(( highest > 0 )) || fail 'Tidak ada image Google Play x86_64 yang cocok di katalog SDK (minimal API 28).'
if [[ $mode == Lite ]]; then
  api=$lowest
  if (( has30 )); then api=30; fi
else
  api=$highest
fi
image="system-images;android-$api;google_apis_playstore;x86_64"
image_dir="$sdk_root/system-images/android-$api/google_apis_playstore/x86_64"
default_name="Keryx_${mode}_API$api"
printf 'API terpilih : %s\nImage Google : %s\n' "$api" "$image"
printf 'Nama perangkat virtual [%s]: ' "$default_name"
read -r name || cancel
name=${name:-$default_name}
[[ $name =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$ ]] ||
  fail 'Nama tidak valid. Gunakan 1–64 huruf ASCII, angka, titik, garis bawah atau strip; mulai dengan huruf/angka.'

ensure_unused() {
  local existing dir
  existing=$(LC_ALL=C "$avdmanager" list avd -c) || fail 'Gagal memeriksa daftar AVD; tidak akan menimpa perangkat.'
  if grep -Fxq -- "$name" <<< "$existing"; then fail "AVD '$name' sudah ada. Pilih nama lain."; fi
  # AVDs with missing/broken SDK images may not appear in the compact list.
  for dir in "${ANDROID_AVD_HOME:-}" "${ANDROID_USER_HOME:-$HOME/.android}/avd" \
      "${ANDROID_EMULATOR_HOME:-$HOME/.android}/avd" "$HOME/.android/avd"; do
    [[ -n $dir ]] || continue
    if [[ -e $dir/$name.ini || -L $dir/$name.ini || -e $dir/$name.avd || -L $dir/$name.avd ]]; then
      fail "Berkas AVD '$name' sudah ada. Pilih nama lain."
    fi
  done
}
ensure_unused
install=()
[[ -x $sdk_root/emulator/emulator ]] || install+=(emulator)
[[ -x $sdk_root/platform-tools/adb ]] || install+=(platform-tools)
[[ -f $image_dir/source.properties && -f $image_dir/system.img ]] || install+=("$image")
if (("${#install[@]}")); then
  printf 'Paket yang akan dipasang:\n'
  printf '  %s\n' "${install[@]}"
else
  printf 'Paket yang diperlukan sudah ada.\n'
fi
printf 'Buat AVD %s dengan paket di atas? [y/ya/tidak]: ' "$name"
read -r approve || cancel
case ${approve,,} in y|ya) ;; *) cancel ;; esac
if (("${#install[@]}")); then
  # Inherit terminal input: only Google SDK can request and receive licence approval.
  "$sdkmanager" "--sdk_root=$sdk_root" --install "${install[@]}" ||
    fail 'SDK tidak berhasil memasang paket. Tidak membuat AVD; periksa pesan SDK di atas.'
  # Some SDK versions return success when the user declines the licence.
  [[ -x $sdk_root/emulator/emulator && -x $sdk_root/platform-tools/adb &&
     -f $image_dir/source.properties && -f $image_dir/system.img ]] ||
    fail 'Paket belum lengkap (misalnya lisensi ditolak atau unduhan gagal); AVD tidak dibuat.'
fi
ensure_unused
# Answer only avdmanager's optional custom-hardware-profile question. Never --force.
"$avdmanager" create avd --name "$name" --package "$image" <<< 'no' || fail 'AVD gagal dibuat.'
created=$(LC_ALL=C "$avdmanager" list avd -c) || fail 'AVD belum dapat diverifikasi; lihat keluaran avdmanager.'
grep -Fxq -- "$name" <<< "$created" || fail 'AVD tidak muncul setelah proses pembuatan; lihat keluaran avdmanager.'
printf '\nAVD siap. Jalankan:\n  ./keryx-android run %s' "$name"
if [[ $mode == Lite ]]; then printf ' --lite'; fi
printf '\n'
