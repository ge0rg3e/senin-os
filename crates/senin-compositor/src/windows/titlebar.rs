//! Server-side decorations only. Client-side headers and popups are never overpainted.
use super::{Corners, Point, Rectangle, Scene, Shell, Window, FRAME, TITLE_HEIGHT};
use crate::render::{Image, Surface};
use senin_display::{Setting, WindowAction};
use senin_ui::{Area, Canvas, Fonts, Pixmap, WindowControls, WINDOW_GUTTER};
use std::sync::LazyLock;

static FONTS: LazyLock<Option<Fonts>> = LazyLock::new(|| Fonts::load().ok());

pub(super) fn button(bounds: Rectangle, point: Point) -> Option<WindowAction> {
    let local = point - bounds.loc;
    if !(0..TITLE_HEIGHT).contains(&local.y) || !bounds.contains(point) {
        return None;
    }
    WindowControls::button_at(
        (bounds.size.w - FRAME * 2) as f32,
        (local.x - FRAME) as f32,
        false,
    )
}

// Sample the toolbar, avoiding the outermost row, icons and colorful media.
// Requiring agreement keeps scrolling documents from tinting the title strip.
fn toolbar(surface: &Surface) -> Option<u32> {
    let (w, h) = (surface.size.w as usize, surface.size.h as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let y = h / 80;
    let sample = |x: usize| {
        let color = *surface.pixels.get(y * w + x)?;
        if surface.premultiplied && color >> 24 < 250 {
            return None;
        }
        Some(color & 0xffffff)
    };
    let mid = sample(w / 2)?;
    let left = sample(w / 4)?;
    let right = sample(3 * w / 4)?;
    let [_, r, g, b] = mid.to_be_bytes();
    if r.max(g).max(b) - r.min(g).min(b) > 48 {
        return None;
    }
    let close = |other: u32| {
        mid.to_be_bytes()
            .into_iter()
            .zip(other.to_be_bytes())
            .all(|(a, b)| a.abs_diff(b) <= 12)
    };
    (close(left) || close(right)).then_some(mid)
}

#[derive(PartialEq)]
struct Style {
    width: i32,
    active: bool,
    hover: Option<WindowAction>,
    background: Option<u32>,
    text_size: u8,
}

pub(super) struct Header {
    style: Style,
    title: String,
    icon: Option<Vec<u8>>,
    image: Image,
}

impl Style {
    fn paint(&self, title: &str, icon: Option<&[u8]>) -> Option<Image> {
        let height = TITLE_HEIGHT - FRAME;
        let size = (self.width as u32, height as u32);
        let icon = icon.and_then(crate::shell::tile_pixmap);
        let mut data = Vec::new();
        // DMA-BUF content stays on the GPU. Cache both foreground variants
        // in one texture so the shader can choose contrast without readback.
        let variants = if self.background.is_some() { 1 } else { 2 };
        for variant in 0..variants {
            let mut canvas = Canvas::new(Pixmap::new(size.0, size.1)?, 1., FONTS.as_ref()?);
            canvas.set_text_size(self.text_size);
            let area = Area::new(0., 0., self.width as f32, height as f32);
            let light = if let Some(bg) = self.background {
                canvas.fill(area, 0., bg);
                let [_, r, g, b] = bg.to_be_bytes().map(u32::from);
                3 * r + 6 * g + b >= 1400
            } else {
                variant == 1
            };
            let mut x = 14.;
            if let Some(icon) = &icon {
                if area.w > WINDOW_GUTTER + 72. {
                    canvas.photo(Area::new(12., 10., 22., 22.), icon);
                    x = 44.;
                }
            }
            let ink = match (light, self.active) {
                (true, true) => 0x232326,
                (true, false) => 0x50515a,
                (false, true) => senin_ui::TEXT,
                (false, false) => senin_ui::MUTED,
            };
            canvas.text(
                Area::new(x, 0., area.w - WINDOW_GUTTER - x - 8., area.h),
                title,
                13.,
                ink,
                true,
                false,
            );
            WindowControls::for_frame(self.active, self.hover, None)
                .paint_controls(&mut canvas.pixels, light);
            data.extend(canvas.pixels.take());
        }
        for pixel in data.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(Image::new((self.width, height * variants).into(), data))
    }
}

impl Window {
    pub(super) fn draw_header(
        &self,
        canvas: &mut impl Scene,
        shell: Option<&Shell>,
        active: bool,
        pointer: Point,
        bounds: Rectangle,
        corners: Corners,
    ) {
        let Some(surface) = self.peer.frame.as_ref() else {
            return;
        };
        let width = bounds.size.w - FRAME * 2;
        if width <= 0 || bounds.size.h <= TITLE_HEIGHT {
            return;
        }
        let settings = shell.map(Shell::settings);
        let light = settings.is_some_and(|s| s.get(Setting::LightTheme) != 0);
        let fallback = if light { 0xf6f6f7 } else { senin_ui::BG };
        let background = (!surface.pixels.is_empty()).then(|| toolbar(surface).unwrap_or(fallback));
        let style = Style {
            width,
            active,
            background,
            hover: button(bounds, pointer),
            text_size: settings.map_or(0, |s| s.get(Setting::LargeText)),
        };
        let icon = shell.and_then(|s| s.frame_icon(self.id));
        let mut cache = self.header.borrow_mut();
        if !cache.as_ref().is_some_and(|h| {
            h.style == style && h.title == self.peer.title && h.icon.as_deref() == icon
        }) {
            let Some(image) = style.paint(&self.peer.title, icon) else {
                return;
            };
            *cache = Some(Header {
                style,
                title: self.peer.title.clone(),
                icon: icon.map(<[u8]>::to_vec),
                image,
            });
        }
        let header = cache.as_ref().unwrap();
        let outline = if active { 0x404143 } else { 0x3c3d3f };
        canvas.rounded(bounds, corners, |c| c.fill(bounds, outline));
        let bar = Rectangle::new(
            bounds.loc + (FRAME, FRAME).into(),
            (width, TITLE_HEIGHT - FRAME).into(),
        );
        let top = Corners {
            top: corners.inner().top,
            bottom: [0; 2],
        };
        canvas.rounded(bar, top, |c| {
            c.titlebar(bar, &header.image, surface, fallback)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_consistent_opaque_neutral_toolbars_tint_the_header() {
        let mut frame = Surface {
            size: (8, 1).into(),
            pixels: vec![0x1f2025; 8],
            ..Default::default()
        };
        assert_eq!(toolbar(&frame), Some(0x1f2025));
        frame.pixels[2] = 0xffc510;
        assert_eq!(toolbar(&frame), Some(0x1f2025));
        frame.pixels[6] = 0xf0f0f0;
        assert_eq!(toolbar(&frame), None);
        frame.pixels.fill(0x0270ff);
        assert_eq!(toolbar(&frame), None);
        frame.pixels.fill(0xfafafa);
        assert_eq!(toolbar(&frame), Some(0xfafafa));
        frame.premultiplied = true;
        assert_eq!(toolbar(&frame), None);
    }
}
