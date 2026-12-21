# Android 17 reaches framework startup on the native Rust VMM

[Full stock serial diagnostic](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50773131579).
Nothing here is a Home screenshot or evidence of `sys.boot_completed=1`.

- The original `fs_mgr` uses a temporary read-only mount of `/dev/block/vdc`, unmounts it, and requests metadata encryption for `/data`. That temporary mount is explicitly not accepted as final evidence.
- After the stock guest invoked encryption, the kernel mounted the same userdata filesystem UUID through `dm-6` read/write, after an intervening check mount. Stock init then entered `post-fs-data`, and the stock `vdc --wait cryptfs init_user0` command returned exit status 0. The host recorded completed userdata reads, writes, and flushes; the hash of the original stock system image was unchanged. None of this alters the guest encryption policy.
- The unmodified guest started zygote and `system_server`. SurfaceFlinger repeatedly received SIGABRT during startup; Binder consequently could not resolve `SurfaceFlingerAIDL`. The serial trace does not identify the native abort call. [AOSP starts SurfaceFlinger before it publishes its Binder service](https://android.googlesource.com/platform/frameworks/native/+/refs/heads/android17-qpr2-release/services/surfaceflinger/main_surfaceflinger.cpp#99).
- The pinned stock guest loads the virtio-gpu kernel module, but merely loading it does not create a connected KMS device or a renderer. Its default [Ranchu host compositor](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/hals/hwc3/HostFrameComposer.cpp#281) expects a host rendering protocol. A Rust VirtIO GPU 2D scanout needs an independent Linux DRM test before stock Android graphics can be assessed.

## Strict encrypted data mount passed

[Stock HVC1 KVM verification](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50775724612) captured the original Android `vold` result:

```text
[libfs_mgr] __mount(source=/dev/block/mapper/userdata,target=/data,type=ext4)=0: Success
```

The verified device-mapper alias is explicitly `userdata`; never treat an arbitrary mapper name or a raw `/dev/block/vdc` mount as this result. The same run verified second-stage init, actual userdata reads, and an unchanged stock system image. This stage stops at the storage proof and is not an Android UI or APK release.
