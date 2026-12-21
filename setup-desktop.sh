#!/usr/bin/env bash
# Convenience wrapper. The installer and everything it installs are Rust binaries.
set -euo pipefail
src=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
case ${1:-} in
  install)
    [[ $# == 1 ]] || { printf 'Gunakan: %s install\n' "$0" >&2; exit 2; }
    command -v cargo >/dev/null || { echo 'Pasang Rust/Cargo lebih dulu.' >&2; exit 1; }
    cargo build --release --locked --manifest-path "$src/rust-cli/Cargo.toml" --target-dir "$src/rust-cli/target"
    cargo build --release --locked --manifest-path "$src/desktop-app/Cargo.toml" --target-dir "$src/desktop-app/target"
    exec "$src/desktop-app/target/release/android-agent-install" install "$src"
    ;;
  uninstall)
    [[ $# == 1 ]] || { printf 'Gunakan: %s uninstall\n' "$0" >&2; exit 2; }
    if [[ ! -x $src/desktop-app/target/release/android-agent-install ]]; then
      cargo build --release --locked --manifest-path "$src/desktop-app/Cargo.toml" --target-dir "$src/desktop-app/target" --bin android-agent-install
    fi
    exec "$src/desktop-app/target/release/android-agent-install" uninstall
    ;;
  --help|-h) printf 'Penggunaan: %s install | uninstall\n' "$0";;
  *) printf 'Penggunaan: %s install | uninstall\n' "$0" >&2; exit 2;;
esac
