# Stock Android graphics: compatibility and acceptance gates

**Base:** native-vmm at d4a8606c; Google AOSP Android 17 API 37.2 x86-64 r08. Rust owns the guest protocol; system Mesa executes GLES commands. No external emulator or C++ Gfxstream renderer. **No stock scanout or Android Home has been verified.**

At baseline, [27 of 28 GitHub Actions runs passed](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50999693839). The guest made 210 integer queries before being refused at **2072 glCopyTexSubImage2D**, not 2071 glCopyTexImage2D. The reviewed and hardened 2072 candidate passed 70 renderer tests (including six copy tests), 113 VMM tests and 21 verifier checks (six baseline, 15 controls). The native release build succeeded. That is **183 Rust tests plus 21 verifier checks**, not Android boot success.

## Compatibility matrix

Observed = seen in stock guest; tested = bounded behavior, not a conformance claim. Pending items must not be advertised.

| Family | Evidence and current scope | Pending |
|---|---|---|
| EGL and ownership | Observed real config enumeration, context/pbuffer and make-current. Serialized driver execution; translated handles. | Limited context/surface leases. Test thread affinity, lifecycle, share groups, explicit process grants and disconnect cleanup before expanding. |
| Programs | Tested actual compile/link, reflection, uniform lookup and selected setters. | Limited shader source, loops, external samplers, program counts, attributes/samplers and deferred deletion. |
| Textures and copy | Observed real 10020 EGLImage texture imports. Tested level-zero RGBA 2D unit 0 uploads, subuploads, parameter changes and retained backing. Candidate 2072 uses actual Mesa pixel copying; unknown source provenance remains unknown in corresponding destination texels, and previously defined destination pixels are invalidated where overwritten by unknown data. | Not general multi-unit, pixel-store or 2071 support. Refuse physical same-image feedback and readout of unproven data; preserve untouched destination texels. Actual completed nonempty driver copies, known/copied pixels, errors and no-ops are counted separately. |
| Buffers / vertex | Observed buffer generation, allocations and subuploads. Tested bounded array/index buffers, initialized ranges, vertex pointer data/offset, draws and indexed offset. | Attribute 0 restrictions. More attributes, client index data, deferred references and broader layouts are not proven. |
| FBO / raster | Tested FBO/RBO creation, color/depth/stencil attachment subset, completeness, viewport, scissor, masks, blending, clear/read. Stock reached framebuffer state queries. | Limited attachment queries/formats. A draw by itself does not initialize every pixel. Preserve storage-level coverage and per-context errors. |
| Color buffers and displays | Observed allocator mappings, color refcount leases, 10015 window attachment, display create/pose 10062/10063. Bounded 10016/10031 producer flush tested in fixtures. | Neither window flush nor EGLImage import establishes primary presentation. Check dimensions, content generation, completion, ownership and orientation. |
| Synchronization | Tested serialized driver execution and cross-context image visibility in bounded paths. | Native acquire/release/present fences and guest RC sync handles are separate from host ordering. Never signal fictitious completion. |

## Presentation: three separate provenance paths

The [QPR2 RenderControl opcode table](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/renderControl_enc/renderControl_opcodes.h) defines **no rcPostLayer**. Unchecksummed [10040 rcSetDisplayColorBuffer](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/renderControl_enc/renderControl_enc.cpp#1599) is 16 bytes: opcode, length, u32 display ID, u32 color-buffer handle, with i32 reply. [10018 rcFBPost](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/renderControl_enc/renderControl_enc.cpp#757) is 12 bytes: opcode, length and u32 handle; no reply.

- **DRM / VirtIO 2D:** [ClientFrameComposer](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/hals/hwc3/ClientFrameComposer.cpp#150) uses DRM flushToDisplay. HostFrameComposer may also select DRM for minigbm. Keep the existing VirtIO verifier: real backing and transfer, active scanout selection, flush and complete pixel provenance.
- **Goldfish client target:** [HostFrameComposer::post](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/hals/hwc3/HostFrameComposer.cpp#784) calls 10040, 10018 and transport flush. Add a distinct HWC verifier: authorized primary display, same live backing and generation, synchronized producer, full primary-sized content, accepted post. Reject stale/unassociated handles, incomplete coverage, absent post or unmet fences. Never relabel as VirtIO.
- **Negotiated composition:** [HostFrameComposer](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/hals/hwc3/HostFrameComposer.cpp#696) selects 10037/10058 Compose/ComposeAsync or 10060/10061 without-post variants for minigbm. Validate layers and actually compose. Without-post requires independent display submission. RC native sync family 10029/10030/10036/10032/10059 is create/client wait/server wait/destroy/async destroy, not unconditional success.

Sources describe possible routes, not which one this stock guest ultimately used. Record image gralloc property, active HWC, negotiated extensions, actual RC calls and DRM transfers. Neither an offscreen 384×384 Skia priming buffer nor an arbitrary surface readback is a screenshot.

## Next gates

1. Run stock CI against 2072. Record first rejected opcode/selector/reason and a separate count of real nonzero driver copies. [Encoder](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/GLESv2_enc/gl2_enc.cpp#795): 40 bytes, eight 32-bit arguments, no reply. [Skia](https://android.googlesource.com/platform/external/skia/+/refs/heads/android17-qpr2-release/src/gpu/ganesh/gl/GrGLGpu.cpp#3716) may detach a scratch FBO afterward; no guaranteed post or readback.
2. Prove route-specific primary presentation with intact synchronization, then two distinct guest-generated frames. Never attach a fallback screenshot to a failed boot.
3. Independently verify boot completion, Launcher resumed, Android input, APK installation and opt-in agent interaction. Benchmark an actual Android workload on named Linux/KVM hardware, not the minimal Linux guest.
