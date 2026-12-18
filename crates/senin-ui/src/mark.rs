use std::sync::OnceLock;
use tiny_skia::{FilterQuality, Pixmap, PixmapMut, PixmapPaint, Transform};
#[derive(Clone, Copy)]
pub enum Mark {
    Files,
    Terminal,
    Editor,
    Media,
    Settings,
    TaskManager,
}
impl Mark {
    pub fn image(self) -> &'static Pixmap {
        match self {
            Self::Files => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-files.png"))
                        .expect("bundled icon")
                })
            }
            Self::Terminal => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-terminal.png"))
                        .expect("bundled icon")
                })
            }
            Self::Editor => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-editor.png"))
                        .expect("bundled icon")
                })
            }
            Self::Media => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-media.png"))
                        .expect("bundled icon")
                })
            }
            Self::TaskManager => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-task-manager.png"))
                        .expect("bundled icon")
                })
            }
            Self::Settings => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-settings.png"))
                        .expect("bundled icon")
                })
            }
        }
    }
    // Prefilter the bundled 64px images before drawing small marks. A single
    // bilinear lookup can skip entire strokes of the terminal prompt.
    fn small(self) -> &'static Pixmap {
        static SMALL: [OnceLock<Pixmap>; 6] = [const { OnceLock::new() }; 6];
        SMALL[self as usize].get_or_init(|| {
            let icon = self.image();
            let mut half = Pixmap::new(icon.width() / 2, icon.height() / 2).unwrap();
            half.draw_pixmap(
                0,
                0,
                icon.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                Transform::from_scale(0.5, 0.5),
                None,
            );
            half
        })
    }

    pub fn draw(self, target: &mut PixmapMut<'_>, x: f32, y: f32, size: f32) {
        let icon = if size <= 32. {
            self.small()
        } else {
            self.image()
        };
        let scale = size / icon.width() as f32;
        target.draw_pixmap(
            0,
            0,
            icon.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..Default::default()
            },
            Transform::from_scale(scale, scale).post_translate(x, y),
            None,
        );
    }
}
