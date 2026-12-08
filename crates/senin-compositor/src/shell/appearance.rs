use super::{preferences::Setting, rounded, Action, Control, LabelStyle, Shell, MENU};
use crate::{
    geometry::{Rectangle, Size},
    render::Image,
};

const WIDTH: i32 = 360;
const HEIGHT: i32 = 224;
const HEADER: i32 = 48;
const ROW: i32 = 48;
const INSET: i32 = 14;
pub(super) const MIN_OUTPUT_HEIGHT: i32 = HEIGHT + 64;

impl Shell {
    pub(super) fn appearance_bounds(&self, size: Size) -> Option<Rectangle> {
        let taskbar = self.dock_bounds(size)?;
        let width = WIDTH.min(size.w - 20);
        (taskbar.loc.y >= HEIGHT + 22).then(|| {
            Rectangle::new(
                (
                    (taskbar.loc.x + taskbar.size.w - width).clamp(10, size.w - width - 10),
                    taskbar.loc.y - HEIGHT - 12,
                )
                    .into(),
                (width, HEIGHT).into(),
            )
        })
    }

    pub(super) fn appearance_controls(&self, width: i32) -> Vec<Control> {
        Setting::ALL
            .into_iter()
            .enumerate()
            .map(|(index, setting)| Control {
                action: Action::ChangeAppearance(setting),
                bounds: Rectangle::new(
                    (INSET, HEADER + index as i32 * ROW).into(),
                    (width - 2 * INSET, ROW - 4).into(),
                ),
                label: setting.label().into(),
                active: index == self.appearance_selection,
            })
            .collect()
    }

    pub(super) fn paint_appearance(&self, size: Size) -> Image {
        let width = size.w;
        let mut pixels = vec![0; (width * size.h * 4) as usize];
        rounded(
            &mut pixels,
            width,
            Rectangle::from_size(size),
            18,
            self.panel_border(),
        );
        rounded(
            &mut pixels,
            width,
            Rectangle::new((1, 1).into(), (width - 2, size.h - 2).into()),
            17,
            self.material(MENU),
        );
        self.draw_text(
            &mut pixels,
            width,
            Rectangle::new((INSET + 9, 7).into(), (width - 2 * INSET - 9, 38).into()),
            "Appearance",
            LabelStyle {
                size: 20.0,
                color: [247, 251, 250, 255],
                centered: false,
            },
        );
        for item in self.appearance_controls(width) {
            let Action::ChangeAppearance(setting) = item.action else {
                continue;
            };
            let enabled = setting.enabled(self.preferences.current);
            let bounds = item.bounds;
            let x = bounds.loc.x;
            let y = bounds.loc.y;
            let pressed = self.pressed.as_ref() == Some(&item.action)
                && self.hover.as_ref() == Some(&item.action);
            let hovered = self.hover.as_ref() == Some(&item.action);
            let row = if pressed {
                [67, 95, 98, 255]
            } else if hovered {
                [52, 70, 77, 255]
            } else {
                [37, 45, 50, 237]
            };
            if item.active || hovered {
                rounded(
                    &mut pixels,
                    width,
                    bounds,
                    10,
                    if item.active {
                        [115, 163, 162, 255]
                    } else {
                        [105, 127, 136, 180]
                    },
                );
                rounded(
                    &mut pixels,
                    width,
                    Rectangle::new(
                        (x + 1, y + 1).into(),
                        (bounds.size.w - 2, bounds.size.h - 2).into(),
                    ),
                    9,
                    self.material(row),
                );
            } else {
                rounded(&mut pixels, width, bounds, 10, self.material(row));
            }
            let detail = match setting {
                Setting::Motion => "Open panels without transitions",
                Setting::Transparency => "Use solid backgrounds for panels",
                Setting::Contrast => "Strengthen panel borders and text",
            };
            let text_width = bounds.size.w - 72;
            self.draw_text(
                &mut pixels,
                width,
                Rectangle::new((x + 11, y + 3).into(), (text_width, 19).into()),
                &item.label,
                LabelStyle {
                    size: 14.0,
                    color: [247, 251, 250, 255],
                    centered: false,
                },
            );
            let secondary = if self.preferences.current.high_contrast {
                [230, 240, 240, 255]
            } else {
                [173, 194, 193, 255]
            };
            self.draw_text(
                &mut pixels,
                width,
                Rectangle::new((x + 11, y + 21).into(), (text_width, 18).into()),
                detail,
                LabelStyle {
                    size: 11.5,
                    color: secondary,
                    centered: false,
                },
            );
            let switch_x = x + bounds.size.w - 55;
            let switch_y = y + 11;
            rounded(
                &mut pixels,
                width,
                Rectangle::new((switch_x, switch_y).into(), (42, 22).into()),
                11,
                if enabled {
                    [140, 210, 187, 255]
                } else {
                    [80, 95, 104, 255]
                },
            );
            let thumb_x = switch_x + if enabled { 23 } else { 3 };
            rounded(
                &mut pixels,
                width,
                Rectangle::new((thumb_x, switch_y + 3).into(), (16, 16).into()),
                8,
                if enabled {
                    [27, 62, 54, 255]
                } else {
                    [232, 241, 238, 255]
                },
            );
        }
        if self.preferences.save_error {
            self.draw_text(
                &mut pixels,
                width,
                Rectangle::new((INSET + 9, HEIGHT - 29).into(), (width - 40, 20).into()),
                "Settings could not be saved",
                LabelStyle {
                    size: 11.5,
                    color: [249, 183, 159, 255],
                    centered: false,
                },
            );
        }
        Image::new(size, pixels)
    }
}
