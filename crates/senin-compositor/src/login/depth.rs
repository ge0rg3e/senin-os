//! Skyline coordinates are hand traced on a 960 x 540 reference.
//! See distro/common/depth/CREDITS.md for attribution and licenses.
use super::{rect, text_width, Canvas, Clock, Font, Image, Scene, Size};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Photo {
    Fuji,
    Lavaredo,
    Monument,
}

impl Photo {
    // Files copies the selected JPEG to the user's wallpaper path. Match the
    // actual photo, so replacing it with a different image drops the mask.
    pub fn identify(bytes: &[u8]) -> Option<Self> {
        match (bytes.len(), crc32fast::hash(bytes)) {
            (532765, 0x86604597) => Some(Self::Fuji),
            (2300849, 0x43760bf6) => Some(Self::Lavaredo),
            (1857239, 0x89c404c9) => Some(Self::Monument),
            _ => None,
        }
    }

    pub fn fits(self, size: Size) -> bool {
        size.h >= 540 && size.w >= size.h && size.w * 9 <= size.h * 20
    }

    fn ridge(self) -> &'static [(i32, i32)] {
        match self {
            Self::Fuji => &[
                (0, 400),
                (340, 240),
                (366, 226),
                (390, 211),
                (406, 202),
                (425, 193),
                (446, 180),
                (453, 175),
                (458, 178),
                (482, 175),
                (494, 177),
                (503, 174),
                (518, 178),
                (530, 181),
                (544, 190),
                (550, 191),
                (559, 198),
                (582, 207),
                (601, 217),
                (637, 239),
                (960, 400),
            ],
            Self::Lavaredo => &[
                (0, 290),
                (190, 240),
                (203, 226),
                (208, 206),
                (213, 204),
                (219, 214),
                (223, 222),
                (229, 213),
                (232, 214),
                (235, 206),
                (241, 206),
                (244, 196),
                (256, 190),
                (263, 189),
                (268, 202),
                (271, 243),
                (287, 248),
                (292, 221),
                (303, 209),
                (318, 187),
                (327, 179),
                (328, 174),
                (334, 168),
                (338, 167),
                (344, 154),
                (349, 151),
                (350, 147),
                (354, 147),
                (356, 142),
                (361, 141),
                (367, 143),
                (370, 141),
                (376, 143),
                (380, 148),
                (382, 160),
                (388, 160),
                (391, 168),
                (392, 176),
                (396, 177),
                (402, 171),
                (405, 174),
                (409, 190),
                (415, 195),
                (416, 199),
                (421, 201),
                (425, 246),
                (452, 244),
                (466, 221),
                (473, 217),
                (474, 210),
                (484, 202),
                (486, 190),
                (492, 186),
                (502, 185),
                (507, 188),
                (519, 186),
                (532, 189),
                (538, 194),
                (541, 206),
                (548, 211),
                (559, 216),
                (578, 245),
                (960, 330),
            ],
            Self::Monument => &[
                (0, 315),
                (228, 236),
                (229, 194),
                (232, 175),
                (235, 165),
                (239, 163),
                (243, 162),
                (246, 159),
                (254, 160),
                (258, 163),
                (270, 164),
                (278, 163),
                (290, 165),
                (295, 168),
                (303, 170),
                (306, 180),
                (307, 201),
                (313, 202),
                (315, 206),
                (320, 207),
                (322, 180),
                (327, 179),
                (328, 201),
                (332, 230),
                (339, 251),
                (495, 249),
                (515, 233),
                (519, 222),
                (525, 211),
                (535, 206),
                (548, 204),
                (558, 211),
                (562, 240),
                (736, 247),
                (742, 196),
                (751, 194),
                (754, 187),
                (763, 183),
                (764, 178),
                (775, 176),
                (795, 173),
                (825, 175),
                (829, 181),
                (839, 187),
                (840, 192),
                (846, 194),
                (851, 236),
                (960, 279),
            ],
        }
    }

    fn edge(self, x: f32) -> f32 {
        let points = self.ridge();
        let i = points
            .partition_point(|p| p.0 as f32 <= x)
            .clamp(1, points.len() - 1);
        let (a, b) = points[i - 1];
        let (c, d) = points[i];
        b as f32 + (x - a as f32) * (d - b) as f32 / (c - a) as f32
    }

    pub fn draw(self, scene: &mut Canvas, font: &Font, clock: Clock) {
        self.paint(scene, font, &clock.time_24h(), &clock.login_date());
    }

    fn style(self) -> (f32, u32, f32) {
        match self {
            Self::Fuji => (218., 0xfff9ee, 42.),
            Self::Lavaredo => (183., 0xfff5df, 105.),
            Self::Monument => (199., 0x602638, 4.),
        }
    }

    fn paint(self, scene: &mut Canvas, font: &Font, time: &str, date: &str) {
        let (w, h) = (scene.size.w, scene.size.h);
        let (_, ink, shade) = self.style();
        // Keep the landscape colorful while shading the password area.
        for y in 0..h {
            let t = ((y as f32 / h as f32 - 0.36) * 3.).clamp(0., 1.);
            scene.fill_translucent(
                rect(0, y, w, 1),
                0x071228,
                (shade + (148. - shade) * t) as u8,
            );
        }
        self.draw_digits(scene, scene.size, font, time, date, ink);
    }

    // Only the top of the desktop needs a texture. Keep the photograph
    // unchanged below the clock, with a soft contrast gradient behind it.
    fn desktop_layer(self, size: Size, font: &Font, clock: Clock) -> Image {
        let mut mask = Canvas::new((size.w, size.h / 2).into());
        self.draw_digits(
            &mut mask,
            size,
            font,
            &clock.time_24h(),
            &clock.login_date(),
            0xffffff,
        );
        let (_, ink, shade) = self.style();
        let [_, r, g, b] = ink.to_be_bytes();
        let mut pixels = Vec::with_capacity(mask.pixels.len() * 4);
        for (y, row) in mask.pixels.chunks_exact(size.w as usize).enumerate() {
            let fade = ((0.5 - y as f32 / size.h as f32) / 0.17).clamp(0., 1.);
            let shade = (shade * fade) as u32;
            for pixel in row {
                let alpha = pixel & 255;
                let behind = shade * (255 - alpha) / 255;
                let channel = |fg: u8, bg: u32| ((u32::from(fg) * alpha + bg * behind) / 255) as u8;
                pixels.extend([
                    channel(b, 40),
                    channel(g, 18),
                    channel(r, 7),
                    (alpha + behind) as u8,
                ]);
            }
        }
        Image::new(mask.size, pixels)
    }

    fn draw_digits(
        self,
        scene: &mut Canvas,
        output: Size,
        font: &Font,
        time: &str,
        date: &str,
        ink: u32,
    ) {
        static BOLD: OnceLock<Option<Font>> = OnceLock::new();
        let face = BOLD
            .get_or_init(|| {
                Font::from_bytes(
                    std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf").ok()?,
                    Default::default(),
                )
                .ok()
            })
            .as_ref()
            .unwrap_or(font);
        let (w, h) = (output.w, output.h);
        let scale = (w as f32 / 960.).max(h as f32 / 540.);
        let top = h as f32 * 0.5 - 270. * scale;
        let baseline = top + scale * self.style().0;
        let size = ((baseline - 0.096 * h as f32) / 0.75).min(0.224 * w as f32);
        let spacing = -size * 0.07;
        let width = time
            .chars()
            .map(|ch| face.metrics(ch, size).advance_width + spacing)
            .sum::<f32>()
            - spacing;
        let mut pen = (w as f32 - width) * 0.5;
        let edges: Vec<_> = (0..w)
            .map(|x| top + scale * self.edge(480. + (x as f32 + 0.5 - w as f32 * 0.5) / scale))
            .collect();
        for ch in time.chars() {
            let (metrics, alpha) = face.rasterize(ch, size);
            // Lift the separator above Fuji's summit so both dots remain visible.
            if ch == ':' {
                let radius = size * 0.068;
                let cx = pen + metrics.advance_width * 0.5;
                for offset in [0.535, 0.294] {
                    let cy = baseline - size * offset;
                    for y in (cy - radius - 1.) as i32..=(cy + radius + 1.) as i32 {
                        for x in (cx - radius - 1.) as i32..=(cx + radius + 1.) as i32 {
                            let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                            let alpha = (radius + 0.5 - distance).clamp(0., 1.);
                            if alpha > 0. {
                                scene.fill_translucent(rect(x, y, 1, 1), ink, (255. * alpha) as u8);
                            }
                        }
                    }
                }
                pen += metrics.advance_width + spacing;
                continue;
            }
            let left = pen.round() as i32 + metrics.xmin;
            let y0 = baseline.round() as i32 - metrics.ymin - metrics.height as i32;
            for (i, &coverage) in alpha.iter().enumerate() {
                if coverage == 0 {
                    continue;
                }
                let x = left + (i % metrics.width) as i32;
                let y = y0 + (i / metrics.width) as i32;
                if !(0..w).contains(&x) || !(0..h).contains(&y) {
                    continue;
                }
                let a = (coverage as f32 * (edges[x as usize] - y as f32).clamp(0., 1.)) as u32;
                let p = &mut scene.pixels[(y * w + x) as usize];
                let mix = |shift: u32| {
                    (((ink >> shift) & 255u32) * a + ((*p >> shift) & 255) * (255 - a)) / 255
                };
                *p = mix(16) << 16 | mix(8) << 8 | mix(0);
            }
            pen += metrics.advance_width + spacing;
        }
        let px = (h as f32 * 0.031).max(16.);
        let width = text_width(face, date, px) + 2;
        scene.label(
            face,
            rect((w - width) / 2, h / 40, width, (px * 1.6) as i32),
            date,
            ink,
            px,
        );
    }
}

#[test]
fn profiles_match_the_distributed_jpegs() {
    for (name, photo) in [
        ("Fuji", Photo::Fuji),
        ("Lavaredo", Photo::Lavaredo),
        ("Monument", Photo::Monument),
    ] {
        let path = format!("../../distro/common/depth/{name}.jpg");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(Photo::identify(&bytes), Some(photo));
        assert!(photo.ridge().windows(2).all(|p| p[0].0 < p[1].0));
        assert!(photo.fits((1920, 1080).into()));
        assert!(!photo.fits((640, 480).into()));
        if let Some(dir) = std::env::var_os("SENIN_DEPTH_PREVIEW") {
            let image = crate::shell::load_wallpaper(std::path::Path::new(&path)).unwrap();
            let font = Font::from_bytes(
                std::fs::read(crate::shell::FONT).unwrap(),
                Default::default(),
            )
            .unwrap();
            let mut canvas = Canvas::new((1920, 1080).into());
            canvas.wallpaper(&image);
            photo.paint(&mut canvas, &font, "09:41", "Monday, June 8");
            let mut pixmap = tiny_skia::Pixmap::new(1920, 1080).unwrap();
            for (dst, pixel) in pixmap.data_mut().chunks_exact_mut(4).zip(canvas.pixels) {
                let [_, r, g, b] = pixel.to_be_bytes();
                dst.copy_from_slice(&[r, g, b, 255]);
            }
            pixmap
                .save_png(std::path::Path::new(&dir).join(format!("{name}-clock.png")))
                .unwrap();
        }
    }
}

#[derive(Default)]
pub(crate) struct DesktopClock {
    layer: Option<(Photo, Size, Clock, Image)>,
}

impl DesktopClock {
    pub fn layer(
        &mut self,
        photo: Option<Photo>,
        size: Size,
        clock: Option<Clock>,
        font: &Font,
    ) -> Option<&Image> {
        let Some((photo, clock)) = photo.filter(|p| p.fits(size)).zip(clock) else {
            self.layer = None;
            return None;
        };
        if !matches!(&self.layer,Some((p,s,t,_)) if (*p,*s,*t)==(photo,size,clock)) {
            self.layer = Some((photo, size, clock, photo.desktop_layer(size, font, clock)));
        }
        self.layer.as_ref().map(|(_, _, _, image)| image)
    }
}

#[test]
fn desktop_layer_tracks_the_minute_photo_and_output() {
    let font = Font::from_bytes(
        std::fs::read(crate::shell::FONT).unwrap(),
        Default::default(),
    )
    .unwrap();
    let mut cache = DesktopClock::default();
    let size = (960, 540).into();
    let clock = Clock::now().unwrap();
    let photo = Some(Photo::Fuji);
    let first = cache.layer(photo, size, Some(clock), &font).unwrap();
    assert_eq!(first.size, (960, 270).into());
    assert!(first.bgra.chunks_exact(4).any(|p| p[3] == 255));
    for (i, p) in first.bgra.chunks_exact(4).enumerate() {
        assert!(p[..3].iter().all(|v| *v <= p[3]));
        if (i / 960) as f32 > Photo::Fuji.edge((i % 960) as f32) + 1. {
            assert!(p[3] <= 42);
        }
    }
    let id = first.id;
    assert_eq!(cache.layer(photo, size, Some(clock), &font).unwrap().id, id);
    let changed = cache
        .layer(Some(Photo::Monument), size, Some(clock), &font)
        .unwrap()
        .id;
    assert_ne!(id, changed);
    assert_eq!(
        cache
            .layer(photo, (1280, 720).into(), Some(clock), &font)
            .unwrap()
            .size,
        (1280, 360).into()
    );
    assert!(cache.layer(None, size, Some(clock), &font).is_none());
    assert!(cache
        .layer(photo, (640, 480).into(), Some(clock), &font)
        .is_none());
}
