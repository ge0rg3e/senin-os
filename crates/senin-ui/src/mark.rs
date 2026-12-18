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
    pub fn draw(self, target: &mut PixmapMut<'_>, x: f32, y: f32, size: f32) {
        let icon = self.image();
        let scale = size / icon.width() as f32;
        target.draw_pixmap(
            0,
            0,
            icon.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..Default::default()
            },
            Transform::from_scale(scale, scale).post_translate(x, y),
            None,
        );
    }
}
