# Vendored code

`gpui_renderer_d3d11` 0.3.0, Apache-2.0 (its licence file is kept beside it).

Two changes. First, in `src/directx_devices.rs`: with the environment variable
`CONN_DRAW_SOFTWARE` set, it draws with Windows' software renderer (WARP).

Second, in `build.rs` and `src/directx_renderer.rs`: a release build made on a
computer without `fxc.exe` (Linux), or with `GPUI_RUNTIME_SHADERS=1`, compiles
the same shaders with `D3DCompile` when Conn starts.
