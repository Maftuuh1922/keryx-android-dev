## Android Agent for Linux 0.2.0

- Optional **Android Agent Home** for the Android guest: redesigned app icons, dock and searchable app drawer. Stock Android remains available.
- Native Rust Linux desktop for creating, launching and managing Android virtual devices. The Android SDK, Android system images and Google apps are not bundled.
- Verified on the official **Android 17 AOSP (API 37.2)** image with KVM.

### Downloads

| File | Purpose |
| --- | --- |
| `Android-Agent-for-Linux-Desktop-x86_64.tar.gz` | Linux desktop, Rust command-line tools and optional local MCP server. Requires GTK 3 and glibc 2.39 or later. |
| `android-agent-home.apk` | Optional Home app for the Android emulator. It does not replace your Android image. |
| `android-agent-home.png` and `android-agent-drawer.png` | Captures from the verified Android emulator. |
| `SHA256SUMS` | Verify the integrity of the downloads. |

After extracting the desktop package, run `./desktop-app/target/release/android-agent-install install` from inside the extracted directory. Open **Android Agent for Linux** from the application menu. If a previous version is installed, use the same command with `uninstall` first. This removes the Linux desktop integration, not AVDs or the SDK.

To use the APK, start an AVD in the app, expand **Tampilan Android opsional**, then choose the APK. In Android, select **Android Agent Home** as the Home app. To undo the change, choose the original Home app in Android's default app settings. This preview APK uses a release-specific test signing key; future preview builds with a different key will require uninstalling Android Agent Home from the guest before installing the newer APK.
