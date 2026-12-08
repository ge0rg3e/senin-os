use std::{io, os::unix::net::UnixStream};

use senin_ui::{
    Area, Canvas, BAR, BG, HEADER_HEIGHT, HOVER, LINE, MUTED, SELECT, TEAL, TEXT, WELL,
    WINDOW_GUTTER,
};
use tiny_skia::Pixmap;

use crate::{Action, Button, Dialog, Editor};

pub(super) const TEXT_SIZE: f32 = 15.0;
pub(super) const LINE_HEIGHT: f32 = 24.0;
const TOOLBAR: f32 = HEADER_HEIGHT;
const STATUS: f32 = 30.0;
const GUTTER: f32 = 65.0;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    w: f32,
    h: f32,
    pub body: Area,
    pub rows: usize,
    pub columns: usize,
    pub title: Area,
    open: Area,
    save: Area,
    modal: Area,
}

impl Editor {
    pub(super) fn layout(&self) -> Layout {
        let (w, h) = self.config.map_or((890.0, 580.0), |config| {
            (config.width as f32, config.height as f32)
        });
        let body = Area::new(
            GUTTER,
            TOOLBAR + 11.0,
            (w - GUTTER - 15.0).max(0.0),
            (h - TOOLBAR - STATUS - 16.0).max(0.0),
        );
        let width = (w - 24.0).clamp(1.0, 430.0);
        let modal = Area::new((w - width) / 2.0, (h - 174.0) / 2.0, width, 174.0);
        let save = Area::new(w - WINDOW_GUTTER - 80.0, 7.0, 80.0, 30.0);
        let open = Area::new(save.x - 6.0 - 86.0, save.y, 86.0, save.h);
        Layout {
            w,
            h,
            body,
            title: Area::new(0.0, 0.0, (open.x - 8.0).max(0.0), TOOLBAR),
            open,
            save,
            modal,
            rows: (body.h / LINE_HEIGHT).floor().max(1.0) as usize,
            columns: ((body.w - 8.0) / self.cell).floor().max(1.0) as usize,
        }
    }

    pub(super) fn buttons(&self, layout: Layout) -> Vec<Button> {
        let button = |area, label, action, primary| Button {
            area,
            label,
            action,
            primary,
        };
        let panel = layout.modal;
        let modal_button = |right: f32, width, label, action, primary| {
            button(
                Area::new(
                    panel.x + panel.w - right - width,
                    panel.y + panel.h - 46.0,
                    width,
                    32.0,
                ),
                label,
                action,
                primary,
            )
        };
        match self.dialog {
            None => vec![
                button(layout.open, "Open…", Action::Open, false),
                button(layout.save, "Save", Action::Save, self.dirty()),
            ],
            Some(Dialog::Path { save, .. }) => vec![
                modal_button(113.0, 83.0, "Cancel", Action::Cancel, false),
                modal_button(
                    15.0,
                    90.0,
                    if save { "Save" } else { "Open" },
                    Action::Submit,
                    true,
                ),
            ],
            Some(Dialog::Confirm(_)) => vec![
                modal_button(203.0, 80.0, "Cancel", Action::Cancel, false),
                modal_button(105.0, 91.0, "Discard", Action::Discard, false),
                modal_button(15.0, 83.0, "Save", Action::SaveAndContinue, true),
            ],
        }
    }

    pub(super) fn present(&mut self, stream: &mut UnixStream) -> io::Result<()> {
        let Some(config) = self.config else {
            return Ok(());
        };
        let layout = self.layout();
        let pixmap = self
            .frame
            .take()
            .filter(|frame| frame.width() == config.width && frame.height() == config.height)
            .or_else(|| Pixmap::new(config.width, config.height))
            .ok_or_else(|| io::Error::other("could not allocate editor frame"))?;
        let mut canvas = Canvas::new(pixmap, 1.0, &self.fonts);
        canvas.fill(Area::new(0.0, 0.0, layout.w, layout.h), 0.0, BG);
        canvas.fill(Area::new(0.0, 0.0, layout.w, TOOLBAR), 0.0, BAR);
        canvas.fill(Area::new(0.0, TOOLBAR - 1.0, layout.w, 1.0), 0.0, LINE);
        let name = self
            .file
            .as_ref()
            .and_then(|file| file.path.file_name())
            .map_or_else(|| "Untitled".into(), |name| name.to_string_lossy());
        canvas.text(
            Area::new(16.0, 0.0, (layout.title.w - 16.0).max(0.0), TOOLBAR),
            &name,
            14.0,
            TEXT,
            true,
            false,
        );
        let status_y = layout.h - STATUS;
        canvas.fill(Area::new(0.0, status_y, layout.w, STATUS), 0.0, BAR);
        canvas.fill(Area::new(0.0, status_y, layout.w, 1.0), 0.0, LINE);
        let (row, column) = self.buffer.cursor();
        canvas.text(
            Area::new(layout.w - 150.0, status_y, 136.0, STATUS),
            &format!("Ln {}  Col {}", row + 1, column + 1),
            12.0,
            MUTED,
            false,
            false,
        );
        if self.dialog.is_none() {
            if let Some((status, error)) = &self.status {
                canvas.text(
                    Area::new(14.0, status_y, layout.w - 175.0, STATUS),
                    status,
                    12.0,
                    if *error { 0xf2aca0 } else { TEAL },
                    false,
                    false,
                );
            }
        }
        canvas.set_fonts(&self.mono);
        for (index, line) in (self.top..self.buffer.lines())
            .take(layout.rows)
            .enumerate()
        {
            let y = layout.body.y + index as f32 * LINE_HEIGHT;
            canvas.text(
                Area::new(12.0, y, GUTTER - 23.0, LINE_HEIGHT),
                &(line + 1).to_string(),
                12.0,
                MUTED,
                false,
                true,
            );
            if let Some(selection) = self.buffer.selection_in(line) {
                let start = selection
                    .start
                    .saturating_sub(self.left)
                    .min(layout.columns);
                let end = selection.end.saturating_sub(self.left).min(layout.columns);
                canvas.fill(
                    Area::new(
                        layout.body.x + start as f32 * self.cell,
                        y + 2.0,
                        (end - start) as f32 * self.cell,
                        LINE_HEIGHT - 4.0,
                    ),
                    2.0,
                    SELECT,
                );
            }
            let text: String = self
                .buffer
                .line(line)
                .chars()
                .skip(self.left)
                .take(layout.columns)
                .map(|ch| match ch {
                    '\t' => '→',
                    ch if ch.is_control() => '�',
                    _ => ch,
                })
                .collect();
            canvas.text(
                Area::new(layout.body.x, y, layout.body.w, LINE_HEIGHT),
                &text,
                TEXT_SIZE,
                TEXT,
                false,
                false,
            );
            if self.dialog.is_none()
                && self.focused
                && line == row
                && column >= self.left
                && column < self.left + layout.columns
            {
                let x = layout.body.x + (column - self.left) as f32 * self.cell;
                canvas.fill(Area::new(x, y + 4.0, 2.0, LINE_HEIGHT - 8.0), 1.0, TEAL);
            }
        }
        canvas.set_fonts(&self.fonts);
        if let Some(dialog) = &self.dialog {
            canvas.dim(102);
            self.paint_dialog(&mut canvas, layout.modal, dialog);
        }
        for button in self.buttons(layout) {
            let hover = button.area.contains(self.position);
            let color = match (
                self.pressed == Some(button.action) && hover,
                hover,
                button.primary,
            ) {
                (true, _, _) => 0x3e6965,
                (_, true, _) => HOVER,
                (_, _, true) => SELECT,
                _ => WELL,
            };
            canvas.fill(button.area, 9.0, color);
            canvas.text(button.area, button.label, 14.0, TEXT, button.primary, true);
        }
        self.chrome
            .paint(canvas.pixels.data_mut(), config.width, config.height);
        senin_display::present(stream, config, canvas.pixels.data())?;
        self.frame = Some(canvas.pixels);
        Ok(())
    }

    fn paint_dialog(&self, canvas: &mut Canvas<'_>, panel: Area, dialog: &Dialog) {
        canvas.fill(panel, 15.0, LINE);
        canvas.fill(panel.inset(1.0), 14.0, BAR);
        let title = match dialog {
            Dialog::Confirm(_) => "Save your changes?",
            Dialog::Path { save: true, .. } => "Save document",
            Dialog::Path { save: false, .. } => "Open document",
        };
        canvas.text(
            Area::new(panel.x + 17.0, panel.y + 10.0, panel.w - 34.0, 32.0),
            title,
            19.0,
            TEXT,
            true,
            false,
        );
        match dialog {
            Dialog::Path { value, .. } => {
                let field = Area::new(panel.x + 16.0, panel.y + 52.0, panel.w - 32.0, 36.0);
                canvas.fill(field, 9.0, TEAL);
                canvas.fill(field.inset(1.0), 8.0, BG);
                canvas.text(
                    Area::new(field.x + 10.0, field.y, field.w - 20.0, field.h),
                    if value.is_empty() {
                        "Path in Home or an absolute path"
                    } else {
                        value
                    },
                    14.0,
                    if value.is_empty() { MUTED } else { TEXT },
                    false,
                    false,
                );
            }
            Dialog::Confirm(_) => {
                canvas.text(
                    Area::new(panel.x + 17.0, panel.y + 51.0, panel.w - 34.0, 28.0),
                    "Discarding will lose the unsaved edits.",
                    14.0,
                    MUTED,
                    false,
                    false,
                );
            }
        }
        if let Some((status, true)) = &self.status {
            canvas.text(
                Area::new(panel.x + 17.0, panel.y + 92.0, panel.w - 34.0, 22.0),
                status,
                12.0,
                0xf2aca0,
                false,
                false,
            );
        }
    }
}
