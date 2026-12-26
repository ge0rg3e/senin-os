use super::{rounded, LabelStyle, Point, Rectangle, Shell, Size};
use crate::state::{ClipboardRequest, PasteTarget};
use senin_display::{Key, Modifiers, NamedKey};
use senin_ui::{Area, TextInput};

impl Shell {
    pub(super) fn panel_input(
        &mut self,
        size: Size,
        point: Point<f64>,
    ) -> Option<(&mut TextInput, f32, f32)> {
        let (field, bounds) = if self.password_prompt() {
            let bounds = self.quick_bounds(size)?;
            (&mut self.quick.field, bounds)
        } else if self.launcher.open
            && !self.power_popup_open()
            && Self::work_area(size).to_f64().contains(point)
        {
            let bounds = self.panel_bounds(size)?;
            (&mut self.launcher.field, bounds)
        } else {
            return None;
        };
        let p = point - bounds.loc.to_f64();
        Some((field, p.x as f32, p.y as f32))
    }

    fn text_field(&mut self) -> Option<(PasteTarget, &mut TextInput, &mut String)> {
        if self.desktop_files.editing_name() {
            let (field, text) = self.desktop_files.name_input()?;
            Some((PasteTarget::DesktopName, field, text))
        } else if self.launcher.open && !self.quick.open && !self.power_popup_open() {
            Some((
                PasteTarget::Launcher,
                &mut self.launcher.field,
                &mut self.launcher.query,
            ))
        } else {
            None
        }
    }

    fn refresh_field(&mut self, target: PasteTarget) {
        if target == PasteTarget::Launcher {
            self.launcher.navigating = false;
            self.launcher.selected = 0;
            self.launcher
                .fit(self.results().len(), Self::visible_rows(self.size));
            self.invalidate();
        }
    }

    pub(crate) fn field_clipboard(
        &mut self,
        key: Key,
        mods: Modifiers,
        requests: &mut Vec<ClipboardRequest>,
    ) -> bool {
        if !mods.ctrl
            || mods.alt
            || mods.logo
            || !matches!(key, Key::Text('c' | 'C' | 'v' | 'V' | 'x' | 'X'))
        {
            return false;
        }
        let Some((target, field, text)) = self.text_field() else {
            return false;
        };
        if matches!(key, Key::Text('v' | 'V')) {
            requests.push(ClipboardRequest::Paste(target));
        } else if let Some(selected) = field.selected(text) {
            requests.push(ClipboardRequest::Copy(selected.to_owned()));
            if matches!(key, Key::Text('x' | 'X')) {
                field.edit(text, Key::Named(NamedKey::Delete), Modifiers::default());
                self.refresh_field(target);
            }
        }
        true
    }

    pub(crate) fn paste_field(&mut self, target: PasteTarget, value: &str) {
        if let Some((current, field, text)) = self.text_field() {
            if current == target && field.paste(text, value) {
                self.refresh_field(target);
            }
        }
    }

    // The small launcher and desktop icon tiles use the compositor's BGRA renderer.
    pub(super) fn draw_input(
        &self,
        pixels: &mut [u8],
        stride: i32,
        bounds: Rectangle,
        field: &TextInput,
        text: &str,
        hint: &str,
        style: LabelStyle,
        show_highlight: bool,
        wrap_text: bool,
    ) {
        let area = Area::new(
            bounds.loc.x as f32,
            bounds.loc.y as f32,
            bounds.size.w as f32 - 6.,
            bounds.size.h as f32,
        );
        if wrap_text {
            let size = self.label_size(style.size, bounds.size.h);
            let line_height = (size + 5.).ceil();
            let measure = |s: &str| {
                senin_ui::emoji::symbols(s)
                    .map(|symbol| symbol.advance(&self.font, size, 1.))
                    .sum::<f32>()
            };
            let layout = field.layout_wrapped(area, text, line_height, measure);
            let rectangle = |r: Area| {
                Rectangle::new(
                    (r.x.round() as i32, r.y.round() as i32).into(),
                    (r.w.round() as i32, r.h.round() as i32).into(),
                )
            };
            for line in layout.lines {
                if show_highlight {
                    if let Some(highlight) = line.highlight {
                        rounded(pixels, stride, rectangle(highlight), 1, [145, 95, 40, 255]);
                    }
                }
                self.draw_text(
                    pixels,
                    stride,
                    rectangle(line.area),
                    line.text,
                    LabelStyle {
                        centered: true,
                        ..style
                    },
                );
            }
            if let Some(caret) = layout.caret {
                rounded(pixels, stride, rectangle(caret), 0, self.accent());
            }
            return;
        }
        let size = self.label_size(style.size, bounds.size.h);
        let measure = |s: &str| {
            senin_ui::emoji::symbols(s)
                .map(|symbol| symbol.advance(&self.font, size, 1.))
                .sum::<f32>()
        };
        let initial = field.layout(area, text, true, size + 5., measure);
        let visible_text = if text.is_empty() {
            hint
        } else {
            initial.text.as_ref()
        };
        let offset = if style.centered {
            ((area.w - measure(visible_text)) * 0.5).max(0.)
        } else {
            0.
        };
        let layout = if offset > 0. {
            field.layout(
                Area::new(area.x + offset, area.y, area.w - offset, area.h),
                text,
                true,
                size + 5.,
                measure,
            )
        } else {
            initial
        };
        let rectangle = |r: Area| {
            Rectangle::new(
                (r.x.round() as i32, r.y.round() as i32).into(),
                (r.w.round() as i32, r.h.round() as i32).into(),
            )
        };
        if show_highlight {
            if let Some(r) = layout.highlight {
                rounded(pixels, stride, rectangle(r), 1, [145, 95, 40, 255]);
            }
        }
        self.draw_text(
            pixels,
            stride,
            bounds,
            if text.is_empty() { hint } else { &layout.text },
            style,
        );
        if let Some(r) = layout.caret {
            rounded(pixels, stride, rectangle(r), 0, self.accent());
        }
    }
}
