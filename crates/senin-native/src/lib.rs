//! Stable C ABI for applications adapted to render directly through Senin.
use senin_display::{Configure, Event, Region, WindowAction};
use std::{
    ffi::{c_char, c_int, CStr},
    io,
    os::unix::net::UnixStream,
    slice,
};

#[repr(C)]
pub struct SeninConfigure {
    pub serial: u32,
    pub width: u32,
    pub height: u32,
}
#[repr(C)]
pub struct SeninEvent {
    pub kind: u32,
    pub serial: u32,
    pub width: u32,
    pub height: u32,
    pub key: u32,
    pub modifiers: u32,
    pub text_len: u32,
    pub x: i32,
    pub y: i32,
    pub lines: i32,
    pub pressed: u8,
    pub focused: u8,
    pub text: [u8; 256],
}
pub struct SeninClient {
    stream: UnixStream,
    config: Configure,
}
const OK: c_int = 0;
const ERR_ARGUMENT: c_int = -1;
const ERR_IO: c_int = -2;
const ERR_PROTOCOL: c_int = -3;
const ERR_LIMIT: c_int = -4;

#[no_mangle]
pub extern "C" fn senin_native_abi_version() -> u32 {
    1
}

fn text(ptr: *const c_char) -> Result<&'static str, c_int> {
    if ptr.is_null() {
        return Err(ERR_ARGUMENT);
    }
    unsafe { CStr::from_ptr(ptr).to_str().map_err(|_| ERR_ARGUMENT) }
}
fn configure(out: &mut SeninConfigure, value: Configure) {
    out.serial = value.serial;
    out.width = value.width;
    out.height = value.height;
}
fn event(out: &mut SeninEvent, value: Event) -> Result<(), c_int> {
    *out = SeninEvent {
        kind: 0,
        serial: 0,
        width: 0,
        height: 0,
        key: 0,
        modifiers: 0,
        text_len: 0,
        x: 0,
        y: 0,
        lines: 0,
        pressed: 0,
        focused: 0,
        text: [0; 256],
    };
    match value {
        Event::Configure(c) => {
            out.kind = 1;
            out.serial = c.serial;
            out.width = c.width;
            out.height = c.height;
        }
        Event::Focus(v) => {
            out.kind = 2;
            out.focused = v as u8;
        }
        Event::Motion { x, y } => {
            out.kind = 3;
            out.x = x;
            out.y = y;
        }
        Event::Button { x, y, pressed } => {
            out.kind = 4;
            out.x = x;
            out.y = y;
            out.pressed = pressed as u8;
        }
        Event::Scroll { lines } => {
            out.kind = 5;
            out.lines = lines;
        }
        Event::Key { key, modifiers } => {
            out.kind = 6;
            out.key = match key {
                senin_display::Key::Text(c) => c as u32,
                senin_display::Key::Named(k) => 0x110000 + k as u32,
            };
            out.modifiers = u32::from(modifiers.shift)
                | u32::from(modifiers.ctrl) << 1
                | u32::from(modifiers.alt) << 2
                | u32::from(modifiers.logo) << 3;
        }
        Event::Close => out.kind = 7,
        Event::ContextMenu { x, y } => {
            out.kind = 8;
            out.x = x;
            out.y = y;
        }
        Event::MiddleClick { x, y } => {
            out.kind = 9;
            out.x = x;
            out.y = y;
        }
        Event::ClipboardText(value) => {
            let bytes = value.as_bytes();
            if bytes.len() > 255 {
                return Err(ERR_LIMIT);
            }
            out.kind = 10;
            out.text[..bytes.len()].copy_from_slice(bytes);
            out.text_len = bytes.len() as u32;
        }
        Event::Settings(_) | Event::FileDrop { .. } => return Err(ERR_PROTOCOL),
    }
    Ok(())
}

#[no_mangle]
pub unsafe extern "C" fn senin_client_connect(
    path: *const c_char,
    title: *const c_char,
    decorated: u8,
    out: *mut *mut SeninClient,
    config: *mut SeninConfigure,
) -> c_int {
    if out.is_null() || config.is_null() {
        return ERR_ARGUMENT;
    }
    let path = match text(path) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let title = match text(title) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let mut stream = match UnixStream::connect(path) {
        Ok(v) => v,
        Err(_) => return ERR_IO,
    };
    let result = if decorated != 0 {
        senin_display::hello_with_regions(&mut stream)
    } else {
        senin_display::hello(&mut stream)
    };
    if result
        .and_then(|_| senin_display::title(&mut stream, title))
        .is_err()
    {
        return ERR_IO;
    }
    let value = match Event::read_from(&mut stream) {
        Ok(Event::Configure(v)) => v,
        Ok(_) => return ERR_PROTOCOL,
        Err(_) => return ERR_IO,
    };
    configure(&mut *config, value);
    *out = Box::into_raw(Box::new(SeninClient {
        stream,
        config: value,
    }));
    OK
}
#[no_mangle]
pub unsafe extern "C" fn senin_client_wait_event(
    client: *mut SeninClient,
    out: *mut SeninEvent,
) -> c_int {
    if client.is_null() || out.is_null() {
        return ERR_ARGUMENT;
    }
    let value = match Event::read_from(&mut (*client).stream) {
        Ok(value) => value,
        Err(error) => {
            return if error.kind() == io::ErrorKind::UnexpectedEof {
                ERR_IO
            } else {
                ERR_PROTOCOL
            }
        }
    };
    if let Event::Configure(config) = value {
        (*client).config = config;
        (*out).kind = 1;
        (*out).serial = config.serial;
        (*out).width = config.width;
        (*out).height = config.height;
        return OK;
    }
    event(&mut *out, value).map_or_else(|error| error, |_| OK)
}
#[no_mangle]
pub unsafe extern "C" fn senin_client_present(
    client: *mut SeninClient,
    serial: u32,
    width: u32,
    height: u32,
    rgba: *const u8,
    len: u32,
) -> c_int {
    if client.is_null() || rgba.is_null() {
        return ERR_ARGUMENT;
    }
    let bytes = slice::from_raw_parts(rgba, len as usize);
    let c = Configure {
        serial,
        width,
        height,
    };
    senin_display::present(&mut (*client).stream, c, bytes).map_or(ERR_IO, |_| OK)
}
#[no_mangle]
pub unsafe extern "C" fn senin_client_present_region(
    client: *mut SeninClient,
    serial: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    rgba: *const u8,
    len: u32,
) -> c_int {
    if client.is_null()
        || rgba.is_null()
        || x > u16::MAX as u32
        || y > u16::MAX as u32
        || width > u16::MAX as u32
        || height > u16::MAX as u32
    {
        return ERR_ARGUMENT;
    }
    let bytes = slice::from_raw_parts(rgba, len as usize);
    let c = (*client).config;
    let r = Region {
        x: x as u16,
        y: y as u16,
        width: width as u16,
        height: height as u16,
    };
    senin_display::present_region(
        &mut (*client).stream,
        Configure {
            serial,
            width: c.width,
            height: c.height,
        },
        r,
        bytes,
    )
    .map_or(ERR_IO, |_| OK)
}
#[no_mangle]
pub unsafe extern "C" fn senin_client_window_action(client: *mut SeninClient, action: u8) -> c_int {
    if client.is_null() {
        return ERR_ARGUMENT;
    }
    let Some(action) = [
        WindowAction::Move,
        WindowAction::Minimize,
        WindowAction::Maximize,
        WindowAction::Close,
    ]
    .into_iter()
    .find(|v| *v as u8 == action) else {
        return ERR_ARGUMENT;
    };
    senin_display::window_action(&mut (*client).stream, action).map_or(ERR_IO, |_| OK)
}
#[no_mangle]
pub unsafe extern "C" fn senin_client_set_title(
    client: *mut SeninClient,
    title: *const c_char,
) -> c_int {
    if client.is_null() {
        return ERR_ARGUMENT;
    }
    let Ok(title) = text(title) else {
        return ERR_ARGUMENT;
    };
    senin_display::title(&mut (*client).stream, title).map_or(ERR_IO, |_| OK)
}
#[no_mangle]
pub unsafe extern "C" fn senin_client_disconnect(client: *mut SeninClient) {
    if !client.is_null() {
        drop(Box::from_raw(client));
    }
}
#[no_mangle]
pub extern "C" fn senin_error_string(error: c_int) -> *const c_char {
    static OK_TEXT: &[u8] = b"ok\0";
    static ARGUMENT_TEXT: &[u8] = b"invalid argument\0";
    static IO_TEXT: &[u8] = b"display I/O error\0";
    static PROTOCOL_TEXT: &[u8] = b"protocol error\0";
    static LIMIT_TEXT: &[u8] = b"value exceeds limit\0";
    static UNKNOWN_TEXT: &[u8] = b"unknown error\0";
    let value = match error {
        0 => OK_TEXT,
        -1 => ARGUMENT_TEXT,
        -2 => IO_TEXT,
        -3 => PROTOCOL_TEXT,
        -4 => LIMIT_TEXT,
        _ => UNKNOWN_TEXT,
    };
    value.as_ptr() as *const c_char
}
