use std::fs;
use std::path::Path;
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

#[derive(Clone, Copy)]
struct KeyBindings {
    up: Option<VIRTUAL_KEY>,
    down: Option<VIRTUAL_KEY>,
    left: Option<VIRTUAL_KEY>,
    right: Option<VIRTUAL_KEY>,
    a: Option<VIRTUAL_KEY>,
    b: Option<VIRTUAL_KEY>,
    c: Option<VIRTUAL_KEY>,
    x: Option<VIRTUAL_KEY>,
    y: Option<VIRTUAL_KEY>,
    z: Option<VIRTUAL_KEY>,
    start: Option<VIRTUAL_KEY>,
    d: Option<VIRTUAL_KEY>,
    w: Option<VIRTUAL_KEY>,
    m: Option<VIRTUAL_KEY>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            up: Some(VK_UP),
            down: Some(VK_DOWN),
            left: Some(VK_LEFT),
            right: Some(VK_RIGHT),
            a: Some(VK_Z),
            b: Some(VK_X),
            c: Some(VK_C),
            x: Some(VK_A),
            y: Some(VK_S),
            z: Some(VK_D),
            start: Some(VK_RETURN),
            d: Some(VK_Q),
            w: Some(VK_W),
            m: None,
        }
    }
}

fn key_from_name(name: &str) -> Option<VIRTUAL_KEY> {
    let name = name.trim().to_ascii_uppercase();
    match name.as_str() {
        "NOT USED" | "NONE" | "" => None,
        "UP" => Some(VK_UP),
        "DOWN" => Some(VK_DOWN),
        "LEFT" => Some(VK_LEFT),
        "RIGHT" => Some(VK_RIGHT),
        "RETURN" | "ENTER" => Some(VK_RETURN),
        "RSHIFT" => Some(VK_RSHIFT),
        "LSHIFT" => Some(VK_LSHIFT),
        "LBRACKET" => Some(VIRTUAL_KEY(0xDB)),
        "RBRACKET" => Some(VIRTUAL_KEY(0xDD)),
        "SPACE" => Some(VK_SPACE),
        "TAB" => Some(VK_TAB),
        "ESCAPE" => Some(VK_ESCAPE),
        "BACKSPACE" => Some(VK_BACK),
        _ if name.len() == 1 => name
            .as_bytes()
            .first()
            .copied()
            .map(|value| VIRTUAL_KEY(value as u16)),
        _ if name.starts_with('F') => name[1..]
            .parse::<u16>()
            .ok()
            .filter(|number| (1..=12).contains(number))
            .map(|number| VIRTUAL_KEY(0x70 + number - 1)),
        _ => None,
    }
}

fn set_binding(bindings: &mut KeyBindings, key: &str, value: &str) {
    let code = key_from_name(value);
    match key.trim().to_ascii_lowercase().as_str() {
        "up" => bindings.up = code,
        "down" => bindings.down = code,
        "left" => bindings.left = code,
        "right" => bindings.right = code,
        "a" => bindings.a = code,
        "b" => bindings.b = code,
        "c" => bindings.c = code,
        "x" => bindings.x = code,
        "y" => bindings.y = code,
        "z" => bindings.z = code,
        "start" => bindings.start = code,
        "d" => bindings.d = code,
        "w" => bindings.w = code,
        "menu" => bindings.m = code,
        _ => {}
    }
}

fn apply_key_config(text: &str, bindings: &mut [KeyBindings; 2]) {
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let index = match section.as_str() {
            "keys_p1" => 0,
            "keys_p2" => 1,
            _ => continue,
        };
        if let Some((key, value)) = line.split_once('=') {
            set_binding(&mut bindings[index], key, value);
        }
    }
}

fn load_key_bindings() -> [KeyBindings; 2] {
    let mut bindings = [
        KeyBindings::default(),
        KeyBindings {
            up: Some(VK_I),
            down: Some(VK_K),
            left: Some(VK_J),
            right: Some(VK_L),
            a: Some(VK_F),
            b: Some(VK_G),
            c: Some(VK_H),
            x: Some(VK_R),
            y: Some(VK_T),
            z: Some(VK_Y),
            start: Some(VK_RSHIFT),
            d: Some(VIRTUAL_KEY(0xDB)),
            w: Some(VIRTUAL_KEY(0xDD)),
            m: None,
        },
    ];
    for path in [
        Path::new("src/resources/defaultConfig.ini"),
        Path::new("save/config.ini"),
    ] {
        if let Ok(text) = fs::read_to_string(path) {
            apply_key_config(&text, &mut bindings);
        }
    }
    bindings
}

#[cfg(test)]
mod key_config_tests {
    use super::*;

    #[test]
    fn applies_user_keyboard_bindings_and_not_used_keys() {
        let mut bindings = [KeyBindings::default(), KeyBindings::default()];
        apply_key_config(
            "[Keys_P1]\\nup = i\\na = k\\nb = Not used\\n[Keys_P2]\\nleft = LBRACKET\\nstart = RSHIFT\\n",
            &mut bindings,
        );
        assert_eq!(bindings[0].up.unwrap().0, VK_I.0);
        assert_eq!(bindings[0].a.unwrap().0, VK_K.0);
        assert!(bindings[0].b.is_none());
        assert_eq!(bindings[1].left.unwrap().0, 0xDB);
        assert_eq!(bindings[1].start.unwrap().0, VK_RSHIFT.0);
    }
}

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
        let bindings = load_key_bindings();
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
            let down = |key: Option<VIRTUAL_KEY>| {
                focused && key.is_some_and(|key| GetAsyncKeyState(i32::from(key.0)) < 0)
            };
            if down(Some(VK_ESCAPE)) {
                return Ok(());
            }
            let p1 = PadState {
                up: down(bindings[0].up),
                down: down(bindings[0].down),
                left: down(bindings[0].left),
                right: down(bindings[0].right),
                a: down(bindings[0].a),
                b: down(bindings[0].b),
                c: down(bindings[0].c),
                x: down(bindings[0].x),
                y: down(bindings[0].y),
                z: down(bindings[0].z),
                start: down(bindings[0].start),
                d: down(bindings[0].d),
                w: down(bindings[0].w),
                m: down(bindings[0].m),
                ..PadState::default()
            };
            let p2 = PadState {
                up: down(bindings[1].up),
                down: down(bindings[1].down),
                left: down(bindings[1].left),
                right: down(bindings[1].right),
                a: down(bindings[1].a),
                b: down(bindings[1].b),
                c: down(bindings[1].c),
                x: down(bindings[1].x),
                y: down(bindings[1].y),
                z: down(bindings[1].z),
                start: down(bindings[1].start),
                d: down(bindings[1].d),
                w: down(bindings[1].w),
                m: down(bindings[1].m),
                ..PadState::default()
            };
            let reset_down = down(Some(VK_F1));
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
