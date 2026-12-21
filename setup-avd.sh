#!/usr/bin/env bash
# First-time setup uses the user's official Android SDK, without automating licences.
set -euo pipefail
export LC_ALL=C
unset REPO_OS_OVERRIDE

fail() { printf 'Android Agent Setup: %s\n' "$*" >&2; exit 1; }
cancel() { printf 'Dibatalkan. Tidak memasang paket atau membuat AVD.\n'; exit 0; }
usage() {
  cat <<'USAGE'
Penggunaan:
  ./setup-avd.sh                                        Setup interaktif
  ./setup-avd.sh --check                                Cek SDK dan KVM
  ./setup-avd.sh --plan --profile lite|latest --image play|aosp
  ./setup-avd.sh --create --profile lite|latest --image play|aosp \
    --package ID --name NAMA --confirm
Perlu Linux x86-64, Android SDK Command-line Tools resmi, dan JDK yang sesuai.
USAGE
}

action=interactive profile= image_choice= expected= name= confirmed=0
if [[ $# != 0 ]]; then
  case $1 in
    -h|--help) [[ $# == 1 ]] || fail 'Gunakan --help tanpa argumen lain.'; usage; exit 0 ;;
    --check) [[ $# == 1 ]] || fail 'Gunakan --check tanpa argumen lain.'; action=check; shift ;;
    --plan|--create) action=${1#--}; shift ;;
    *) fail 'Opsi tidak dikenal. Gunakan --help.' ;;
  esac
fi
while [[ $# != 0 ]]; do
  case $1 in
    --profile) (( $# >= 2 )) && [[ -z $profile ]] || fail 'Pilih satu --profile.'; profile=$2; shift 2 ;;
    --image) (( $# >= 2 )) && [[ -z $image_choice ]] || fail 'Pilih satu --image.'; image_choice=$2; shift 2 ;;
    --package) (( $# >= 2 )) && [[ -z $expected ]] && [[ $action == create ]] || fail 'Pilih satu --package saat membuat AVD.'; expected=$2; shift 2 ;;
    --name) (( $# >= 2 )) && [[ -z $name ]] && [[ $action == create ]] || fail 'Pilih satu --name saat membuat AVD.'; name=$2; shift 2 ;;
    --confirm) [[ $action == create && $confirmed == 0 ]] || fail 'Konfirmasi tidak valid.'; confirmed=1; shift ;;
    *) fail 'Opsi tidak dikenal. Gunakan --help.' ;;
  esac
done

[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] || fail 'Setup ini hanya mendukung host Linux x86-64.'
[[ $EUID != 0 ]] || fail 'Jalankan sebagai pengguna biasa, tanpa sudo.'

name_valid() {
  [[ $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$ ]] ||
    fail 'Nama tidak valid. Gunakan 1–64 huruf ASCII, angka, titik, garis bawah atau strip; mulai dengan huruf/angka.'
}
if [[ $action == plan || $action == create ]]; then
  [[ $profile == lite || $profile == latest ]] || fail 'Gunakan --profile lite atau latest.'
  [[ $image_choice == play || $image_choice == aosp ]] || fail 'Gunakan --image play atau aosp.'
fi
stable_level='([1-9][0-9]{0,2}(\.(0|[1-9][0-9]{0,2}))?)'
if [[ $action == create ]]; then
  [[ $confirmed == 1 ]] || fail 'Pembuatan AVD memerlukan konfirmasi eksplisit (--confirm).'
  name_valid "$name"
  [[ $expected =~ ^system-images\;android-$stable_level\;(default|google_apis_playstore)\;x86_64$ ]] ||
    fail 'Gunakan ID --package persis dari hasil --plan.'
fi

if [[ $action == check ]]; then
  kvm=missing
  if [[ -c /dev/kvm ]]; then
    kvm=denied
    if [[ -r /dev/kvm && -w /dev/kvm ]]; then kvm=ready; fi
  fi
  printf 'KVM\t%s\n' "$kvm"
fi

sdk_root=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
[[ $sdk_root = /* && ! $sdk_root =~ [[:cntrl:]] ]] ||
  fail 'ANDROID_HOME harus berupa path absolut tanpa karakter kontrol.'
[[ -d $sdk_root ]] || fail 'Direktori SDK belum ada. Pasang Android SDK Command-line Tools resmi atau atur ANDROID_HOME: https://developer.android.com/tools/sdkmanager'
shopt -s nullglob
for dir in "$sdk_root/cmdline-tools/latest/bin" "$sdk_root"/cmdline-tools/*/bin; do
  if [[ -x $dir/sdkmanager && -x $dir/avdmanager && ! $dir =~ [[:cntrl:]] ]]; then
    tools_dir=$dir
    break
  fi
done
[[ -n ${tools_dir:-} ]] ||
  fail 'sdkmanager dan avdmanager tidak ditemukan. Pasang Android SDK Command-line Tools resmi: https://developer.android.com/tools/sdkmanager'
export ANDROID_HOME=$sdk_root
export ANDROID_SDK_ROOT=$sdk_root
sdkmanager=$tools_dir/sdkmanager
avdmanager=$tools_dir/avdmanager

if [[ $action == check ]]; then
  printf 'SDK\t%s\nTOOLS\t%s\n' "$sdk_root" "$tools_dir"
  exit 0
fi

if [[ $action == interactive ]]; then
  cat <<'MENU'
Android Agent for Linux · Setup AVD
  1) Lite                 Android yang lebih lama, mengutamakan API 30
  2) Terbaru              API stabil tertinggi untuk image pilihan
  0) Batal
MENU
  printf 'Pilih [1/2/0]: '
  read -r choice || cancel
  case $choice in
    1) profile=lite ;;
    2) profile=latest ;;
    0|'') cancel ;;
    *) fail 'Pilihan tidak dikenal. Pilih 1, 2, atau 0.' ;;
  esac
  printf 'Image [1: Google Play, 2: AOSP, 0: Batal; default 1]: '
  read -r selected_image || cancel
  case $selected_image in
    1|'') image_choice=play ;;
    2) image_choice=aosp ;;
    0) cancel ;;
    *) fail 'Pilihan tidak dikenal. Pilih 1, 2, atau 0.' ;;
  esac
  printf 'Membaca katalog SDK jalur stabil Google ...\n'
fi

if [[ $image_choice == play ]]; then tag=google_apis_playstore; else tag=default; fi
packages=$(NO_COLOR=1 TERM=dumb "$sdkmanager" "--sdk_root=$sdk_root" --list --channel=0) ||
  fail 'Gagal membaca katalog SDK. Pastikan Java dan koneksi ke Google tersedia; Command-line Tools baru bisa memerlukan unduhan Android CLI. Lihat https://developer.android.com/tools/sdkmanager'

lowest= highest= lite30= lowest_key=0 highest_key=0 lite30_key=0 in_available=0
old_row="^[[:space:]]*system-images;android-$stable_level;$tag;x86_64[[:space:]]*\\|"
new_row="^[[:space:]]*system-images/android-$stable_level/$tag/x86_64[[:space:]]+"
while IFS= read -r line; do
  if [[ ${line,,} =~ ^[[:space:]]*available[[:space:]]+packages: ]]; then in_available=1; continue; fi
  if [[ ${line,,} =~ ^[[:space:]]*(installed[[:space:]]+packages|available[[:space:]]+updates): ]]; then in_available=0; continue; fi
  (( in_available )) || continue
  if [[ $line =~ $old_row || $line =~ $new_row ]]; then
    api=${BASH_REMATCH[1]}
    major=${api%%.*}
    if (( major < 28 )); then continue; fi
    key=$((major * 2000))
    # Sort major, minor, then prefer exact major.0 over major in Latest.
    if [[ $api == *.* ]]; then key=$((key + ${api#*.} * 2 + 1)); fi
    if (( lowest_key == 0 || key < lowest_key )); then lowest=$api; lowest_key=$key; fi
    if (( key > highest_key )); then highest=$api; highest_key=$key; fi
    if (( major == 30 && (lite30_key == 0 || key < lite30_key) )); then lite30=$api; lite30_key=$key; fi
  fi
done <<< "$packages"
[[ -n $highest ]] || fail "Tidak ada image $image_choice x86_64 yang cocok di katalog stabil SDK (minimal API 28)."
if [[ $profile == lite ]]; then
  api=${lite30:-$lowest}
  mode=Lite
else
  api=$highest
  mode=Latest
fi
image="system-images;android-$api;$tag;x86_64"
image_dir="$sdk_root/system-images/android-$api/$tag/x86_64"
default_name="Keryx_${mode}_API$api"
if [[ $image_choice == aosp ]]; then default_name="$default_name"_AOSP; fi

packages_present() {
  [[ -x $sdk_root/emulator/emulator && -x $sdk_root/platform-tools/adb &&
     -f $image_dir/source.properties && -f $image_dir/system.img ]]
}
install=()
[[ -x $sdk_root/emulator/emulator ]] || install+=(emulator)
[[ -x $sdk_root/platform-tools/adb ]] || install+=(platform-tools)
[[ -f $image_dir/source.properties && -f $image_dir/system.img ]] || install+=("$image")

if [[ $action == plan ]]; then
  printf 'API\t%s\nPACKAGE\t%s\nNAME\t%s\n' "$api" "$image" "$default_name"
  for package in "${install[@]}"; do printf 'DOWNLOAD\t%s\n' "$package"; done
  exit 0
elif [[ $action == create ]]; then
  [[ $expected == "$image" ]] ||
    fail 'Katalog SDK berubah sejak konfirmasi. Periksa dan konfirmasi rencana terbaru.'
else
  printf 'API terpilih : %s\nImage SDK    : %s\n' "$api" "$image"
  printf 'Nama perangkat virtual [%s]: ' "$default_name"
  read -r name || cancel
  name=${name:-$default_name}
  name_valid "$name"
fi

ensure_unused() {
  local existing dir
  existing=$("$avdmanager" list avd -c) || fail 'Gagal memeriksa daftar AVD; tidak akan menimpa perangkat.'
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

if [[ $action == interactive ]]; then
  if ((${#install[@]})); then
    printf 'Paket yang akan dipasang:\n'
    printf '  %s\n' "${install[@]}"
  else
    printf 'Paket yang diperlukan sudah ada.\n'
  fi
  printf 'Buat AVD %s? [y/ya/tidak]: ' "$name"
  read -r approve || cancel
  case ${approve,,} in y|ya) ;; *) cancel ;; esac
fi

licence_help='Jika SDK meminta persetujuan lisensi, jalankan ./setup-avd.sh di terminal dan baca lisensi dari SDK, atau gunakan Android Studio > SDK Manager: https://developer.android.com/tools/sdkmanager'
if ((${#install[@]})); then
  # The GUI never supplies an answer and cannot block awaiting typed input.
  # Redirect child progress to stderr; only the final success row is a machine result.
  if [[ $action == create ]]; then
    [[ -s $sdk_root/licenses/android-sdk-license ]] ||
      fail "Persetujuan lisensi Android SDK belum ditemukan; tidak mengunduh paket. $licence_help"
    "$sdkmanager" "--sdk_root=$sdk_root" --install "${install[@]}" </dev/null >&2 ||
      fail "SDK tidak berhasil memasang paket. Tidak membuat AVD. $licence_help"
  else
    "$sdkmanager" "--sdk_root=$sdk_root" --install "${install[@]}" ||
      fail 'SDK tidak berhasil memasang paket. Tidak membuat AVD; periksa pesan SDK di atas.'
  fi
  # Some SDK versions return success when the user declines their licence prompt.
  packages_present || fail "Paket belum lengkap (misalnya lisensi belum disetujui atau unduhan gagal); AVD tidak dibuat. $licence_help"
fi
ensure_unused
# Answer only avdmanager's optional custom-hardware-profile question. Never --force.
"$avdmanager" create avd --name "$name" --package "$image" <<< 'no' >&2 || fail 'AVD gagal dibuat.'
created=$("$avdmanager" list avd -c) || fail 'AVD belum dapat diverifikasi; lihat keluaran avdmanager.'
grep -Fxq -- "$name" <<< "$created" || fail 'AVD tidak muncul setelah proses pembuatan; lihat keluaran avdmanager.'
if [[ $action == create ]]; then
  printf 'AVD\t%s\n' "$name"
else
  printf '\nAVD siap. Jalankan:\n  ./keryx-android run %s' "$name"
  if [[ $profile == lite ]]; then printf ' --lite'; fi
  printf '\n'
fi
