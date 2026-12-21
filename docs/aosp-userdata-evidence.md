# AOSP userdata KVM checkpoint

[First four-disk run](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50772047204), commit `aa64e8465da0d8485ac9dbc379de8c49d9e68902`:

- Stock Android 17 registered `vdc`, 12,582,912 sectors, and the native VMM completed reads from the userdata backing at `00:05.0`.
- Original guest `fs_mgr` confirmed `/metadata`, `/system`, and `/vendor`; the stock system image SHA-256 matched before and after.
- Guest bootstrap activated 51 stock APEX packages and started vold, keystore2, and the stock KeyMint service. Separate disposable userdata allocation grew from 6,544 to 361,768 host 512-byte blocks and metadata checksum changed.
- The bounded worker ended without a confirmed encrypted-mapper mount at `/data`. Successful setup or writes alone do not prove the final mount. Android framework completion, Home, input, and APK execution have not been observed.

Stock vold generally sends INFO to logd, not the kernel serial console. This is an observability limitation, not evidence that a mount either succeeded or failed. Capture bounded COM1 diagnostics to isolate actual boot failure; Linux VirtIO console validation is separate before attempting an authorized stock diagnostic output channel.
