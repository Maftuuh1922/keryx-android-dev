#!/usr/bin/env bash
# Build a locally signed test APK using Android SDK Build Tools. No Gradle.
set -euo pipefail
die() { printf 'Agent Home build: %s\n' "$*" >&2; exit 1; }
[[ $# == 0 ]] || die 'Use ANDROID_HOME=/path/to/sdk ./guest-home/build.sh'
root=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
[[ $sdk = /* && -d $sdk ]] || die 'Set ANDROID_HOME to the absolute Android SDK directory.'
for tool in javac jar keytool zip sort; do command -v "$tool" >/dev/null || die "Missing $tool (install JDK 17+ and zip)."; done

# Allow build version pinning when reproducing a specific SDK setup.
api=${AGENT_HOME_COMPILE_API:-}
if [[ -z $api ]]; then
  api=$(for f in "$sdk"/platforms/android-*/android.jar; do
    [[ -f $f && ${f##*/platforms/android-} =~ ^([0-9]+)/android\.jar$ ]] && printf '%s\n' "${BASH_REMATCH[1]}"
  done | sort -n | tail -1 || :)
fi
[[ $api =~ ^[0-9]{2,3}$ ]] && ((10#$api >= 35)) || die 'Install official SDK Platform Android API 35 or newer.'
android_jar="$sdk/platforms/android-$api/android.jar"
[[ -r $android_jar ]] || die "SDK Platform Android API $api is missing."
tools=${AGENT_HOME_BUILD_TOOLS:-}
if [[ -z $tools ]]; then
  tools=$(for d in "$sdk"/build-tools/*; do
    v=${d##*/}
    [[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && -x $d/aapt2 && -x $d/d8 && -x $d/apksigner && -x $d/zipalign ]] && printf '%s\n' "$v"
  done | sort -V | tail -1 || :)
fi
[[ $tools =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die 'Install a stable version of the official SDK Build Tools.'
bin="$sdk/build-tools/$tools"
for tool in aapt2 d8 apksigner zipalign; do [[ -x $bin/$tool ]] || die "Missing $tool under $bin."; done

# Debug certificate only. Created outside the repo, no global settings changed.
key_root=${ANDROID_USER_HOME:-$HOME/.android}
[[ $key_root = /* ]] || die 'ANDROID_USER_HOME must be absolute.'
key="$key_root/agenthome-debug.keystore"
(umask 077; mkdir -p -- "$key_root")
work=$(mktemp -d)
key_tmp=
cleanup() {
  find "$work" -depth -delete
  if [[ -n $key_tmp ]]; then find "$key_tmp" -depth -delete; fi
}
trap cleanup EXIT
if [[ ! -e $key && ! -L $key ]]; then
  key_tmp=$(mktemp -d "$key_root/.agenthome-key.XXXXXXXX")
  (
    umask 077
    keytool -genkeypair -noprompt -keystore "$key_tmp/key" -storetype PKCS12 \
      -storepass android -keypass android -alias agenthome-debug \
      -keyalg RSA -keysize 2048 -validity 10000 -dname 'CN=Agent Home Local Debug'
  )
  # Atomic installation; don't overwrite an existing key.
  ln -- "$key_tmp/key" "$key" || [[ -f $key && ! -L $key ]] || die 'Could not create the debug key.'
fi
[[ -f $key && ! -L $key && -r $key ]] || die 'The expected debug keystore is not a readable regular file.'

mkdir -p "$work/gen" "$work/classes" "$work/dex" "$root/build"
"$bin/aapt2" compile --dir "$root/res" -o "$work/res.zip"
"$bin/aapt2" link -I "$android_jar" --manifest "$root/AndroidManifest.xml" \
  --min-sdk-version 29 --target-sdk-version 35 --version-code 1 --version-name 0.1.0 \
  --java "$work/gen" -o "$work/unsigned.apk" "$work/res.zip"
mapfile -d '' -t sources < <(find "$root/src" "$work/gen" -type f -name '*.java' -print0 | sort -z)
javac -encoding UTF-8 -source 8 -target 8 -bootclasspath "$android_jar" -d "$work/classes" "${sources[@]}"
jar cf "$work/bytecode.jar" -C "$work/classes" .
"$bin/d8" --release --min-api 29 --lib "$android_jar" --output "$work/dex" "$work/bytecode.jar"
(cd -- "$work/dex"; touch -t 200001010000 classes.dex; zip -q -X "$work/unsigned.apk" classes.dex)
"$bin/zipalign" -f 4 "$work/unsigned.apk" "$work/aligned.apk"
"$bin/apksigner" sign --ks "$key" --ks-key-alias agenthome-debug \
  --ks-pass pass:android --key-pass pass:android --v4-signing-enabled false \
  --out "$work/final.apk" "$work/aligned.apk"
"$bin/apksigner" verify "$work/final.apk"
cp -- "$work/final.apk" "$root/build/android-agent-home.apk"
printf '%s\n' "$root/build/android-agent-home.apk"
