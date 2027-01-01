use std::time::{Duration, Instant};

use windows::core::{w, Error, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::game::{Game, Input, HEIGHT, WIDTH};
use ikemen_input::PadState;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, w, l)
}

pub fn run(mut game: Game) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("ikemen_rs");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 960,
            bottom: 720,
        };
        AdjustWindowRect(&mut r, style, false)?;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Ikemen GO - Rust"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            instance,
            None,
        )?;

        // The back buffer has the game resolution; DXGI stretches it to the window.
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: WIDTH,
                Height: HEIGHT,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            OutputWindow: hwnd,
            Windowed: TRUE,
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            Flags: 0,
        };
        let (mut swap, mut device, mut context) = (None, None, None);
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&desc),
            Some(&mut swap),
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let swap: IDXGISwapChain = swap.ok_or_else(|| Error::from(E_FAIL))?;
        let context: ID3D11DeviceContext = context.ok_or_else(|| Error::from(E_FAIL))?;

        let step = Duration::from_nanos(1_000_000_000 / 60);
        let mut next = Instant::now();
        let mut msg = MSG::default();
        let mut reset_was_down = false;
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            // Fixed 60 Hz simulation, whatever the monitor refresh rate.
            let now = Instant::now();
            if now < next {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            next = (next + step).max(now.checked_sub(step * 4).unwrap_or(now));

            let focused = GetForegroundWindow() == hwnd;
            let down = |k: VIRTUAL_KEY| focused && GetAsyncKeyState(i32::from(k.0)) < 0;
            if down(VK_ESCAPE) {
                return Ok(());
            }
            // Defaults mirror src/resources/defaultConfig.ini [Keys_P1]/[Keys_P2].
            // P1: arrows + Z/X/C/A/S/D; P2: I/J/K/L + F/G/H/R/T/Y.
            let p1 = PadState {
                up: down(VK_UP),
                down: down(VK_DOWN),
                left: down(VK_LEFT),
                right: down(VK_RIGHT),
                a: down(VK_Z),
                b: down(VK_X),
                c: down(VK_C),
                x: down(VK_A),
                y: down(VK_S),
                z: down(VK_D),
                start: down(VK_RETURN),
                d: down(VK_Q),
                w: down(VK_W),
                ..PadState::default()
            };
            let p2 = PadState {
                up: down(VK_I),
                down: down(VK_K),
                left: down(VK_J),
                right: down(VK_L),
                a: down(VK_F),
                b: down(VK_G),
                c: down(VK_H),
                x: down(VK_R),
                y: down(VK_T),
                z: down(VK_Y),
                start: down(VK_RSHIFT),
                d: down(VIRTUAL_KEY(0xDB)),
                w: down(VIRTUAL_KEY(0xDD)),
                ..PadState::default()
            };
            let reset_down = down(VK_F1);
            let input = Input {
                players: [p1, p2],
                reset: reset_down && !reset_was_down,
            };
            reset_was_down = reset_down;
            if let Err(e) = game.tick(input) {
                eprintln!("{e}");
                return Err(Error::from(E_FAIL));
            }
            game.draw();
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            context.UpdateSubresource(
                &back,
                0,
                None,
                game.canvas.rgba.as_ptr().cast(),
                WIDTH * 4,
                0,
            );
            swap.Present(0, DXGI_PRESENT(0)).ok()?;
        }
    }
}
