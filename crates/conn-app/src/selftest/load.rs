//! The loads the self test starts: copies of Conn that keep the processor, the
//! memory or the graphics card busy, and say how fast they go.
//!
//! The graphics part began as the one in the proof test.

use std::hint::black_box;
use std::io::{self, BufRead, Write};
use std::thread;
use std::time::{Duration, Instant};

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter,
    D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, KMTQAITYPE_WDDM_2_7_CAPS,
};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, TRUE, WPARAM};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11_VIEWPORT, D3D11CreateDevice,
    D3D11CreateDeviceAndSwapChain, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGISwapChain,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, TranslateMessage, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{Interface, PCSTR, s, w};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
/// Microsoft's software adapter. Its frame rates say nothing about a GPU.
const MICROSOFT: u32 = 0x1414;

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: passes the message on unchanged.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// A window for one load. It stays on top so nothing covers it, and never takes
/// the keyboard from another window.
fn window(x: i32) -> windows::core::Result<HWND> {
    // SAFETY: the class and strings are constants and the procedure above has
    // the required signature.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: w!("conn-load"),
            ..Default::default()
        };
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("conn-load"),
            w!("Conn self test (GPU load)"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            x,
            40,
            330,
            220,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

/// The graphics card with the most memory of its own, or with `software`,
/// Microsoft's software adapter.
fn best_adapter(software: bool) -> windows::core::Result<Option<(IDXGIAdapter1, String)>> {
    // SAFETY: plain factory and enumeration calls with checked results.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut best: Option<(usize, IDXGIAdapter1, String)> = None;
        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let info = adapter.GetDesc1()?;
            if (info.VendorId == MICROSOFT) != software {
                continue;
            }
            let end = info.Description.iter().position(|&c| c == 0);
            let name = String::from_utf16_lossy(&info.Description[..end.unwrap_or(128)]);
            if best
                .as_ref()
                .is_none_or(|b| info.DedicatedVideoMemory > b.0)
            {
                best = Some((info.DedicatedVideoMemory, adapter, name));
            }
        }
        Ok(best.map(|(_, adapter, name)| (adapter, name)))
    }
}

struct Renderer {
    window: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    target: ID3D11RenderTargetView,
}

impl Renderer {
    fn new(adapter: &IDXGIAdapter1, x: i32) -> windows::core::Result<Self> {
        let window = window(x)?;
        let mut desc = DXGI_SWAP_CHAIN_DESC {
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            OutputWindow: window,
            Windowed: TRUE,
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            ..Default::default()
        };
        desc.BufferDesc.Width = WIDTH;
        desc.BufferDesc.Height = HEIGHT;
        desc.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        let mut swap_chain = None;
        let mut device = None;
        let mut context = None;
        // SAFETY: every output is a valid option and `desc` is complete.
        unsafe {
            D3D11CreateDeviceAndSwapChain(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut swap_chain),
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let missing = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        let swap_chain: IDXGISwapChain = swap_chain.ok_or_else(missing)?;
        let device: ID3D11Device = device.ok_or_else(missing)?;
        let context = context.ok_or_else(missing)?;
        let mut target = None;
        // SAFETY: buffer 0 of a fresh swap chain is a 2D texture.
        unsafe {
            let buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
            device.CreateRenderTargetView(&buffer, None, Some(&mut target))?;
        }
        Ok(Self {
            window,
            device,
            context,
            swap_chain,
            target: target.ok_or_else(missing)?,
        })
    }

    /// Set how much work one pixel costs.
    fn load(&self, steps: u32) -> windows::core::Result<()> {
        let source = format!(
            "float4 vs(uint i : SV_VertexID) : SV_Position {{\n\
               return float4(float2((i << 1) & 2, i & 2) * float2(2, -2) + float2(-1, 1), 0, 1);\n\
             }}\n\
             float4 ps(float4 p : SV_Position) : SV_Target {{\n\
               float4 a = p.xyxy * 0.0001, b = a + 0.25, c = a + 0.5, d = a + 0.75;\n\
               [loop] for (int i = 0; i < {steps}; i++) {{\n\
                 a = a * a * 0.4999 + 0.3; b = b * b * 0.4999 + 0.3;\n\
                 c = c * c * 0.4999 + 0.3; d = d * d * 0.4999 + 0.3;\n\
               }}\n\
               return float4(frac(dot(a + b + c + d, 0.25)), 0, 0, 1);\n\
             }}\n"
        );
        let vertex = compile(&source, s!("vs"), s!("vs_5_0"))?;
        let pixel = compile(&source, s!("ps"), s!("ps_5_0"))?;
        let mut vs: Option<ID3D11VertexShader> = None;
        let mut ps: Option<ID3D11PixelShader> = None;
        // SAFETY: the blobs hold compiled shaders of the matching kind.
        unsafe {
            self.device
                .CreateVertexShader(bytes(&vertex), None, Some(&mut vs))?;
            self.device
                .CreatePixelShader(bytes(&pixel), None, Some(&mut ps))?;
            self.context.VSSetShader(vs.as_ref(), None);
            self.context.PSSetShader(ps.as_ref(), None);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: WIDTH as f32,
                Height: HEIGHT as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
        }
        Ok(())
    }

    /// Draw as fast as allowed and return frames per second.
    fn run(&self, time: Duration) -> windows::core::Result<f64> {
        let start = Instant::now();
        let mut frames = 0u32;
        while start.elapsed() < time {
            let mut message = MSG::default();
            // SAFETY: the window belongs to this thread.
            unsafe {
                while PeekMessageW(&mut message, Some(self.window), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                self.context
                    .OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
                self.context.Draw(3, 0);
                self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
            }
            frames += 1;
        }
        Ok(f64::from(frames) / start.elapsed().as_secs_f64())
    }
}

fn compile(source: &str, entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code = None;
    // SAFETY: `source` is valid for its length and the names are constants.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            None,
        )?;
    }
    code.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns this many bytes for as long as it lives.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

/// The card Windows gives a program that does not ask for one. Which card
/// that is follows the user's choice for this program file.
fn default_card() -> windows::core::Result<String> {
    let mut device = None;
    // SAFETY: the output is a valid option.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let missing = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
    let device: ID3D11Device = device.ok_or_else(missing)?;
    let device: IDXGIDevice = device.cast()?;
    // SAFETY: plain calls on a live device.
    let info = unsafe { device.GetAdapter()?.GetDesc()? };
    let end = info.Description.iter().position(|&c| c == 0);
    Ok(String::from_utf16_lossy(
        &info.Description[..end.unwrap_or(128)],
    ))
}

/// Whether Windows lets the card schedule its own work, which changes what
/// GPU priority can do.
fn scheduling(adapter: &IDXGIAdapter1) -> String {
    // SAFETY: plain query calls with valid structs; the adapter is closed again.
    let bits = unsafe {
        let Ok(info) = adapter.GetDesc1() else {
            return String::new();
        };
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: info.AdapterLuid,
            hAdapter: 0,
        };
        if D3DKMTOpenAdapterFromLuid(&mut open).is_err() {
            return String::new();
        }
        let mut caps = 0u32;
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_WDDM_2_7_CAPS,
            pPrivateDriverData: std::ptr::from_mut(&mut caps).cast(),
            PrivateDriverDataSize: 4,
        };
        let status = D3DKMTQueryAdapterInfo(&mut query);
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        });
        if status.is_err() {
            return String::new();
        }
        caps
    };
    // Bit 0: the card supports it. Bit 1: it is on.
    let state = match (bits & 1 != 0, bits & 2 != 0) {
        (_, true) => "on",
        (true, false) => "off, the card supports it",
        (false, false) => "not supported",
    };
    format!(" (hardware GPU scheduling: {state})")
}

/// Answers `ready <card>`, then takes `load <steps>` and `go <seconds>`.
fn graphics(x: i32, software: bool) -> io::Result<()> {
    let mut out = io::stdout();
    let failed = |e: windows::core::Error| io::Error::other(e.message());
    let Some((adapter, name)) = best_adapter(software).map_err(failed)? else {
        writeln!(out, "none")?;
        return Ok(());
    };
    let renderer = Renderer::new(&adapter, x).map_err(failed)?;
    writeln!(out, "ready {name}")?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        let (command, value) = line.split_once(' ').unwrap_or((&line, ""));
        let value: u32 = value.parse().unwrap_or(0);
        match command {
            "load" => {
                // The upper bound keeps one frame far below the driver's two
                // second reset.
                renderer.load(value.clamp(1, 20_000)).map_err(failed)?;
                writeln!(out, "ok")?;
            }
            "go" => {
                let time = Duration::from_secs(u64::from(value.min(30)));
                let fps = renderer.run(time).map_err(failed)?;
                writeln!(out, "fps {fps}")?;
            }
            _ => break,
        }
    }
    Ok(())
}

/// Use all the processor that is allowed, until the test lets go.
fn processor(threads: usize) -> io::Result<()> {
    for _ in 0..threads {
        thread::spawn(|| {
            let end = Instant::now() + LONGEST;
            let mut x = 0u64;
            while Instant::now() < end {
                for i in 0..10_000u64 {
                    x = black_box(x.wrapping_mul(31).wrapping_add(i));
                }
            }
        });
    }
    writeln!(io::stdout(), "ready")?;
    // Ends when the test closes the pipe, or dies.
    for line in io::stdin().lock().lines() {
        line?;
    }
    Ok(())
}

fn filled(megabytes: usize) -> Option<Vec<u8>> {
    let bytes = megabytes * 1024 * 1024;
    let mut block = Vec::new();
    block.try_reserve_exact(bytes).ok()?;
    block.resize(bytes, 1u8);
    Some(block)
}

/// Hold this much memory and keep reading it. `more <MB>` asks for extra and
/// gives it straight back, answering whether Windows allowed it.
fn memory(megabytes: usize) -> io::Result<()> {
    let mut out = io::stdout();
    let Some(mut block) = filled(megabytes) else {
        writeln!(out, "none")?;
        return Ok(());
    };
    writeln!(out, "ready")?;
    let (send, lines) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let end = Instant::now() + LONGEST;
    while Instant::now() < end {
        for byte in block.iter_mut().step_by(4096) {
            *byte = byte.wrapping_add(1);
        }
        match lines.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                let extra = line
                    .strip_prefix("more ")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let answer = if filled(extra).is_some() {
                    "ok"
                } else {
                    "fail"
                };
                writeln!(out, "{answer}")?;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

/// No load outlives this, even if the test is killed oddly.
const LONGEST: Duration = Duration::from_secs(600);

/// `conn --load <kind> ...`
pub fn run(args: &[String]) -> io::Result<()> {
    let number = |at: usize| args.get(at).and_then(|v| v.parse().ok()).unwrap_or(0);
    match args.first().map(String::as_str) {
        Some("gpu") => graphics(number(1) as i32, args.iter().any(|a| a == "software")),
        Some("cpu") => processor(number(1).clamp(1, 256)),
        Some("memory") => memory(number(1).min(2048)),
        Some("card") => {
            let name = default_card().unwrap_or_else(|_| "none".to_owned());
            let extra = Some(())
                .filter(|()| args.get(1).is_some_and(|a| a == "hags"))
                .and_then(|()| best_adapter(false).ok())
                .flatten()
                .map(|(adapter, _)| scheduling(&adapter))
                .unwrap_or_default();
            writeln!(io::stdout(), "ready {name}{extra}")
        }
        _ => Ok(()),
    }
}
