//! Still-image coordinates are independent of the decoded preview and window size.
use senin_ui::Area;
use tiny_skia::{FilterQuality, Paint, Pattern, Pixmap, Rect, SpreadMode, Transform};

type Point = (f32, f32);

#[derive(Default)]
pub struct View {
    scale: Option<f32>,
    offset: Point,
    rotation: u8,
}

pub struct Geometry {
    pub scale: f32,
    pub bounds: Area,
    pan: Point,
}

pub fn center(area: Area) -> Point {
    (area.x + area.w * 0.5, area.y + area.h * 0.5)
}

impl View {
    fn dimensions(&self, (w, h): (u32, u32)) -> Point {
        if self.rotation % 2 == 1 {
            (h as f32, w as f32)
        } else {
            (w as f32, h as f32)
        }
    }

    pub fn geometry(&self, stage: Area, size: (u32, u32)) -> Geometry {
        let (w, h) = self.dimensions(size);
        let scale = self
            .scale
            .unwrap_or_else(|| (stage.w.max(1.) / w).min(stage.h.max(1.) / h).min(1.));
        let (w, h) = (w * scale, h * scale);
        let axis = |delta: f32, offset: f32| {
            let limit = (delta * 0.5).max(0.);
            offset.clamp(-limit, limit)
        };
        let pan = (
            axis(w - stage.w, self.offset.0),
            axis(h - stage.h, self.offset.1),
        );
        let (x, y) = center(stage);
        let bounds = Area::new(
            (x - w * 0.5 + pan.0).round(),
            (y - h * 0.5 + pan.1).round(),
            w,
            h,
        );
        Geometry { scale, bounds, pan }
    }

    pub fn fit(&mut self) {
        self.scale = None;
        self.offset = (0., 0.);
    }

    pub fn rotate(&mut self) {
        self.rotation = (self.rotation + 1) % 4;
        self.offset = (-self.offset.1, self.offset.0);
    }

    pub fn clamp(&mut self, stage: Area, size: (u32, u32)) {
        self.offset = self.geometry(stage, size).pan;
    }

    pub fn pan(&mut self, stage: Area, size: (u32, u32), delta: Point) {
        self.offset.0 += delta.0;
        self.offset.1 += delta.1;
        self.clamp(stage, size);
    }

    pub fn zoom(&mut self, stage: Area, size: (u32, u32), anchor: Point, steps: i32) {
        let old = self.geometry(stage, size);
        let (x, y) = center(stage);
        let scale = if steps == 0 {
            1.
        } else {
            let (w, h) = self.dimensions(size);
            let min = (stage.w.max(1.) / w).min(stage.h.max(1.) / h).min(0.05);
            let mut next = (old.scale * 1.25_f32.powi(steps.clamp(-50, 50))).clamp(min, 32.);
            if (old.scale < 1. && next > 1.) || (old.scale > 1. && next < 1.) {
                next = 1.;
            }
            next
        };
        // Keep the source pixel under the pointer fixed until a photo edge meets the viewport.
        let ratio = scale / old.scale;
        self.scale = Some(scale);
        // Use the rounded origin that was actually painted, including odd-sized photos.
        let (w, h) = self.dimensions(size);
        self.offset = (
            anchor.0 - (anchor.0 - old.bounds.x) * ratio - x + w * scale * 0.5,
            anchor.1 - (anchor.1 - old.bounds.y) * ratio - y + h * scale * 0.5,
        );
        self.clamp(stage, size);
    }

    pub fn paint(
        &self,
        target: &mut Pixmap,
        stage: Area,
        size: (u32, u32),
        frame: &Pixmap,
        light: bool,
    ) {
        let image = self.geometry(stage, size).bounds;
        let x = image.x.max(stage.x);
        let y = image.y.max(stage.y);
        let right = (image.x + image.w).min(stage.x + stage.w);
        let bottom = (image.y + image.h).min(stage.y + stage.h);
        let Some(rect) = Rect::from_xywh(
            x,
            y,
            (right - x).round().max(1.),
            (bottom - y).round().max(1.),
        )
        .filter(|_| stage.w >= 1. && stage.h >= 1.) else {
            return;
        };
        let checker = checker(light);
        let mut paint = Paint {
            anti_alias: false,
            shader: Pattern::new(
                checker.as_ref(),
                SpreadMode::Repeat,
                FilterQuality::Nearest,
                1.,
                Transform::from_translate(image.x, image.y),
            ),
            ..Default::default()
        };
        target.fill_rect(rect, &paint, Transform::identity(), None);
        // Orthogonal transforms avoid allocating a rotated copy for every frame.
        let (w, h) = (frame.width() as f32, frame.height() as f32);
        let (x, y, r, b) = (image.x, image.y, image.x + image.w, image.y + image.h);
        let transform = match self.rotation {
            1 => Transform::from_row(0., image.h / w, -image.w / h, 0., r, y),
            2 => Transform::from_row(-image.w / w, 0., 0., -image.h / h, r, b),
            3 => Transform::from_row(0., -image.h / w, image.w / h, 0., x, b),
            _ => Transform::from_row(image.w / w, 0., 0., image.h / h, x, y),
        };
        let native = self.dimensions((frame.width(), frame.height()));
        let quality = if (image.w, image.h) == native {
            FilterQuality::Nearest
        } else {
            FilterQuality::Bilinear
        };
        paint.shader = Pattern::new(frame.as_ref(), SpreadMode::Pad, quality, 1., transform);
        target.fill_rect(rect, &paint, Transform::identity(), None);
    }
}

fn checker(light: bool) -> Pixmap {
    const CELL: usize = 10;
    let mut tile = Pixmap::new(20, 20).unwrap();
    let shades = if light { [230, 204] } else { [64, 87] };
    for (i, pixel) in tile.data_mut().chunks_exact_mut(4).enumerate() {
        let v = shades[(i % 20 / CELL + i / 20 / CELL) % 2];
        pixel.copy_from_slice(&[v, v, v, 255]);
    }
    tile
}

#[cfg(test)]
mod tests {
    use super::*;
    const STAGE: Area = Area::new(12., 45., 754., 480.);
    #[test]
    fn fit_shrinks_but_never_enlarges() {
        let mut view = View::default();
        let small = view.geometry(STAGE, (246, 138));
        assert_eq!(small.scale, 1.);
        assert_eq!((small.bounds.w, small.bounds.h), (246., 138.));
        assert_eq!(center(small.bounds), center(STAGE));
        assert_eq!(view.geometry(STAGE, (2400, 1500)).scale, 754. / 2400.);
        view.rotate();
        assert_eq!(view.geometry(STAGE, (2400, 1500)).scale, 480. / 2400.);
    }

    #[test]
    fn zoom_preserves_pointer_and_pan_stops_at_edges() {
        let mut view = View::default();
        let size = (2400, 1500);
        let cursor = (517., 325.);
        view.zoom(STAGE, size, cursor, 0);
        let before = view.geometry(STAGE, size).bounds;
        view.zoom(STAGE, size, cursor, 1);
        let zoomed = view.geometry(STAGE, size);
        assert_eq!(zoomed.scale, 1.25);
        assert!(((cursor.0 - zoomed.bounds.x) / 1.25 - (cursor.0 - before.x)).abs() < 0.5);
        assert!(((cursor.1 - zoomed.bounds.y) / 1.25 - (cursor.1 - before.y)).abs() < 0.5);
        view.pan(STAGE, size, (1e6, -1e6));
        let panned = view.geometry(STAGE, size).bounds;
        assert_eq!(panned.x, STAGE.x);
        assert_eq!(panned.y + panned.h, STAGE.y + STAGE.h);
        view.fit();
        assert_eq!(view.geometry(STAGE, size).pan, (0., 0.));
    }

    #[test]
    fn checker_is_visible_only_inside_transparent_pixels() {
        let mut image = Pixmap::new(24, 12).unwrap();
        image.data_mut()[..4].copy_from_slice(&[200, 30, 20, 255]);
        let mut out = Pixmap::new(28, 16).unwrap();
        View::default().paint(
            &mut out,
            Area::new(0., 0., 28., 16.),
            (24, 12),
            &image,
            false,
        );
        assert_eq!(out.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(out.pixel(2, 2).unwrap().red(), 200);
        assert_eq!(out.pixel(3, 2).unwrap().red(), 64);
        assert_eq!(out.pixel(13, 2).unwrap().red(), 87);
        assert_eq!(out.pixel(13, 12).unwrap().red(), 64);
    }

    #[test]
    fn rotate_pixels_without_interpolation_or_bleeding_into_chrome() {
        let mut view = View::default();
        let mut image = Pixmap::new(3, 2).unwrap();
        image.data_mut()[..4].copy_from_slice(&[255, 0, 0, 255]);
        let mut out = Pixmap::new(6, 7).unwrap();
        view.rotate();
        let area = Area::new(2., 2., 2., 3.);
        view.paint(&mut out, area, (3, 2), &image, false);
        assert_eq!(out.pixel(3, 2).unwrap().red(), 255);
        view.zoom(area, (3, 2), center(area), 12);
        view.paint(&mut out, area, (3, 2), &image, false);
        assert_eq!(out.pixel(1, 2).unwrap().alpha(), 0);
        assert_eq!(out.pixel(3, 5).unwrap().alpha(), 0);
    }
}
