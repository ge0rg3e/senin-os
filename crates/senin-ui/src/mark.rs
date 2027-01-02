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
    Software,
    Calendar,
    Calculator,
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
            Self::Software => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-software.png"))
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
            Self::Calendar => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-calendar.png"))
                        .expect("bundled icon")
                })
            }
            Self::Calculator => {
                static ICON: OnceLock<Pixmap> = OnceLock::new();
                ICON.get_or_init(|| {
                    Pixmap::decode_png(include_bytes!("../../../icons/senin-calculator.png"))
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
        static SMALL: [OnceLock<Pixmap>; 9] = [const { OnceLock::new() }; 9];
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
        if matches!(self, Self::Settings) && (20.0..=32.0).contains(&size) {
            draw_settings(target, x, y, size);
            return;
        }
        // The fine lines in the 64px artwork are thinner than a pixel here.
        if (20.0..=26.0).contains(&size) && matches!(self, Self::Terminal | Self::TaskManager) {
            self.draw_compact(target, x, y, size);
            return;
        }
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

impl Mark {
    fn draw_compact(self, target: &mut PixmapMut<'_>, x: f32, y: f32, size: f32) {
        use tiny_skia::{
            Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder,
            Point, SpreadMode, Stroke,
        };
        let terminal = matches!(self, Self::Terminal);
        let transform =
            Transform::from_scale(size / 24., size / 24.).post_translate(x.round(), y.round());
        let (top, bottom, edge) = if terminal {
            ((56, 56, 58), (35, 35, 37), 0xb9b9ba)
        } else {
            ((6, 220, 232), (0, 103, 163), 0x78edfb)
        };
        let face = crate::rounded_path(crate::Area::new(1.5, 1.5, 21., 21.), 5.).unwrap();
        let gradient = LinearGradient::new(
            Point::from_xy(0., 1.),
            Point::from_xy(0., 23.),
            vec![
                GradientStop::new(0., Color::from_rgba8(top.0, top.1, top.2, 255)),
                GradientStop::new(1., Color::from_rgba8(bottom.0, bottom.1, bottom.2, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        target.fill_path(
            &face,
            &Paint {
                shader: gradient,
                ..Paint::default()
            },
            FillRule::Winding,
            transform,
            None,
        );
        let mut stroke = Stroke {
            width: if terminal { 1.2 } else { 0.65 },
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        target.stroke_path(
            &face,
            &crate::paint_alpha(edge, if terminal { 255 } else { 150 }),
            &stroke,
            transform,
            None,
        );
        let mut symbol = PathBuilder::new();
        if terminal {
            symbol.move_to(6., 7.);
            symbol.line_to(10., 10.);
            symbol.line_to(6., 13.);
            symbol.move_to(12., 14.5);
            symbol.line_to(17., 14.5);
        } else {
            symbol.move_to(4., 14.5);
            symbol.line_to(7., 14.5);
            symbol.line_to(10., 7.);
            symbol.line_to(13.5, 16.);
            symbol.line_to(16., 11.);
            symbol.line_to(18., 14.5);
            symbol.line_to(20., 14.5);
        }
        stroke.width = 1.55;
        target.stroke_path(
            &symbol.finish().unwrap(),
            &crate::paint(0xffffff),
            &stroke,
            transform,
            None,
        );
    }
}

fn draw_settings(target: &mut PixmapMut<'_>, x: f32, y: f32, size: f32) {
    use tiny_skia::{FillRule, LineCap, PathBuilder, Stroke};
    let t = Transform::from_scale(size / 24., size / 24.).post_translate(x.round(), y.round());
    let face = PathBuilder::from_circle(12., 12., 11.).unwrap();
    target.fill_path(&face, &crate::paint(0x696b76), FillRule::Winding, t, None);
    let mut gear = PathBuilder::new();
    for i in 0..12 {
        let (s, c) = (i as f32 * std::f32::consts::TAU / 12.).sin_cos();
        gear.move_to(12. + c * 6.5, 12. + s * 6.5);
        gear.line_to(12. + c * 8., 12. + s * 8.);
    }
    let ink = crate::paint(0xf6f7fb);
    let mut stroke = Stroke {
        width: 1.8,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    target.stroke_path(&gear.finish().unwrap(), &ink, &stroke, t, None);
    for radius in [6.4, 2.45] {
        let circle = PathBuilder::from_circle(12., 12., radius).unwrap();
        stroke.width = 1.6;
        target.stroke_path(&circle, &ink, &stroke, t, None);
    }
}
