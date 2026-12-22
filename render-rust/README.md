# Keryx Rust software renderer

This independent, standard-library-only crate implements a bounded real CPU
rasterizer. It does not link Gfxstream, C++, Mesa/GL driver libraries, or another
emulator. The rendered framebuffer is generated from actual triangle inputs;
the fixture is not an Android screen.

Current implementation: RGBA8 render surfaces, integer edge-function
coverage and top-left fill, per-vertex color and depth interpolation, strict
less-than depth, nearest RGBA8 texture sampling/modulation, and straight-alpha
source-over blending. Coordinates, dimensions and allocations are bounded;
unsupported geometry fails before modification. The core has no I/O, network,
unsafe blocks or external command interpreter. The smoke binary writes only a
new, explicit file (0600 on Unix). It refuses to overwrite existing files.

```sh
cargo test --offline --locked --manifest-path render-rust/Cargo.toml
cargo run --offline --locked --release --manifest-path render-rust/Cargo.toml \
  --bin keryx-raster-smoke -- --output /tmp/keryx-example.rgba
```

The release smoke draws a 64×48 RGBA fixture, with a distinct one-vertex color
holdout. The hosted test independently computes its expected pixels in Python
and compares every byte; fixture success is not EGL, a KVM or guest test.

Still absent: real EGL display/config/context transport, GLES shader and
state-machine compatibility, clipping/perspective, Android compositor and
presentation integration, and actual Android Home/input/APK/MCP evidence.
The already verified native VirtIO GPU 2D scanout is separate. Do not advertise
a stock GLES or 3D capset before real semantics are implemented.

The `session` API manages bounded offscreen contexts, surfaces, binding,
resource lifetime and exact rectangular readback; the smoke renders through
that API. The separate `wire` module parses a deliberately small subset of
publicly documented early RenderControl requests in fragmented streams.
It is passive: no graphics request is executed by that parser and it returns
no guest replies. No pipe, EGL capabilities, GLES or Android rendering is
claimed. It is not installed in the VM by default.

## Internal process round trip

`keryx-render-session` is a local binary stdin/stdout test endpoint for the
actual Rust Device. It exposes no files, network socket, shell or guest
transport. The fixed frame is `KRS1`, opcode, status, and two-byte
little-endian payload length. Requests use status zero; replies use
0 (success), 1 (invalid operation), or 2 (unknown opcode). Framing failures
close the stream. The request is limited to 64 bytes, the process to 128
operations, each surface to 512×512 and each read to 16,383 RGBA8 pixels.

| Op | Request (little-endian) | Success response |
|---|---|---|
| 1 | width, height (u16 each) | surface ID (u32) |
| 2 | empty | context ID (u32) |
| 3 | context ID, surface ID (u32 each) | empty |
| 4 | RGBA8, depth (u16) | empty |
| 5 | three vertices, each x/y (i16), depth (u16), RGBA8 | covered, written (u32 each) |
| 6 | x, y, width, height (u16 each) | packed row-major RGBA8 |
| 7, 8 | context ID or surface ID (u32), respectively | empty |

This protocol intentionally is **not** the stock Android EGL/GLES protocol.
It exercises a bounded real renderer component before guest integration.
