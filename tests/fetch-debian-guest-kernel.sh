#!/usr/bin/env bash
# Official Debian trixie x86-64 installer kernel; use our own initramfs.
set -euo pipefail
[[ $# == 1 && -d $1 ]] || { echo 'Usage: fetch-debian-guest-kernel.sh EMPTY_OUTPUT_DIRECTORY' >&2; exit 2; }
out=$(cd -- "$1" && pwd -P)
keys="$out/gnupg"
mkdir -m 700 -- "$keys"
base=https://deb.debian.org/debian/dists/trixie
installer=main/installer-amd64/current/images
kernel=netboot/debian-installer/amd64/linux
download() {
  curl --proto '=https' --proto-redir '=https' --silent --show-error --fail \
    --location --retry 2 --max-time 90 --max-filesize 67108864 --output "$2" "$1"
}
gpg_local() { gpg --no-options --batch --no-autostart --homedir "$keys" "$@"; }
pin_key() {
  local file="$out/$1" match
  download "https://ftp-master.debian.org/keys/$1" "$file"
  match=$(gpg_local --with-colons --show-keys "$file" |
    awk -F: '$1=="pub" { primary=1; next } primary && $1=="fpr" { print $10; primary=0 }')
  [[ "$match" == "$2" ]] || { echo "Debian archive key fingerprint mismatched: $1" >&2; exit 1; }
  gpg_local --dearmor <"$file" >>"$keys/debian-pinned.gpg"
}
# Separately pinned primary keys at https://ftp-master.debian.org/keys.html.
pin_key archive-key-13.asc 04B54C3CDCA79751B16BC6B5225629DF75B188BD
pin_key release-13.asc 41587F7DB8C774BCCF131416762F67A0B2C39DE4
pin_key archive-key-12.asc B8B80B5B623EAB6AD8775C45B7C5D7D6350947F8
download "$base/InRelease" "$out/InRelease"
gpg_local --no-default-keyring --keyring "$keys/debian-pinned.gpg" --no-auto-key-retrieve --status-fd 3 --output "$out/Release" \
  --decrypt "$out/InRelease" 3>"$out/signatures.txt"
grep -Eq '^\[GNUPG:\] VALIDSIG .* (04B54C3CDCA79751B16BC6B5225629DF75B188BD|41587F7DB8C774BCCF131416762F67A0B2C39DE4)$' "$out/signatures.txt"
grep -Fxq 'Codename: trixie' "$out/Release"

manifest_sha256=$(awk -v wanted="$installer/SHA256SUMS" '
  /^SHA256:$/ { section=1; next }
  section && /^[^[:space:]]/ { exit }
  section && $3==wanted { print $1; count++ }
  END { if (count!=1) exit 1 }
' "$out/Release")
[[ "$manifest_sha256" =~ ^[[:xdigit:]]{64}$ ]]
download "$base/$installer/SHA256SUMS" "$out/SHA256SUMS"
printf '%s  %s\n' "$manifest_sha256" "$out/SHA256SUMS" | sha256sum --check --strict

kernel_sha256=$(awk -v wanted="./$kernel" '$2==wanted { print $1; count++ } END { if(count!=1) exit 1 }' "$out/SHA256SUMS")
[[ "$kernel_sha256" =~ ^[[:xdigit:]]{64}$ ]]
download "$base/$installer/$kernel" "$out/bzImage"
printf '%s  %s\n' "$kernel_sha256" "$out/bzImage" | sha256sum --check --strict
{
  printf 'kernel_url=%s/%s/%s\n' "$base" "$installer" "$kernel"
  printf 'kernel_sha256=%s\ninstaller_sha256_manifest=%s\n' "$kernel_sha256" "$manifest_sha256"
  grep -E '^(Version|Date|Codename):' "$out/Release"
} >"$out/kernel-receipt.txt"
