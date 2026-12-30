# Vendored code

`gpui_renderer_d3d11` 0.3.0, Apache-2.0 (its licence file is kept beside it).

One change, in `src/directx_devices.rs`: with the environment variable
`CONN_DRAW_SOFTWARE` set, it draws with Windows' software renderer (WARP).
