# Android Agent Home: opt-in host helper

The helper is separate from the Android emulator and Android Studio. It only acts on a booted, matching local AVD and never automatically changes the Android Home role.

1. Build the first-party APK from the source in [guest-home](../guest-home), then start the AVD and wait for Android to finish booting.
2. Build the host tool with `cargo build --release --locked --manifest-path rust-cli/Cargo.toml --bin android-agent-home`.
3. Verify the emulator and the exact AVD name. If more than one AVD matches, explicitly pass the intended local serial after the verb.

```sh
rust-cli/target/release/android-agent-home check --avd Android17_API37.2
rust-cli/target/release/android-agent-home install --avd Android17_API37.2 --apk guest-home/build/android-agent-home.apk --confirm
rust-cli/target/release/android-agent-home settings --avd Android17_API37.2 --confirm
```

Install only an APK you trust. The helper copies it into private temporary storage, then checks that the inspected file's APK application ID is the first-party package. This keeps the analyzed and installed bytes together; it is not a signature or provenance guarantee. The SDK requires Platform-Tools and Command-line Tools (`apkanalyzer`), plus a Java runtime supported by the SDK.

The `settings` command opens Android's Home chooser. Select Agent Home there yourself. To go back, reopen **Settings → Apps → Default apps → Home app** and choose the original launcher. Leave the bundled system launcher installed. If desired, uninstall Android Agent Home using Android’s normal app settings.

`install --open-settings` can open the chooser as a separately requested opt-in after installation; the role is still not changed. Success rows are TSV: `READY`, `INSTALLED` or `SETTINGS`. If optional Settings fails after the install, the `INSTALLED` row still reports the completed installation and the command reports the later failure separately. SDK/validation errors go to stderr.
