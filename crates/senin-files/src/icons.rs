//! Shared artwork for Files, desktop tiles and their drag previews.
use std::{path::Path, sync::OnceLock};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub struct Raster {
    rgba: Pixmap,
    bgra: OnceLock<Vec<u8>>,
}

impl Raster {
    pub(crate) fn new(rgba: Pixmap) -> Self {
        Self {
            rgba,
            bgra: OnceLock::new(),
        }
    }

    pub fn rgba(&self) -> &Pixmap {
        &self.rgba
    }

    // The compositor takes premultiplied BGRA, while native clients use RGBA.
    pub fn bgra(&self) -> &[u8] {
        self.bgra.get_or_init(|| {
            let mut pixels = self.rgba.data().to_vec();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            pixels
        })
    }
}

pub(crate) fn resize(source: &Pixmap, width: u32, height: u32) -> Pixmap {
    let mut image = Pixmap::new(width, height).unwrap();
    image.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..Default::default()
        },
        Transform::from_scale(
            width as f32 / source.width() as f32,
            height as f32 / source.height() as f32,
        ),
        None,
    );
    image
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconSize {
    List,
    Small,
    Medium,
    Large,
    ExtraLarge,
}

impl IconSize {
    pub fn pixels(self) -> u32 {
        [24, 32, 40, 48, 64][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileIcon {
    Folder,
    Document,
    Media,
    Package,
    Installer,
}

impl FileIcon {
    pub fn for_path(path: &Path, folder: bool) -> Self {
        if folder {
            Self::Folder
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("deb"))
        {
            Self::Package
        } else if super::media_kind(path).is_some() {
            Self::Media
        } else {
            Self::Document
        }
    }

    pub fn image(self, size: IconSize) -> &'static Raster {
        // List, small, medium, large and extra large.
        static CACHE: [[OnceLock<Raster>; 5]; 5] = [const { [const { OnceLock::new() }; 5] }; 5];
        let side = size.pixels();
        CACHE[self as usize][size as usize].get_or_init(|| {
            let source = match self {
                Self::Folder => senin_ui::Mark::Files.image(),
                Self::Document => {
                    static IMAGE: OnceLock<Pixmap> = OnceLock::new();
                    IMAGE.get_or_init(|| {
                        Pixmap::decode_png(include_bytes!("../../../icons/document.png"))
                            .expect("bundled document icon")
                    })
                }
                Self::Media => {
                    static IMAGE: OnceLock<Pixmap> = OnceLock::new();
                    IMAGE.get_or_init(|| {
                        Pixmap::decode_png(include_bytes!("../../../icons/media-file.png"))
                            .expect("bundled media icon")
                    })
                }
                Self::Package => {
                    let mut image = Pixmap::new(side, side).unwrap();
                    draw_package(&mut image);
                    return Raster::new(image);
                }
                Self::Installer => {
                    static LOGO: OnceLock<Pixmap> = OnceLock::new();
                    LOGO.get_or_init(|| {
                        Pixmap::load_png("/usr/local/libexec/senin-live/installer.png")
                            .unwrap_or_else(|_| senin_ui::Mark::Software.image().clone())
                    })
                }
            };
            Raster::new(resize(source, side, side))
        })
    }
}

fn draw_package(image: &mut tiny_skia::Pixmap) {
    use tiny_skia::{FillRule, Paint, PathBuilder, Transform};
    let scale = image.width() as f32 / 48.;
    let mut face = |points: [(f32, f32); 4], color: [u8; 3]| {
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        for (x, y) in &points[1..] {
            path.line_to(*x, *y);
        }
        path.close();
        let mut paint = Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], 255);
        image.fill_path(
            &path.finish().unwrap(),
            &paint,
            FillRule::Winding,
            Transform::from_scale(scale, scale),
            None,
        );
    };
    let top = (24., 2.);
    let left = (4., 11.);
    let right = (44., 11.);
    let middle = (24., 20.);
    let bottom = (24., 46.);
    face([left, middle, bottom, (4., 36.)], [228, 163, 91]);
    face([middle, right, (44., 36.), bottom], [185, 115, 64]);
    face([top, right, middle, left], [255, 206, 147]);
    face(
        [(11., 7.85), (17., 5.15), (37., 14.15), (31., 16.85)],
        [255, 234, 195],
    );
    face(
        [(31., 16.85), (37., 14.15), (37., 22.), (31., 24.7)],
        [250, 195, 126],
    );
    face(
        [(8., 26.), (17., 30.5), (17., 36.), (8., 31.5)],
        [255, 239, 211],
    );
}
