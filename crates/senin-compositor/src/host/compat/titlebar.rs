//! Paint Senin headers only inside the window manager's reserved title strip.
//! Openbox retains the resize edges, dragging, menu and double-click actions.
use super::super::overlay::{subtract, xrect};
use super::{close, minimize, property, window_request, Atoms, Client, Error, XRect};
use super::{Task, TILE_SIZE};
use crate::{geometry::Rectangle, windows::window_regions};
use senin_display::WindowAction;
use senin_ui::{Area, Canvas, Fonts, Pixmap, WindowControls, WINDOW_GUTTER};
use x11rb::protocol::xproto::{ConfigureWindowAux, CreateGCAux, CreateWindowAux, WindowClass};
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        xproto::{AtomEnum, ClipOrdering, ConnectionExt as _, EventMask, Window},
        Event,
    },
    rust_connection::RustConnection,
};

const CONTROLS: u16 = WINDOW_GUTTER as u16;
static FONTS: std::sync::LazyLock<Option<Fonts>> = std::sync::LazyLock::new(|| Fonts::load().ok());

pub(super) struct Bar {
    id: Window,
    width: u16,
    height: u16,
    frame_height: u16,
    outline: Vec<XRect>,
    maximized: bool,
    depth: u8,
    background: u32,
    hover: Option<WindowAction>,
    pressed: Option<WindowAction>,
}

// Only adopt a consistent, dark toolbar color. Ignore borders, unpainted
// windows and colorful content so the native controls stay legible.
fn toolbar_color(row: &[u8]) -> Option<u32> {
    let pixel = |p: &[u8]| u32::from_ne_bytes(p.try_into().unwrap()) & 0xffffff;
    let mut pixels = row.chunks_exact(4).map(pixel);
    let color = pixels.next()?;
    let [_, r, g, b] = color.to_be_bytes();
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    ((10..=72).contains(&high) && high - low <= 24 && pixels.all(|p| p == color)).then_some(color)
}

fn title_height(extents: &[u32]) -> Option<u16> {
    match extents {
        [_, _, top @ 20..=80, _] => Some(*top as u16),
        _ => None,
    }
}

fn dimensions(
    c: &RustConnection,
    a: &Atoms,
    cl: &Client,
) -> Result<Option<(u16, u16, u16, u8)>, Error> {
    if cl.frame == cl.window
        || cl.fullscreen
        || cl.skip
        || std::env::var_os("SENIN_SAFE_MODE").is_some()
    {
        return Ok(None);
    }
    let Some(height) = title_height(&property(c, cl.window, a.extents, AtomEnum::CARDINAL)?) else {
        return Ok(None);
    };
    let kind = property(c, cl.window, a.kind, AtomEnum::ATOM)?;
    if kind.first().is_some_and(|kind| *kind != a.normal) {
        return Ok(None);
    }
    // Preserve the manager's button layout for restricted or fixed-size clients.
    let allowed = property(c, cl.window, a.allowed, AtomEnum::ATOM)?;
    if !a.buttons.iter().all(|atom| allowed.contains(atom)) || FONTS.is_none() {
        return Ok(None);
    }
    let frame = c.get_geometry(cl.frame)?.reply()?;
    if !matches!(frame.depth, 24 | 32) {
        return Ok(None);
    }
    Ok(
        (frame.width >= CONTROLS + 80 && frame.height > height).then_some((
            frame.width,
            height,
            frame.height,
            frame.depth,
        )),
    )
}

// An Openbox border is rectangular. Clipping it leaves gaps along the
// curves, so draw the difference of two concentric silhouettes instead.
fn outline(width: u16, height: u16, radius: i32) -> Vec<XRect> {
    let (w, h) = (i32::from(width), i32::from(height));
    let mut ring = window_regions(Rectangle::from_size((w, h).into()), radius);
    let inner = Rectangle::new((1, 1).into(), (w - 2, h - 2).into());
    for cut in window_regions(inner, radius - 1) {
        subtract(&mut ring, cut);
    }
    ring.into_iter().map(xrect).collect()
}

pub(super) fn sync(
    c: &RustConnection,
    a: &Atoms,
    cl: &mut Client,
    maximized: bool,
) -> Result<(), Error> {
    let Some((width, height, frame_height, depth)) = dimensions(c, a, cl)? else {
        if let Some(bar) = cl.bar.take() {
            c.destroy_window(bar.id)?;
        }
        return Ok(());
    };
    if cl.bar.is_none() {
        let id = c.generate_id()?;
        let events = EventMask::EXPOSURE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW
            | EventMask::ENTER_WINDOW;
        c.create_window(
            0,
            id,
            cl.frame,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .background_pixel(senin_ui::BAR)
                .override_redirect(1)
                .event_mask(events),
        )?
        .check()?;
        cl.bar = Some(Bar {
            id,
            depth,
            background: senin_ui::BAR,
            width: 0,
            height: 0,
            frame_height: 0,
            outline: Vec::new(),
            maximized,
            hover: None,
            pressed: None,
        });
    }
    let bar = cl.bar.as_mut().unwrap();
    if (bar.width, bar.height, bar.frame_height, bar.maximized)
        == (width, height, frame_height, maximized)
    {
        return Ok(());
    }
    bar.outline = if maximized {
        Vec::new()
    } else {
        outline(width, frame_height, super::frame_radius(height.into()))
    };
    // Only the header and the one-pixel ring are visible. The client
    // remains directly visible through the center, including during resize.
    let mut shape = bar.outline.clone();
    shape.push(XRect {
        x: 0,
        y: 0,
        width,
        height,
    });
    c.shape_rectangles(
        SO::SET,
        SK::BOUNDING,
        ClipOrdering::UNSORTED,
        bar.id,
        0,
        0,
        &shape,
    )?
    .check()?;
    c.configure_window(
        bar.id,
        &ConfigureWindowAux::new()
            .width(u32::from(width))
            .height(u32::from(frame_height)),
    )?;
    // Pass input outside the controls through to the existing title bar.
    c.shape_rectangles(
        SO::SET,
        SK::INPUT,
        ClipOrdering::UNSORTED,
        bar.id,
        0,
        0,
        &[XRect {
            x: (width - CONTROLS) as i16,
            y: if maximized { 0 } else { 2 },
            width: CONTROLS - if maximized { 0 } else { 2 },
            height: height - if maximized { 0 } else { 2 },
        }],
    )?
    .check()?;
    bar.width = width;
    bar.height = height;
    bar.frame_height = frame_height;
    bar.maximized = maximized;
    bar.hover = None;
    bar.pressed = None;
    c.map_window(bar.id)?;
    bar.match_toolbar(c, cl.window);
    bar.draw(c, &cl.task, false)
}

pub(super) fn redraw(c: &RustConnection, cl: &mut Client) -> Result<(), Error> {
    if let Some(bar) = &mut cl.bar {
        bar.match_toolbar(c, cl.window);
        bar.draw(c, &cl.task, false)?;
    }
    Ok(())
}

impl Bar {
    fn match_toolbar(&mut self, c: &RustConnection, window: Window) -> bool {
        // Read a short strip from the client itself, never the desktop.
        let x = (self.width / 2) as i16 - 16;
        let Ok(request) = c.get_image(super::ImageFormat::Z_PIXMAP, window, x, 3, 32, 1, u32::MAX)
        else {
            return false;
        };
        let Ok(image) = request.reply() else {
            return false;
        };
        if image.data.len() != 128 {
            return false;
        }
        let Some(color) = toolbar_color(&image.data) else {
            return false;
        };
        let changed = self.background != color;
        self.background = color;
        changed
    }

    fn hit(&self, x: i16, y: i16) -> Option<WindowAction> {
        if y < 0 || y as u16 >= self.height || (!self.maximized && y < 2) {
            return None;
        }
        WindowControls::button_at(self.width as f32, x as f32, false)
    }

    fn draw(&self, c: &RustConnection, task: &Task, buttons_only: bool) -> Result<(), Error> {
        // Pointer transitions need only the button strip, even on a 4K monitor.
        let w = if buttons_only { CONTROLS } else { self.width };
        let h = self.height;
        let pixels = Pixmap::new(w.into(), h.into()).ok_or("invalid title size")?;
        let mut canvas = Canvas::new(pixels, 1., FONTS.as_ref().ok_or("missing title font")?);
        let player = task
            .class
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case("spotify"));
        let bg = if player { 0 } else { self.background };
        let (width, height) = (w as f32, h as f32);
        canvas.fill(Area::new(0., 0., width, height), 0., bg);
        if !player && !buttons_only {
            let mut left = 14.;
            if let Some(icon) = &task.icon {
                let mut rgba = icon.to_vec();
                for pixel in rgba.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                let side = TILE_SIZE as u32;
                if let Some(icon) =
                    Pixmap::from_vec(rgba, tiny_skia::IntSize::from_wh(side, side).unwrap())
                {
                    // Downsample the premultiplied task icon to a compact app mark.
                    let scale = 20. / side as f32;
                    canvas.pixels.draw_pixmap(
                        0,
                        0,
                        icon.as_ref(),
                        &tiny_skia::PixmapPaint {
                            quality: tiny_skia::FilterQuality::Bilinear,
                            ..Default::default()
                        },
                        tiny_skia::Transform::from_scale(scale, scale)
                            .post_translate(14., (height / 2.).floor() - 10.),
                        None,
                    );
                    left = 44.;
                }
            }
            let ink = if task.active {
                senin_ui::TEXT
            } else {
                senin_ui::MUTED
            };
            canvas.text(
                Area::new(left, 0., width - WINDOW_GUTTER - left - 12., height),
                &task.title,
                13.,
                ink,
                true,
                false,
            );
        }
        WindowControls::paint_frame_buttons(
            &mut canvas.pixels.as_mut(),
            task.active,
            self.hover,
            self.pressed,
        );
        let mut image = crate::render::Canvas::new((i32::from(w), i32::from(h)).into());
        for (out, pixel) in image.pixels.iter_mut().zip(canvas.pixels.pixels()) {
            *out = u32::from_be_bytes([255, pixel.red(), pixel.green(), pixel.blue()]);
        }
        let gc = c.generate_id()?;
        let border = if task.active { 0xff404143 } else { 0xff3c3d3f };
        c.create_gc(gc, self.id, &CreateGCAux::new().foreground(border))?;
        let result = super::super::present::upload(
            c,
            gc,
            self.depth,
            self.id,
            &image,
            (i32::from(self.width - w), 0).into(),
        );
        if !self.outline.is_empty() {
            c.poly_fill_rectangle(self.id, gc, &self.outline)?;
        }
        c.free_gc(gc)?;
        c.flush()?;
        result
    }
}

pub(super) fn handle(
    c: &RustConnection,
    a: &Atoms,
    root: Window,
    clients: &mut [Client],
    event: &Event,
) -> Result<(), Error> {
    let (id, x, y) = match event {
        Event::Expose(e) if e.count == 0 => (e.window, 0, 0),
        Event::MotionNotify(e) => (e.event, e.event_x, e.event_y),
        Event::EnterNotify(e) => (e.event, e.event_x, e.event_y),
        Event::LeaveNotify(e) => (e.event, -1, -1),
        Event::ButtonPress(e) | Event::ButtonRelease(e) if e.detail == 1 => {
            (e.event, e.event_x, e.event_y)
        }
        _ => return Ok(()),
    };
    let Some(cl) = clients
        .iter_mut()
        .find(|cl| cl.bar.as_ref().is_some_and(|b| b.id == id))
    else {
        return Ok(());
    };
    let bar = cl.bar.as_mut().unwrap();
    if matches!(event, Event::Expose(_)) {
        return bar.draw(c, &cl.task, false);
    }
    // The first exposure can precede the client's first painted frame.
    let recolor = matches!(event, Event::EnterNotify(_)) && bar.match_toolbar(c, cl.window);
    let hit = bar.hit(x, y);
    let old = (bar.hover, bar.pressed);
    bar.hover = hit;
    let mut action = None;
    match event {
        Event::ButtonPress(_) => bar.pressed = hit,
        Event::ButtonRelease(_) if bar.pressed.take() == hit => action = hit,
        _ => {}
    }
    if recolor || old != (bar.hover, bar.pressed) {
        bar.draw(c, &cl.task, !recolor)?;
    }
    match action {
        Some(WindowAction::Close) => close(c, root, cl.window)?,
        Some(WindowAction::Maximize) => window_request(
            c,
            root,
            cl.window,
            b"_NET_WM_STATE",
            [2, a.max_h, a.max_v, 2, 0],
        )?,
        Some(WindowAction::Minimize) => {
            cl.capture_preview(c);
            minimize(c, root, cl.window)?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn outline_follows_all_four_curves() {
        let ring = outline(320, 180, 12);
        let contains = |x: i16, y: i16| {
            ring.iter().any(|r| {
                (r.x..r.x + r.width as i16).contains(&x)
                    && (r.y..r.y + r.height as i16).contains(&y)
            })
        };
        for y in 0..180 {
            let first = (0..160).find(|&x| contains(x, y)).unwrap();
            assert!(contains(319 - first, y));
            assert!(contains(first, 179 - y));
            if (12..168).contains(&y) {
                assert_eq!(first, 0);
                assert!(!contains(1, y));
            }
        }
        assert!(!contains(0, 0));
        assert!(contains(160, 0));
        assert!(!contains(160, 1));
    }

    #[test]
    fn only_adopt_uniform_dark_toolbars() {
        let row = |color: u32| color.to_ne_bytes().repeat(32);
        assert_eq!(toolbar_color(&row(0xff1d1f26)), Some(0x1d1f26));
        for color in [0, 0xffffff, 0x004020] {
            assert_eq!(toolbar_color(&row(color)), None);
        }
        let mut varied = row(0x202020);
        varied[4..8].copy_from_slice(&0x505050u32.to_ne_bytes());
        assert_eq!(toolbar_color(&varied), None);
    }

    #[test]
    fn only_cover_a_reserved_title_bar() {
        assert_eq!(title_height(&[1, 1, 38, 1]), Some(38));
        for extents in [&[][..], &[0, 0, 0, 0], &[1, 1, 1, 1], &[0, 0, u32::MAX, 0]] {
            assert_eq!(title_height(extents), None);
        }
    }
}
