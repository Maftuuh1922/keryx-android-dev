# Stock Android 17 graphics contract

This document separates the existing native graphics result from an Android UI.
The [Linux DRM scanout](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50777276525)
matches all 640 × 480 pixels and rejects an independently produced one-pixel
holdout. The [stock r8 data gate](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50775724612)
proves that the original Android 17 image mounts encrypted `/data`. Neither is
proof of Android display or completed framework boot.

The stock graphics diagnostic adds only an allowlisted logcat output, attached
through the existing output-only VirtIO console. No graphics backend, AVB,
SELinux, trusted image bytes, or persistent storage settings are overridden.
A completed GPU GET_DISPLAY_INFO transaction proves that the stock Android
kernel used the device. A 2D transfer/flush is only a scanout diagnostic until
the content and Android service/launcher state are verified.

## Why the Android compositor is a separate milestone

- [Stock Goldfish product code](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/product/generic.mk)
  includes emulator EGL and the Ranchu Vulkan HAL. ANGLE says nothing about
  where Vulkan will render.
- [Goldfish HostFrameComposer](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/hals/hwc3/HostFrameComposer.cpp#281)
  calls a host rendering service. [Upstream guest HostConnection](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/OpenglSystemCommon/HostConnection.cpp#73)
  defaults to the legacy pipe unless a compatible graphics transport is
  configured. Standard VirtIO GPU 2D provides neither the GLES protocol nor
  a host renderer.
- A [Cuttlefish guest software mode](https://android.googlesource.com/device/google/cuttlefish/+/refs/heads/main/host/libs/vm_manager/crosvm_manager.cpp)
  shows that CPU rendering plus standard DRM scanout is architecturally possible.
  It is a different signed guest with different vendor init, storage and
  graphics. Its [current example product](https://android.googlesource.com/device/google/cuttlefish/+/refs/heads/android17-qpr2-release/shared/swiftshader/device_vendor.mk#17)
  allows executable memory for SwiftShader. Do not copy that security relaxation
  or apply Cuttlefish settings to this stock Ranchu fixture.

Two distinct development routes: implement the compatible stock host renderer
protocol, or build an AOSP guest that explicitly supports our board's 2D scanout
while preserving its policy. A graphics-only library, if selected, is not a
second emulator: Rust still owns KVM, disks, PCI, DMA validation and device state.
Keep the renderer off by default until it is validated. Prefer a confined helper
without KVM descriptors, broad guest RAM, disks, network or shell. Advertise only
capabilities and fences actually supported by that renderer. A standard guest
source build has significant [machine requirements](https://source.android.com/docs/setup/start/requirements).

Android acceptance: guest graphics service initializes and remains registered;
`sys.boot_completed=1`; Android Launcher opens and appears in the actual
framebuffer; a deterministic input changes the actual guest state; then a signed
test APK can be installed and launched. Linux receipts, retrying service logs,
and mocked frames do not satisfy that test.

## Verified stock GPU milestone

[Hosted Android/KVM run](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50944845146)
completed `GET_DISPLAY_INFO` on `0000:00:02.0` (one 640×480 scanout)
and retained the encrypted `/data` mount and stock system image hash. It
did not observe a completed Android 2D transfer/flush. The original
`libEGL` logged `eglInitialize(...) failed (EGL_SUCCESS)`; Android init
reported SurfaceFlinger receiving SIGABRT. These logs establish the stage
of failure, not a fully identified native call stack.

The follow-up [stock loader diagnostic](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50945812197)
reproduced the same EGL failure and did not capture a direct stock Gfxstream
pipe error or a completed Android frame. Missing rendering compatibility is
the leading architectural issue, not a verified diagnosis of the exact failed
host operation.

The [Linux PCI touch test](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50945892121)
then proved that all six events in the fixed two-frame gesture reached Linux
evdev on the native VirtIO touchscreen. The fixed alternate X coordinate
reached the real guest but was rejected as positive evidence. This is not an
Android touch, application, or MCP test. No host input device is connected.

## Chosen renderer direction: Rust only

The project will use a first-party Rust renderer, not an optional C++
Gfxstream backend. The new [software raster crate](../render-rust/README.md)
and bounded passive wire decoder are independent foundations. Actual rendered
pixels and resource lifetime checks use Rust with no graphics-library
dependencies. They are not yet connected to the stock EGL guest. The official
wire protocol is used as documentation, not as a linked renderer.

### Isolated Goldfish pipe work

`native-vmm/src/goldfish_pipe.rs` models the [published Linux driver wire ABI](https://android.googlesource.com/kernel/common-modules/virtual-device/+/refs/heads/android16-6.12/goldfish_drivers/goldfish_pipe.c)
in Rust, with checked mock guest memory tests. It neither enumerates the
device for the stock guest nor creates EGL replies. It is not compiled into
the production VMM. The separate KRS1 host process smoke test verifies actual
rendering and readback; KRS1 is an internal test protocol, not a guest ABI.

Next gate before connecting any renderer: a separate authenticated test guest
must discover a real ACPI `GFSH0003` platform device and negotiate version 4/2.
Use the [x86 boot-parameters RSDP pointer](https://docs.kernel.org/arch/x86/zero-page.html),
validated reserved table placements, and a truthful interrupt model. Existing
boot lanes disable ACPI; don't modify their defaults. An ACPI device node or
a successful transfer isn't proof of EGL, GLES, or Android Home.

### Goldfish discovery fixture

The new opt-in `goldfish-pipe-smoke` lane constructs ACPI RSDP/XSDT/RSDT,
FADT, DSDT and separate FACS NVS. It reserves those pages in the x86 memory
map and announces the Goldfish platform endpoint `GFSH0003`, a 4 KiB MMIO
region at `0xd8000000` and a distinct IRQ 10. Normal Android and Linux
fixtures retain their existing ACPI-off behavior.

The fixture can extract the exact original `goldfish_pipe.ko` from
`x86_64/vendor.img` in the SHA256-pinned official Android 17 r8 archive.
The local read-only extraction yielded 28,008 bytes with SHA256
`e08cf0ceab65976c59a269eb45aed670ca8f669831ccb7fd55739ee1627cd976`,
and kernel vermagic `6.12.81-android16-6-g4f69fc7b210c-ab16167562`.
The extraction validates matching primary/backup vendor GPT and only
reads the ext4 data; it does not mount a host device or alter module
signing policy. Archive authenticity is not a claim of separate module
signature verification.

The explicit hosted test uses a minimal test PID 1 with the original
matched kernel/module. It is not stock Android boot. Its authored fixed
reply service is test-only; there is no EGL/GLES, app, remote input or
general host service connection. Do not treat its reply as a graphics
protocol result.

The standalone Linux driver gate now [passes on hosted KVM](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50949914977).
The original matched driver bound to the ACPI device, exchanged version 4→2,
received the exact 29-byte test reply via a wake IRQ, and consumed a
one-byte-alternate reply that was rejected as positive. Input files stayed
unchanged. Linux reported its normal out-of-tree/individual module-signature
taint for the archive-original driver; no signature policy switches were
introduced. This is a dedicated Linux PID 1 fixture, not Android `/init`
or a graphics response.

### Stock guest passive graphics-connection test

The original QPR2 guest graphics client opens `/dev/goldfish_pipe_dprctd`
and sends `pipe:opengles\0`; see
[guest qemu_pipe_open](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/qemupipe/qemu_pipe_guest.cpp).
The new opt-in stock lane keeps the existing GPU, disk and HVC functions while
enumerating the additional Goldfish ACPI endpoint. A bounded parser records
only exact recognized service selectors and closes the channels without
sending bytes. It refuses unsupported services instead of pretending an
EGL renderer connected. The independent gate still requires unchanged
stock bytes, initial and second stage, actual encrypted data mount, GPU
display-info completion, driver version negotiation and exact opengles
selector — no PUID, graphics reply, rendered frame, or Home assertion.

The [actual stock AOSP KVM run](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50950406732)
passed this passive gate. Both `opengles` and `GLProcessPipe` were observed
through the original Goldfish driver (version 4→2). GPU control and encrypted
`/data` remained verified and stock image hash unchanged. Zero graphics reply
bytes were sent. SurfaceFlinger still received SIGABRT and no Android frame
was observed. The subsequent Rust protocol work must use the real wire
semantics; no synthetic EGL version/config or capability claims.

### Rust protocol bootstrap (experimental)

The separate `aosp-render-bootstrap-probe` uses the same original stock
boot inputs, disks, GPU control and Goldfish hardware. The Rust crate owns
the named-service selector and stream decoder: it accepts the four zero
client-flag bytes for the supported legacy stream, handles the process
registration confirmation (little-endian 100), and supplies a host-owned
process ID for the life of the matching pipe. The owner boundary is a VM
session, not guest process authentication.

The first supported RenderControl query is
`rcGetHostExtensionsString` (10069): an actual empty feature list,
with the requested output capacity initialized to zero and a signed
little-endian result of one (NUL) or minus one for a zero-capacity probe.
This does not claim any EGL extensions or renderer version, capabilities,
configurations or rendered pixels. Unsupported requests close the relevant
transport; they must not return invented successful EGL responses.

The independent host process fixture and stock KVM gate are distinct:
the first exercises the wire library, and the second requires the real
Android guest to consume a complete 1028-byte reply via Goldfish DMA,
in addition to encrypted data and GPU control. Enqueueing bytes alone
does not count. The older reply-free probe remains unchanged in scope.

The [real stock KVM run](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50951331568)
passed. It recorded the original Goldfish driver, the stock 10069
request, the complete 1,028-byte response copied into guest memory,
and all eight bytes of the separate process registration ID read by
the guest. First and second init, encrypted mapper /data mount,
GPU GET_DISPLAY_INFO and stock system hash before/after all passed.
No EGL initialization, GLES context or Android frame was established.
The [independent native Rust host protocol test](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50951331777)
also passed 160 checks. The [first-party dependency/KVM regression](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50951486485)
passed after updating the dependency gate to allow only the exact two
local Rust crates with no registry dependencies.

### Explicit control and EGL-unavailable diagnostic

The next opt-in `aosp-egl-bootstrap-probe` preserves the previous
reply-free and extension-only modes. In the diagnostic mode, command
10000 returns the legacy RenderControl ABI value 1; it is a control
round trip, not a claim that a GPU renderer is ready. Command 10033
binds a real outstanding process registration scoped to the VM.
Command 10001 returns initialized major=0, minor=0, status=EGL_FALSE
when no actual EGL backend is available. Command 10002 likewise returns
zero-filled capacity and status 0; it is not a successful empty EGL
string. These layouts follow the
[QPR2 host implementation](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/host/render_control.cpp#281)
and [original guest EGL display initialization](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/egl/eglDisplay.cpp#144).

The stock gate requires the guest to consume the initial extensions and
version replies, bind a live process registration whose ID was read by
the guest, and subsequently consume the full 12-byte EGL-unavailable
reply on the verified render pipe. Only a decoded 10001 counts, not an
unrelated equal-sized string reply. No EGL initialization, GLES context,
config, frame, or Android UI is claimed.

The [hosted stock EGL diagnostic gate](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50952176489)
passed all inherited storage/GPU checks and the complete ordered proof:
extensions (1,028 bytes), process ID (8 bytes), control ABI (4 bytes),
actual live process binding, and the full 12-byte explicit
EGL-unavailable response read by the original Android guest.
The stock system SHA remained unchanged. The
[independent host diagnostic fixture](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50952176549)
also passed 117 opt-in stdio commands. Neither gate proves a successful EGL
display or Android rendering.

The next positive rendering milestone is a separate Linux KVM fixture
using authenticated Goldfish transport, real resource allocation and a small
documented RenderControl/GLES wire subset. A genuine draw must change the
expected RGBA pixels, with distinct read/draw targets and an independent
holdout. It must not advertise stock EGL support until the implementation
actually has usable EGL configs, context/surface lifecycle, shader/draw
operations and buffer/fence integration.

### Positive Linux guest-driven RGBA fixture (isolated)

The opt-in `goldfish-render-smoke` path exercises the existing authenticated
Goldfish driver with a narrowly scoped first-party Rust CPU backend. It
uses actual RenderControl context/surface/color-buffer allocation and binding
(10008, 10010, 10012, 10015, 10017), GLES2 clear and scissor commands
(2063, 2064, 2086, 2090, 2144), flush (10016) and raw RGBA8 readback
(10023). The command layouts are defined in the
[upstream generated RenderControl opcodes](https://github.com/google/gfxstream/blob/main/guest/renderControl_enc/renderControl_opcodes.h)
and the [GLES 2.0 specification](https://registry.khronos.org/OpenGL/specs/es/2.0/es_full_spec_2.0.pdf).
The renderer accepts only this bounded fixture subset. It does not expose
a successful EGL display or configuration to the stock Android guest.

The Linux fixture drives two clear/scissor patterns across independent
5×3 offscreen surfaces. A third fresh boot drives pattern A but deliberately
expects one different color-channel byte. The host independently checks
the real 60-byte RGBA response, live process registration and completed
guest DMA read, and the guest checks every byte before its exact PIO
receipt. No expected pixels are uploaded; the holdout changes only the
guest's expectation, not the actual rendered output. Stock boot paths
and prior negative EGL diagnostic gates are unchanged.

The [three-case hosted KVM matrix](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50956233137)
is verified. Pattern A and B each reported two real clear commands, one
flush, and exactly 60 actual bytes read by the Linux guest, and exited
successfully after the PIO comparison receipt. The independent wrong-byte
expectation boot demonstrated the same real read and was rejected with
the specific expected mismatch and exit status 1. Each scenario ran on
its own runner. Earlier sequential-run diagnostics proved pattern A but
did not reach the other guests' driver negotiation; the matrix solved
the test isolation issue without changing the renderer or the comparisons.
This is stronger than an internal process rendering test: genuine guest
commands now produce and read actual pixels across the Goldfish device.
It is still a minimal Linux fixture, not Android EGL, general GLES,
SurfaceFlinger, Android Home, APK, GApps, or performance proof.

### Positive Linux guest-driven shader and triangle validation

The isolated `goldfish-triangle-smoke` follows the real GLES2 wire subset
for an explicit offscreen test. It creates vertex and fragment shaders,
submits actual source, checks compile/link status, selects the linked
program and supplies guest vertex values. The Rust backend supports only
the implemented, tightly validated shader language subset and triangle
path; unsupported shader syntax/commands must never masquerade as general
EGL/GLES support. It runs no external emulator or graphics service.

Independent 8×6 scenes exercise actual geometry and color rather than
uploaded output. Pattern A maps clip-space vertices to pixel-space
(1,0),(6,0),(1,6), drawing red over blue; pattern B maps to
(7,0),(7,6),(2,6), drawing green over black. A separate holdout expects
one different channel byte while sending the same real pattern A.
The host oracle checks all 192 RGBA bytes, actual completed guest reads,
real process registration and typed compile/link/clear/draw/flush counts.
The separate guest calculates its expectations from pixel-center geometry.
These remain Linux fixture tests; stock Android EGL, general GLES,
SurfaceFlinger, Home and application rendering are not established.

The shader/vertex protocol fields were checked against the
[QPR2 generated GLES2 encoder](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/GLESv2_enc/gl2_enc.cpp)
and [opcode definitions](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/GLESv2_enc/gl2_opcodes.h), including the packed shader string (2254), raw vertex attribute data (2249) and compile/link output slots.

The [three-case hosted KVM triangle matrix](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50957368780)
passed. Each real Linux guest compiled two supported shader sources, linked
one program, cleared once, drew the supplied triangle, flushed once and
read all 192 bytes via the Goldfish driver. A/B matched independent
pixel-center oracles; the deliberate one-byte holdout produced the
same actual pattern and was rejected with the explicit mismatch.
All three runners independently verified their exact PIO and exit status.
The first-party Rust renderer has a genuine small shader IR and triangle
path, not a general-purpose GLSL compiler or a stock Android EGL backend.

### Positive Linux guest-driven texture and alpha composition

The opt-in `goldfish-texture-smoke` extends the isolated shader fixture
with a real bounded RGBA8 texture, explicit texture-unit binding, nearest
sampling with edge clamp, position and UV arrays, and straight-alpha
source-over. A supported vertex shader passes UVs as a varying; a supported
fragment shader samples the actual uploaded texture. It uses real guest
vertex coordinates for two triangles in one draw, not a fixed pixel image.

Each 8×6 scene uploads **only 16 bytes** (a 2×2 RGBA source texture);
the actual guest readback is 192 bytes. Pattern A uses normal UVs and
an opaque blue clear; B mirrors U and uses opaque white. Texture alpha
includes 255, 128, 64 and 0, requiring real blending of sampled colors
and the previous target, including a fully transparent sample. Host and
guest independently verify all output bytes. The wrong-byte holdout
changes only the guest expectation, never the output. The gate also
requires compiled/linked shader status, one correctly sized upload, one
clear, one textured draw, one flush and a completed guest DMA read.
No stock EGL success or general GLES compatibility is claimed.

Texture, uniform, attribute and blend wire formats were checked against
the [Android17-QPR2 GLES2 encoder](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/GLESv2_enc/gl2_enc.cpp)
and the [GLES 2.0 specification](https://registry.khronos.org/OpenGL/specs/es/2.0/es_full_spec_2.0.pdf).

The [three-case hosted texture KVM matrix](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50958755864)
passed. Both positive guests uploaded only 16 source bytes, compiled two
shader stages, linked a program, cleared and drew the UV-mapped quad,
flushed and read all 192 computed RGBA bytes. The independent guest and
host comparisons agreed exactly for normal and mirrored U scenes with
alpha blending. The third boot read the actual frame and rejected the
one-byte wrong expectation with the required specific error and exit
status 1. This verifies real source texture sampling and composition
over the Goldfish device; it is still an explicit bounded Linux fixture,
not proof of Android EGL or a functioning Android desktop.

### Real bounded configuration enumeration and selection

The independent `goldfish-config-smoke` lane makes the existing Rust
offscreen resource profile discoverable through RenderControl configuration
queries, rather than having the guest hardcode the configuration index.
It enumerates a concrete RGBA8888 offscreen profile with no depth,
stencil, multisampling, window support or conformant client API claim;
the requested attributes are matched against the actual available profile.
A matching request selects the usable configuration, whereas an unsupported
profile request returns no match. Real context and surface creation must
use the selected configuration and the clear/readback proof requires
actual resources created through that selection.

Each independent Linux fixture performs the four configuration queries
(number/attributes, packed table, a supported selection and a rejected
selection), creates the chosen resources, drives the existing two
clear/scissor patterns and verifies all 60 output bytes with an independent
oracle. The wrong-byte holdout again changes only the guest expectation.
This is a bounded fixture resource/configuration capability, not a claim
of general EGL configuration or EGL/GLES conformance; stock Android's
EGL-unavailable diagnostic and earlier fixture modes remain unchanged.

Wire format follows the
[QPR2 RenderControl encoder](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/renderControl_enc/renderControl_enc.cpp)
and [guest display initialization](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/egl/eglDisplay.cpp):
10004 returns the attribute count then config row count, 10005 returns
the requested matrix bytes followed by number of rows, and 10006
returns the requested config-index output slots followed by match count.
The selected host profile is explicitly nonconformant
(`EGL_RENDERABLE_TYPE=0`, `EGL_CONFORMANT=0`) and only supplies the
implemented RGBA8 pbuffer-style storage. This avoids advertising
full GLES2, a window, or a successful EGL version to the stock loader.

The [three-case hosted config-selection KVM matrix](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50959837363)
passed. Each original Linux Goldfish guest made four real config queries,
selected the RGBA8 profile and received no match for depth24, created
the selected resources and drove two clears/one flush. A and B each
read all 60 actual RGBA bytes and matched their independent expectations.
The deliberate wrong-byte expectation was rejected after a genuine
readback, with the exact expected error and exit status 1.

The next meaningful integration gate is real bounded framebuffer/texture
attachment and lifetime, framebuffer completeness and errors, and
capability queries restricted to implemented limits, then a test using
Android's actual libEGL and a real pbuffer/context. Stock QPR2's
`eglMakeCurrent`/RenderEngine needs considerably more than a config table.
No stock EGL success, SurfaceFlinger boot or Home has been demonstrated.

### Positive Linux guest-driven render-to-texture framebuffer

The opt-in `goldfish-fbo-smoke` tests a real texture-backed framebuffer,
resource binding, attachment and completeness checks. A 2×2 RGBA8
texture is allocated without uploading pixel content. The guest observes
an incomplete framebuffer before attachment, attaches the texture, then
requires complete status. Two clear/scissor operations really modify the
attached image. Guest `glReadPixels` must return all 16 computed bytes.

The guest unbinds the framebuffer and samples that **rendered** texture
onto the default 8×6 target using the validated shader/UV quad pipeline,
then flushes and reads all 192 bytes. A/B drive different colors and
coordinates, with B mirrored horizontally. Host and guest independently
compare both source and composed pixel arrays; the holdout intentionally
changes exactly one expected output byte. The host gates success on actual
source and final guest DMA reads, attachment-check counts, two FBO clears,
one default clear, one textured draw and zero source pixel uploads. This
is a true bounded render-to-texture fixture, not stock Android EGL/HWC
or general GLES compatibility. No stock guest security properties are
changed.

Wire shapes use the [Android17 QPR2 generated GLES2 encoder](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/GLESv2_enc/gl2_enc.cpp)
for framebuffer names/bind (2099/2052), texture attachment (2095),
status (2062), and raw readback (2140). The fixture also tracks limited
GL error state, enforces context-local framebuffer and texture lifetimes,
and reports only the actual bounded texture limit on its supported
integer query; unimplemented queries do not advertise success.

The [three-case hosted KVM FBO matrix](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50960512599)
passed. Each authentic Linux Goldfish guest verified one incomplete and
one complete framebuffer, then executed two source framebuffer clears.
All 16 rendered source bytes and all 192 sampled output bytes were read
by the guest; there were zero uploaded source pixel bytes. A/B matched
their independent oracles and the altered one-byte expectation was
rejected only after authentic render/readback, with exit status 1.
This proves a real render-to-texture path and not stock EGL initialization
or Android Home.

### Stock native Android visual capture attempt

`aosp-visual-probe` runs the same exact stock Android kernel, CPIO,
standard verified-boot parameters, read-only system image and private
scratch as the prior EGL diagnostic. It requests a fresh raw RGBA
output path, continues after the truthful EGL-unavailable response,
and observes the actual VirtIO GPU display. It only writes a frame
when the current scanout has complete guest-DMA/visible-flush provenance
since its selection and contains nonuniform visible pixels.
No fixed fixture image, reference pattern, desktop mockup, bootanimation
asset, or older SDK emulator screenshot is accepted. A successful
capture would still be only a stock guest scanout, not necessarily Home.

The root also requires first and second Android init, genuine encrypted
`/data` mount via HVC, actual userdata read, and successful GPU control.
If the observation reaches the real graphics failure or its time bound
without a qualifying frame, the probe fails with typed diagnostics and
publishes no image. This is designed to satisfy screenshot requests
honestly, even while stock EGL/SurfaceFlinger remain unimplemented.

### Opt-in Rust-to-system-EGL adapter (user-approved)

The user chose Rust plus a system GPU driver to accelerate the path
toward a real Android display. The VMM, guest transport and protocol
adapter remain first-party Rust. No Android Emulator/AVD executable,
C++ Gfxstream renderer or external virtual machine is used. The strict
CPU Rust fixture and the previous stock EGL-unavailable mode remain
available unchanged. The new optional mode uses local system
`libEGL.so.1` and `libGLESv2.so.2` through fixed typed FFI calls.

The host must initialize a genuine surfaceless EGL display, choose an
actual RGBA8 pbuffer config, create a real ES context and pbuffer, and
verify real GL clear/scissor/readback before opening the diagnostic
guest mode. Failure is an error, not a fabricated EGL version. Native
driver EGL version and bounded projected config table are served only
in the explicit host-EGL diagnostic probe. We strip window/client API
and conformance promises that the guest wire adapter cannot yet honor,
do not pass arbitrary host extensions through, and close on unsupported
operations. Reporting actual host driver version is not a claim that
the guest-facing GLES/EGL implementation is complete.

The new stock gate requires the exact original Android boot/storage,
Goldfish/PUID/RenderControl exchange, and completed guest reads of the
real driver version and config-count/config-table bytes. The separate
host test compares actual driver-rendered pbuffer bytes against an
independent oracle. This is the next step toward guest EGL resources
and SurfaceFlinger, not a stock Android screenshot.

The [real system-driver host CI](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50965027504)
passed with Mesa EGL 1.5 (llvmpipe software driver on the CI host):
two genuine pbuffer frames matched independent GLES shader draws, and
a hidden provider failed closed. The [stock Android host-EGL exchange
gate](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50965027350)
then passed on the original Android 17 AOSP guest. The guest consumed
the actual system driver version and full offscreen config table after
live Goldfish process binding; first/second init, encrypted userdata
mount, GPU control and unchanged stock SHA were also verified. This
establishes real driver metadata at the guest wire boundary, not a
stock Android window/context, full shader dispatch, Home, or physical
GPU acceleration.

### Positive guest-driven system-driver draw

The next isolated `goldfish-host-draw-smoke` fixture routes actual
RenderControl resource lifetime and GLES shader/program/vertex commands
from a Linux KVM guest through a first-party Rust adapter into a real
system EGL pbuffer context. It must verify real compilation, linking,
clear/draw and driver readback, rather than using the previous software
fixture as a substitute for system-driver rendering. The independent
8×6 triangle oracle checks all 192 RGBA bytes for two positive patterns
and rejects the deliberate one-byte wrong expectation after genuine
readback. This is a separate experimental driver-backed route, not
an external emulator and not a claim of stock Android Home.

The [three-case hosted system-driver draw matrix](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50965626439)
passed: both matched Linux KVM guests issued two actual shader compiles,
one link, one real clear and draw, one flush and a completed 192-byte
guest readback. The separate wrong-byte holdout was rejected after the
actual driver draw and read, with the specific required exit status.
The system driver is Mesa (software llvmpipe in hosted CI), not an
Android Emulator or a linked C++ Gfxstream implementation. A Rust
worker owns its EGL context and the current bounded render stream.
Stock Android has independently consumed the host EGL version and
config table, but this persistent guest drawing path is not yet wired
into stock window/context/composer lifecycle and does not establish
Android Home or physical GPU acceleration.

### Experimental stock context gate

The separate `aosp-host-context-probe` reuses the driver-backed EGL
configuration and the persistent Rust-to-system-driver lane. It
requires the stock guest to read a real nonzero context handle, a
real pbuffer handle, and the successful make-current reply for
those same resources on a live, verified guest process lease.
The evidence is based on completed guest DMA reads, including
partial-read rejection, not on the initial isolated Mesa probe.
Only the new experimental lane offers additional context-creation
capability; metadata-only and CPU Rust modes remain unchanged.
The design is deliberately not a conformance claim: native window
presentation, broad GLES protocol support, gralloc/HWC and
SurfaceFlinger remain separate gates. A negative stock run records
bounded opcode/refusal diagnostics, not a manufactured screenshot.

### Driver compatibility diagnosis

The first stock-context CI attempt
([50967192299](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50967192299))
passed all 139 Rust tests and preserved the official AOSP image. It
reached second-stage init, encrypted userdata, GPU control, and a full
driver-backed EGL table read, but no positive stock choose/context/
pbuffer/current receipt followed. A failed run is not a screenshot.

A documented platform difference is relevant: Mesa can build with
or without GLES1. [Mesa's EGL build documentation](https://docs.mesa3d.org/egl.html)
identifies separate GLES1/GLES2 options; [Debian's accepted 26.2.8-2
source update](https://tracker.debian.org/news/1831753/accepted-mesa-2628-2-source-into-unstable/)
re-enabled GLES1. A genuine runtime probe is required before exposing
the ES1 bit, even when a driver row lists it. The modern Ubuntu driver
and a separate Debian system-driver environment are compared without
changing the AOSP image, VMM, or security settings. The latter is a
host environment only, not a second Android emulator or VM engine.
The stock gate requires actual consumed resource replies in both cases.

The diagnostic reports only bounded numeric configuration selection
outcomes, typed EGL string receipts, fixed graphics failure categories,
and the actual ES1 driver probe result/error. The guest wire and
system driver must pass the same proof. We do not advertise the
no-config/surfaceless extension shortcut: the pinned guest maps
NO_CONFIG to a selected configuration and NO_SURFACE to a dummy
pbuffer, which is insufficient to demonstrate the Khronos extension
semantics on this limited guest-facing implementation.

**Verified result:** [Debian Mesa 26.3.2-2 stock KVM job,
157349200630](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50968912230/job/157349200630)
passed on the original Android 17 system image. The actual Mesa ES1
pbuffer clear/readback preflight succeeded. Stock tried ES3 and ES2
window/recordable configurations (zero matches), then the simplified
ES1-default selection returned one real row. The guest *consumed* the
selected config index, nonzero driver-backed context and pbuffer
handles, and successful make-current reply for those resources. The
typed checkpoint reported exit 0, all inherited proofs true, no
missing or duplicate markers, and unchanged stock-system SHA.
This is the first verified stock guest EGL context binding for this
independent Rust VMM. It does not prove a displayed Android frame,
SurfaceFlinger readiness, Launcher, app launch, or physical GPU speed.
The same run observed refused wire opcode 2108, the next graphics
integration checkpoint.

### Current-context GLES wire progression

Stock Android's first refusal after verified current EGL binding was
opcode 2108 (`glGetError`). The pinned [QPR2 generated GLES encoder
contract](https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/GLESv2_enc/gl2_enc.cpp)
uses a header-only eight-byte request and a four-byte GLenum reply.
The Rust bridge now preserves actual driver context errors across
valid operations and forwards the current context's error state
exactly once; it does not return a fabricated success. Independent
Mesa tests induce GL_INVALID_ENUM, verify the nonzero result then
the cleared state, and check that separate contexts do not leak
one another's errors.

The new stock gate `aosp-host-gles-probe` requires historical real
stock context/pbuffer/current receipts and subsequently a fully
consumed driver glGetError reply and a correctly sized allowlisted
glGetIntegerv result on that same verified process/pipe binding.
Partial DMA and lease-revocation negative cases must not pass.
A short observation window records capped integer/string replies and
any subsequent unsupported wire operation. The guest cannot supply
native driver pointers. The system driver dialect has a bounded set
of scalar/vector queries and fixed graphics state operations; GLSL
precision replies use the actual Mesa query. Guest caps are limited
to implemented wire functionality, not a claim of GLES API
conformance. The raw driver's ES3 string is not advertised as guest
capability. This gate is not a frame or Android Home proof.

**Verified stock result:** [Debian Mesa stock GLES CI
50970236342](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50970236342)
passed: eight completed real glGetError replies and four driver integer
queries (combined texture units, texture size, cube-map size,
renderbuffer size) were consumed by stock Android on its verified
context. Both GleS error flags and integer output widths were checked;
the unchanged official system image and inherited boot proofs passed.
The subsequent stock GL vendor/renderer strings were consumed; the
version query returned no supported guest protocol version string.
No later refused opcode was seen in the bounded observation. This
is why a real broader GLES implementation, not a made-up GL_VERSION
string, is the next engine requirement.

### Real system GLES texture and framebuffer resources

The driver worker now accepts a bounded, typed QPR2 GLES2 texture/FBO
subset with generated guest names mapped to actual driver objects.
It handles texture generation/binding, level-zero RGBA8 allocation and
subimage updates, FBO attachment and status, and driver readback.
Packet framing is heap-allocated only after opcode and size validation
(up to a 64×64 RGBA8 transfer); guest addresses never become native
pointers. Per-context quotas and texel-coverage tracking prevent
reading uninitialized storage. Reallocations reset coverage; attachments
retain their true storage when texture names are deleted while an FBO
is unbound. A positive texture-size cap is bounded to 64, not a claim
that large Android window buffers or sampling shaders are supported.

Two independent 4×3 process/stock-wire test scenes exercise real Mesa
FBO clear and offset subimage readback (8 source bytes, 48 output bytes
per read). Exact byte comparison and deliberate mismatch/ownership/
span controls protect against success from uploaded pictures or stale
buffers. This is driver/stock-protocol infrastructure, not an actual
stock Android-rendered frame. Real Android publication via shared
color-buffer lifetime, gralloc/EGLImage, HWC and scanout is still open.

### Stock display publication contract (source research, not implemented)

Current Google AOSP r8 vendor-build fingerprint is the
sdk_phone64_x86_64 target, not the named minigbm variant. The actual
stock pbuffer command trace and the pinned ranchu init/allocator
sources favor the Goldfish gralloc path. The actual allocator and
composer choice must still be confirmed from guest behavior.
Under [QPR2 HWC3 HostFrameComposer](https://android.googlesource.com/device/generic/goldfish/+/refs/heads/android17-qpr2-release/hals/hwc3/HostFrameComposer.cpp)
client-composed goldfish colorbuffers can reach a display through
`rcSetDisplayColorBuffer` (10040, display ID and buffer handle) and
`rcFBPost` (10018, handle) rather than a VirtIO scanout transfer.
A capture must prove the actual stock post of a fully populated
live shared buffer, never substitute a synthetic VirtIO framebuffer.
The shared allocator uses `rcCreateColorBufferDMA` (10035) and the
refcount pipe to bind buffer lifetime to duplicated native handles.
The process-local context namespace cannot stand in for the
VM-local, refcounted shared colorbuffer store. If stock actually
selects minigbm/DrmClient instead, the separate actual VirtIO scanout
gate remains needed. Native sync/fences may only be advertised
when their real semantics are implemented; synchronized fallback
must be verified, not fabricated.

### CI failure classification and actual-driver capture lane

At commit 9c2c3c96 the [texture/FBO host CI](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50970965549)
verified both 4×3 pixel patterns, 8 uploaded bytes and 96 combined clear/
subimage readback bytes per scene, the one-byte holdout, and all seven
negative controls. [Stock GLES regression](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50970965486)
also passed. Two jobs were red for distinct reasons:

* [Ubuntu context comparison](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50970965564/job/157355989092):
  actual ES1 creation failed with EGL_BAD_ALLOC, all 39 stock
  config choices returned zero matches, and no binding was created.
  Debian's real context job passed. Ubuntu is now a named capability
  control; it accepts only the complete verified negative signature
  or a future real positive result. Unexpected failures still fail.
* [Old visual capture](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50970965518)
  deliberately used EGL-unavailable negotiation and did not capture
  a screen. Its strict negative-control workflow remains available.
  The positive visual workflow now boots stock AOSP with the verified
  Debian system Mesa configuration, not the unavailable path.

The new `aosp-host-visual-probe` requires real stock driver binding
and GLES replies, then resets **only capture evidence** so stale
pre-context pixels cannot pass. All visible pixels must subsequently
arrive through actual guest DMA and in-bounds flush, with a nonuniform
visible frame. No image is exported until these conditions are
observed, and no appearance is called Android Home without separate
launcher/boot evidence. This is a VirtIO scanout proof; the alternate
ranchu Goldfish posted shared-colorbuffer route remains unimplemented.

The experimental ES2 transport version and GLSL ES 1.00 ceiling are
returned only after validating the current Mesa context's native
version and an actual scratch ES 1.00 shader compile/link. This is
an explicit transport ceiling following the QPR2 host design, not
an assertion of complete GLES2 conformance. The expanded bounded
compiler accepts checked straight-line sources, returns real link/
compile/reflection results and active symbols, and drives actual
uniforms and a texture sampler at the verified unit. Unsupported
operations and extension/capability claims remain bounded.

An isolated Goldfish address-space register model (PCI ID 607d:f153)
also tests checked allocation/free and handle/ping-page registration
against the pinned kernel ABI. It is deliberately not exposed to stock
PCI until BAR backing, mapping, reuse zeroing and the actual supported
gralloc services are implemented and verified; no successful ping
service or colorbuffer presentation is manufactured by this model.

A read-only extraction of the official SDK r8 vendor member confirmed
the actual `/lib/modules/goldfish_address_space.ko` (34,552 bytes,
SHA256 `da4e5db14b776689bbfca4e980b5b5853ce2bcc64494bbf8debd3eef85495d7a`,
alias `pci:v0000607Dd0000F153sv*sd*bc*sc*i*`, no module dependency).
The stock vendor ext4 image hash was
`b0726f6c991c9f0c34b9936bc8d4569a3b0586b18d433edd5e5378a60d0addd3`.
Reverify this module from the full authenticated archive in the
future device CI gate. BAR0 is 32-bit control memory; BAR1/2 are a
64-bit non-prefetchable shared aperture. This confirms the guest
module ABI, not that the new model is attached to the running VM.

### Actual stock GLES version receipt and next physical device

On [bb9000e stock GLES](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50972743411)
the guest consumed the bounded experimental GLES2 version string
(60 bytes) and GLSL ES 1.00 string (52 bytes). Both Ubuntu capability
control and Debian positive context jobs
([50972742982](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50972742982))
concluded success under their distinct proof criteria. The actual-driver
[visual gate](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50972742967)
observed 16 glGetError and 12 integer receipts, no refused wire opcodes
in the bounded log, and no actual completed scanout. It correctly
failed without an image. This is evidence of progression in real
Android, not a working display.

The address-space model is now connected to KVM in two dedicated
experimental lanes. Bus 0 slot 9 function 0 implements the documented
607d:f153 Type-0 PCI endpoint. BAR0 is a 4KiB control range at
0xd8100000, separate from the existing Goldfish pipe. BAR1/2 expose a
64MiB non-prefetchable 64-bit aperture at 0xe0000000. The KVM memory
slot is installed only while the PCI memory bit and fixed BAR address
are valid, removed for sizing/disable/relocation, and owned by that
VM only. Allocations and frees zero the actual bounded aperture while
the vCPU is stopped; guest RAM registration validates a complete
ordinary-RAM ping page and never treats a guest-supplied address as a
host pointer. Unsupported host services fail closed.

The independent Linux fixture `pci-address-space-smoke` maps only the
specific discovered PCI resources, verifies two distinct live 4KiB
allocation patterns, frees/reuses one and verifies real zeroing and
the other page's unchanged content. The stock `aosp-address-space-probe`
requires actual guest driver PAGE_SIZE/PHYS_START configuration,
actual handle and validated ping-page registration echoes, and inherited
stock init/encrypted-data/GPU proof; it must fail rather than fabricate
a service or frame. These are separate gates: Linux aperture proof,
Android driver registration, then actual supported gralloc ping,
native-handle import/lifetime, SurfaceFlinger drawing and HWC post.

The independent Linux PCI guest passed with three actual allocations and
frees, 24,576 bytes scrubbed, and six status receipts
([native KVM CI 50974208535](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50974208535/job/157366681853)).
The separate stock image in that run configured BAR1 and read the actual
handle and validated ping-page echoes; it did not pass the overall gate
because userdata and the allocator service had not completed.

The opt-in `aosp-address-service-probe` implements normal Goldfish
host-memory allocator selector 5 (not shared-slot selector 6). The
stock driver uses synchronous MMIO and does not enable PCI bus
mastering; both mailbox directions are limited to the validated 40-byte
ordinary guest RAM span. A mapping requires an entire, exclusively
owned live BAR1 reservation, actual zeroing, and a real mailbox reply;
free and handle destruction release only that owner's mappings.
Unsupported or overlapping requests receive failure, never a dummy
graphics result. The new CI requires stock /data and GPU evidence
plus genuine selector-5 open and map receipts with cumulative
mailbox counts. An observed guest write in a mapped range is additional
diagnostic evidence, not a rendered Android frame. This gate is not
a claim that SurfaceFlinger or Launcher works.

The stock selector-5 allocator passed
[CI 50974978609](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50974978609):
the real guest opened two services, mapped two exclusive BAR ranges,
freed one, consumed five mailbox responses and wrote into a mapped
range. Encrypted userdata and the GPU queue passed; stock image hash
was unchanged. The earlier registration-only mode disables selector 5
on purpose and now tests the exact unsupported-selector failure as a
separate negative control. It cannot pass on an unrelated fault or
claim a completed allocator or userdata mount.

The actual-driver visual lane now includes that allocator and a first-
party Rust VM-scoped color-buffer registry for compatible RGBA8
formats. The QPR2 stock allocator opens `pipe:refcount` before
rcCreateColorBufferDMA (10035), reads the actual returned buffer
handle, and writes its four little-endian bytes to the separate pipe.
The write-only endpoint rejects reads; a handle must first have been
read through guest DMA before the refcount can be bound. A bound
buffer survives its creator process until final pipe close; the
unbound allocations and total image storage are bounded. This is a
real allocated buffer, not a frame. Visual CI still requires an
actual complete nonuniform guest scanout, not merely an initialized
buffer, successful EGL, or a receipt message. Native-handle import,
pixel provenance, HWC posting, and Android Launcher remain separate
requirements.

Stock visual CI [50978164916](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50978164916)
passed the isolated host transport test after installing signed Mesa
runtime libraries. Actual Android then created 21 color buffers, read
21 returned handles, attached 21 refcount FDs and closed all 21, with
no allocation or refcount rejection and no leaked storage. The first
16 recorded refused requests were all rcSetWindowColorBuffer (10015).
The stock system image remained unchanged. This is direct evidence of
the next missing graphics operation, not proof of a frame.

QPR2 also attaches color buffers to offscreen pbuffers. A validated
10015 attaches the requested extant color buffer to an actual surface;
it does not create pixels. 10016 is the synchronous flush with an i32
status, 10031 is asynchronous with no guest reply. A successful flush
requires actual Mesa-rendered, fully defined pixels read from the
bound draw surface and copied into that same live registry buffer.
A successful attach or flush is still not a primary-display HWC post
or proof of Launcher. The visual test publishes pixels only after its
existing independent scanout gate succeeds.
