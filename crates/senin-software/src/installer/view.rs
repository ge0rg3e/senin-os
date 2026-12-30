use super::{Button, Installer, State};
use senin_display::{Configure, Setting};
use senin_ui::{
    Area as A, Canvas, Fonts, Mark, Pixmap, BG, HEADER_HEIGHT, HOVER, LINE, MUTED, SIDE, TEAL,
    TEXT, WELL,
};
use std::io;

fn paragraph(c: &mut Canvas, x: f32, mut y: f32, w: f32, text: &str, color: u32) -> f32 {
    for line in text.lines() {
        let mut row = String::new();
        let mut width = 0.;
        for word in line.split_whitespace() {
            let advance = c.label_width(word, 13.) + 4.;
            if width + advance > w && !row.is_empty() {
                c.text(A::new(x, y, w, 21.), &row, 13., color, false, false);
                y += 21.;
                row.clear();
                width = 0.;
            }
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
            width += advance;
        }
        c.text(A::new(x, y, w, 21.), &row, 13., color, false, false);
        y += 25.;
    }
    y
}

impl Installer {
    fn button(&mut self, c: &mut Canvas, area: A, label: &str, button: Button) {
        self.buttons.push((button, area));
        let primary = button == Button::Primary;
        c.fill(
            area,
            10.,
            if primary {
                TEAL
            } else if self.hover == Some(button) {
                HOVER
            } else {
                WELL
            },
        );
        c.outline_alpha(area, 10., TEXT, 24);
        if primary && self.hover == Some(button) {
            c.fill_alpha(area, 10., TEXT, 28);
        }
        c.text(
            area,
            label,
            13.,
            if primary { BG } else { TEXT },
            true,
            true,
        );
    }

    pub(super) fn draw(&mut self, cfg: Configure, fonts: &Fonts) -> io::Result<Pixmap> {
        let (w, h) = (cfg.width as f32, cfg.height as f32);
        let mut c = Canvas::new(
            Pixmap::new(cfg.width, cfg.height).ok_or(io::ErrorKind::InvalidInput)?,
            1.,
            fonts,
        );
        c.appearance(self.settings);
        self.buttons.clear();
        let width = (w - 44.).clamp(120., 680.);
        let x = (w - width) / 2.;
        let right = x + width;
        let auth = matches!(self.state, State::Password(_));
        let bottom = h - if auth { 130. } else { 78. };
        loop {
            c.fill(A::new(0., 0., w, h), 0., BG);
            let mut y = HEADER_HEIGHT + 17. - self.scroll as f32;
            let name = self
                .package
                .as_ref()
                .map_or(self.file.as_str(), |p| &p.name);
            c.fill_alpha(A::new(x, y, 58., 58.), 15., TEAL, 30);
            c.icon(x + 29., y + 29., 31., "package", TEAL);
            c.text(
                A::new(x + 73., y + 1., width - 73., 31.),
                name,
                21.,
                TEXT,
                true,
                false,
            );
            let subtitle = self.package.as_ref().map_or_else(
                || "Debian package".into(),
                |p| format!("Version {}  ·  {}", p.version, p.arch),
            );
            c.text(
                A::new(x + 73., y + 32., width - 73., 23.),
                &subtitle,
                13.,
                MUTED,
                false,
                false,
            );
            y += 77.;
            let status = match self.state {
                State::Reading => "Reading package…".into(),
                State::Checking => "Checking dependencies…".into(),
                State::Failed => "Cannot install this package".into(),
                State::Done => "Installation complete".into(),
                State::Installing => self
                    .progress
                    .as_ref()
                    .map_or("Preparing installation…".into(), |(s, _)| s.clone()),
                State::Password(_) => "Administrator approval required".into(),
                State::Ready if self.error.is_some() => "Installation stopped".into(),
                State::Ready => match &self.package.as_ref().unwrap().installed {
                    None => "Ready to install".into(),
                    Some(_) if self.package.as_ref().unwrap().action() == "Reinstall" => {
                        "This version is already installed".into()
                    }
                    Some(v) => format!("Installed version  {v}"),
                },
            };
            let accent = if self.error.is_some() { 0xe07458 } else { TEAL };
            c.fill_alpha(A::new(x, y, width, 39.), 10., accent, 24);
            c.fill(A::new(x + 15., y + 16., 7., 7.), 4., accent);
            c.text(
                A::new(x + 32., y, width - 43., 39.),
                &status,
                13.,
                TEXT,
                true,
                false,
            );
            y += 49.;
            if let Some(error) = &self.error {
                y = paragraph(&mut c, x, y, width, error, TEXT) + 8.;
            }
            if let Some(p) = &self.package {
                let key = (width * 0.36).min(132.);
                for (title, value) in [
                    ("File", &self.file),
                    ("Maintainer", &p.maintainer),
                    ("Installed size", &p.size),
                ] {
                    c.text(A::new(x, y, key, 28.), title, 13., MUTED, false, false);
                    c.text(
                        A::new(x + key, y, width - key, 28.),
                        value,
                        13.,
                        TEXT,
                        false,
                        false,
                    );
                    y += 28.;
                }
                y += 10.;
                c.fill(A::new(x, y, width, 1.), 0., LINE);
                y += 12.;
                if !self.plan.is_empty() {
                    y = paragraph(&mut c, x, y, width, &self.plan, TEAL) + 6.;
                }
                if !p.description.is_empty() {
                    c.text(
                        A::new(x, y, width, 26.),
                        "Description",
                        14.,
                        TEXT,
                        true,
                        false,
                    );
                    y = paragraph(&mut c, x, y + 29., width, &p.description, TEXT);
                }
            }
            self.limit = (y + 16. + self.scroll as f32 - bottom).ceil().max(0.) as i32;
            if self.scroll <= self.limit {
                break;
            }
            self.scroll = self.limit;
        }
        c.fill(A::new(0., 0., w, HEADER_HEIGHT), 0., BG);
        c.text(
            A::new(45., 0., w - 165., HEADER_HEIGHT),
            "Package Installer",
            14.,
            TEXT,
            true,
            false,
        );
        self.chrome.paint(
            c.pixels.data_mut(),
            cfg.width,
            cfg.height,
            Mark::Software,
            self.settings.get(Setting::LightTheme) != 0,
        );
        if self.limit > 0 {
            let track = bottom - HEADER_HEIGHT;
            let thumb = (track * track / (track + self.limit as f32)).max(18.);
            c.fill_alpha(
                A::new(
                    w - 8.,
                    HEADER_HEIGHT + (track - thumb) * self.scroll as f32 / self.limit as f32,
                    4.,
                    thumb,
                ),
                2.,
                MUTED,
                140,
            );
        }
        c.fill(A::new(0., bottom, w, h - bottom), 0., SIDE);
        c.fill(A::new(0., bottom, w, 1.), 0., LINE);
        let y = h - 52.;
        match self.state {
            State::Password(_) | State::Ready => {
                let label = if auth {
                    let field = A::new(x, bottom + 13., width, 37.);
                    c.fill(field, 9., TEAL);
                    c.fill(field.inset(1.5), 8., WELL);
                    self.field.paint(
                        &mut c,
                        field.inset(9.),
                        &self.secret,
                        "Login password",
                        14.,
                        true,
                    );
                    "Authorize"
                } else {
                    c.text(
                        A::new(x, bottom + 3., width, 21.),
                        "Only install packages from sources you trust.",
                        12.,
                        MUTED,
                        false,
                        false,
                    );
                    self.package.as_ref().unwrap().action()
                };
                self.button(
                    &mut c,
                    A::new(right - 213., y, 94., 36.),
                    "Cancel",
                    Button::Cancel,
                );
                self.button(
                    &mut c,
                    A::new(right - 109., y, 109., 36.),
                    label,
                    Button::Primary,
                );
            }
            State::Installing => {
                let pct = self.progress.as_ref().map_or(0., |(_, n)| *n);
                c.text(
                    A::new(x, bottom + 10., width, 28.),
                    "Installing package…",
                    13.,
                    TEXT,
                    true,
                    false,
                );
                c.fill(A::new(x, bottom + 45., width, 6.), 3., WELL);
                c.fill(A::new(x, bottom + 45., width * pct / 100., 6.), 3., TEAL);
            }
            _ => self.button(
                &mut c,
                A::new(right - 100., y - 5., 100., 36.),
                if matches!(self.state, State::Done) {
                    "Done"
                } else {
                    "Close"
                },
                Button::Cancel,
            ),
        }
        Ok(c.pixels)
    }
}
