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
