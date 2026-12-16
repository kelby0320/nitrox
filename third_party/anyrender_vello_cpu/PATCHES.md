# anyrender_vello_cpu 0.20.0, vendored with our change

This directory is **anyrender_vello_cpu 0.20.0 as crates.io published it**, then each change below
as a commit of its own. Phase 9 Part D of Nitrox's plan says why it is vendored, and the decision
log's entries of 2026-12-16.

- **The published crate**: `anyrender_vello_cpu-0.20.0.crate`, 33,964 bytes, SHA-256
  `fd9b8ee302a2072fddb9c45ffc891e9acf1fae75dab4734c4a4b4f4cb4b6ff0f`, the value crates.io's API
  gives. Its `.cargo_vcs_info.json` names upstream's commit `87502ca2`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/anyrender_vello_cpu` shows each change.

| Change | The test |
|---|---|
| **`with_settings`, on `VelloCpuImageRenderer` and `VelloCpuScenePainter`**, in `src/image_renderer.rs` and `src/scene.rs`: a renderer whose render context takes `vello_cpu::RenderSettings`, its SIMD level among them, which `new` detects. A pattern tile's painter takes its parent's settings | `blitz-render` on the host: its page at `--simd sse4.2` and at `--simd avx2` hash apart, and alike with the settings ignored; `test-qemu` holds the guest's picture at AVX2 to the host's |
