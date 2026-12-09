mod symbols;

use senin_display::{Configure, Region, Setting};
use senin_ui::{Area, Canvas, Fonts};
use tiny_skia::Pixmap;

use crate::App;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Account,
    General,
    Appearance,
    Desktop,
    Displays,
}

impl Page {
    pub const ALL: [Self; 5] = [
        Self::Account,
        Self::General,
        Self::Appearance,
        Self::Desktop,
        Self::Displays,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Desktop => "Desktop & Dock",
            Self::Displays => "Displays",
        }
    }

    pub fn keywords(self) -> &'static str {
        match self {
            Self::Account => "profile user username local account home",
            Self::General => "contrast opaque transparency accessibility",
            Self::Appearance => "theme dark light reduced motion animations",
            Self::Desktop => "desktop icons dock clock time",
            Self::Displays => "resolution refresh rate frame rate monitor screen",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Search,
    Clear,
    Page(Page),
    Value(Setting, Option<u8>),
}

pub(super) struct Layout {
    pub width: f32,
    height: f32,
    pub side: f32,
    search: Area,
    clear: Area,
    populated: bool,
    pub rows: usize,
    pub max_scroll: usize,
    nav: Vec<(Page, Area)>,
    card: Area,
    pub controls: Vec<(Target, Area)>,
}

fn theme_chip_width(card_width: f32) -> f32 {
    (card_width * 0.17).clamp(31.0, 58.0)
}

impl Layout {
    pub fn new(app: &App, config: Configure) -> Self {
        let width = config.width as f32;
        let height = config.height as f32;
        let side = (width * 0.34).clamp(128.0, 216.0).min(width * 0.5);
        let search = Area::new(10.0, 34.0, side - 20.0, 31.0);
        let clear = Area::new(side - 33.0, search.y, 23.0, search.h);
        let pages = app.pages();
        let mut nav = Vec::new();
        if pages.contains(&Page::Account) {
            nav.push((Page::Account, Area::new(9.0, 71.0, side - 16.0, 50.0)));
        }
        let pages: Vec<_> = pages
            .into_iter()
            .filter(|&page| page != Page::Account)
            .collect();
        let rows = ((height - 130.0) / 34.0).floor().max(0.0) as usize;
        let max_scroll = pages.len().saturating_sub(rows);
        let mut y = 130.0;
        for &page in pages.iter().skip(app.scroll.min(max_scroll)).take(rows) {
            nav.push((page, Area::new(9.0, y, side - 16.0, 32.0)));
            y += 34.0;
        }
        let inset = if width >= 600.0 { 26.0 } else { 14.0 };
        let x = side + inset;
        let w = width - x - inset;
        let h = match app.page {
            Page::Appearance => 135.0,
            Page::Account | Page::Displays => 165.0,
            Page::Desktop | Page::General => 114.0,
        };
        let card = Area::new(x, 63.0, w, h);
        let mut controls = Vec::new();
        if app.settings.available {
            let mut toggle = |setting, top, height| {
                controls.push((Target::Value(setting, None), Area::new(x, top, w, height)));
            };
            match app.page {
                Page::Appearance => {
                    toggle(Setting::ReducedMotion, 141.0, 57.0);
                    let chip = theme_chip_width(w);
                    let dark = x + w - 15.0 - chip;
                    let light = dark - chip - 10.0;
                    for (left, value) in [(light, 1), (dark, 0)] {
                        controls.push((
                            Target::Value(Setting::LightTheme, Some(value)),
                            Area::new(left, 74.0, chip, 54.0),
                        ));
                    }
                }
                Page::General => {
                    toggle(Setting::OpaquePanels, 63.0, 57.0);
                    toggle(Setting::HighContrast, 120.0, 57.0);
                }
                Page::Desktop => {
                    toggle(Setting::HideDesktopItems, 63.0, 57.0);
                    toggle(Setting::Clock24Hour, 120.0, 57.0);
                }
                Page::Displays => {
                    let button = (w * 0.22).clamp(38.0, 52.0);
                    let left = x + w - 15.0 - 3.0 * button;
                    for (index, value) in [0, 30, 60].into_iter().enumerate() {
                        controls.push((
                            Target::Value(Setting::FrameLimit, Some(value)),
                            Area::new(left + index as f32 * button, 190.0, button, 24.0),
                        ));
                    }
                }
                Page::Account => {}
            }
        }
        Self {
            width,
            height,
            side,
            search,
            clear,
            populated: !app.query.is_empty(),
            rows,
            max_scroll,
            nav,
            card,
            controls,
        }
    }

    pub fn titlebar(&self) -> Area {
        Area::new(0.0, 0.0, self.width, 33.0)
    }

    pub fn pane_region(&self) -> Region {
        let x = self.card.x as u16;
        let y = 46_u16.min(self.height as u16);
        Region {
            x,
            y,
            width: ((self.card.x + self.card.w).ceil().min(self.width) as u16).saturating_sub(x),
            height: (self.height.min(256.0) as u16).saturating_sub(y),
        }
    }

    pub fn setting_region(&self, setting: Setting) -> Option<Region> {
        let &(target, row) = self
            .controls
            .iter()
            .find(|(target, _)| matches!(target, Target::Value(item, _) if *item == setting))?;
        let (x, y, width, height) = match target {
            Target::Value(_, None) => (
                row.x + row.w - 56.0,
                row.y + (row.h - 23.0) * 0.5 - 1.0,
                41.0,
                25.0,
            ),
            Target::Value(Setting::FrameLimit, _) => (row.x, row.y, 3.0 * row.w, row.h),
            _ => return None,
        };
        Some(Region {
            x: x.floor() as u16,
            y: y.floor() as u16,
            width: ((x + width).ceil().min(self.width) - x.floor()).max(0.0) as u16,
            height: ((y + height).ceil().min(self.height) - y.floor()).max(0.0) as u16,
        })
    }

    pub fn switch(&self, app: &App, setting: Setting, region: Region) -> Option<Switch> {
        let (_, row) = self
            .controls
            .iter()
            .find(|&(target, _)| *target == Target::Value(setting, None))?;
        let palette = Palette::new(app.settings.get(Setting::LightTheme) != 0);
        let mut track = switch_track(*row);
        track.x -= f32::from(region.x);
        track.y -= f32::from(region.y);
        Some(Switch {
            track,
            card: palette.card,
            off: palette.off,
            on: palette.blue,
            position: switch_position(setting, app.settings.get(setting)),
        })
    }

    pub fn hover(&self, app: &App, point: (f32, f32)) -> Option<Target> {
        self.hit(point).filter(|target| {
            matches!(target, Target::Page(_))
                || Some(*target) == app.pressed
                || Some(*target) == app.focus
        })
    }

    pub fn hit(&self, point: (f32, f32)) -> Option<Target> {
        if self.search.contains(point) {
            return Some(if self.populated && self.clear.contains(point) {
                Target::Clear
            } else {
                Target::Search
            });
        }
        self.nav
            .iter()
            .map(|&(page, area)| (Target::Page(page), area))
            .chain(self.controls.iter().copied())
            .find_map(|(target, area)| area.contains(point).then_some(target))
    }
}

struct Palette {
    main: u32,
    side: u32,
    card: u32,
    field: u32,
    hover: u32,
    selected: u32,
    line: u32,
    text: u32,
    muted: u32,
    blue: u32,
    off: u32,
}

pub(super) struct Switch {
    track: Area,
    card: u32,
    off: u32,
    on: u32,
    pub position: f32,
}

impl Switch {
    pub fn paint(&self, pixels: Pixmap, fonts: &Fonts, position: f32) -> Pixmap {
        let mut canvas = Canvas::new(pixels, 1.0, fonts);
        let bounds = Area::new(
            0.0,
            0.0,
            canvas.pixels.width() as f32,
            canvas.pixels.height() as f32,
        );
        canvas.fill(bounds, 0.0, self.card);
        paint_switch(
            &mut canvas,
            self.track,
            self.off,
            self.on,
            position.clamp(0.0, 1.0),
        );
        canvas.pixels
    }
}

fn switch_track(row: Area) -> Area {
    Area::new(
        row.x + row.w - 55.0,
        row.y + (row.h - 23.0) * 0.5,
        39.0,
        23.0,
    )
}

fn switch_position(setting: Setting, value: u8) -> f32 {
    f32::from(u8::from(
        (value != 0) != (setting == Setting::HideDesktopItems),
    ))
}

fn paint_switch(canvas: &mut Canvas<'_>, track: Area, off: u32, on: u32, position: f32) {
    canvas.fill(track, 11.5, off);
    if position > 0.0 {
        canvas.fill_alpha(track, 11.5, on, (position * 255.0).round() as u8);
    }
    let knob = Area::new(track.x + 2.0 + 15.0 * position, track.y + 1.5, 20.0, 20.0);
    canvas.fill(knob, 10.0, 0xf9f9fa);
}

impl Palette {
    fn new(light: bool) -> Self {
        if light {
            Self {
                main: 0xf6f6f7,
                side: 0xeaeaec,
                card: 0xffffff,
                field: 0xdfdfe2,
                hover: 0xe8e8ec,
                selected: 0xd7d8dc,
                line: 0xe4e4e6,
                text: 0x232326,
                muted: 0x5c5c64,
                blue: 0x1261c9,
                off: 0xb7b7bf,
            }
        } else {
            Self {
                main: 0x171717,
                side: 0x141414,
                card: 0x1f1f1f,
                field: 0x242424,
                hover: 0x252525,
                selected: 0x2b2b2b,
                line: 0x292929,
                text: 0xeaeaea,
                muted: 0xa6a6a6,
                blue: 0x3287ff,
                off: 0x37373b,
            }
        }
    }
}

pub(super) fn paint(app: &App, fonts: &Fonts, layout: &Layout, pixels: Pixmap) -> Pixmap {
    let palette = Palette::new(app.settings.get(Setting::LightTheme) != 0);
    let (width, height) = (pixels.width(), pixels.height());
    let mut canvas = Canvas::new(pixels, 1.0, fonts);
    canvas.fill(
        Area::new(0.0, 0.0, layout.width, layout.height),
        0.0,
        palette.main,
    );
    canvas.fill(
        Area::new(0.0, 0.0, layout.side, layout.height),
        0.0,
        palette.side,
    );
    let hover = layout.hover(app, app.pointer);
    sidebar(&mut canvas, app, layout, &palette, hover);
    pane(&mut canvas, app, layout, &palette, hover);
    app.chrome.paint(canvas.pixels.data_mut(), width, height);
    canvas.pixels
}

fn sidebar(
    canvas: &mut Canvas<'_>,
    app: &App,
    layout: &Layout,
    palette: &Palette,
    hover: Option<Target>,
) {
    let search = layout.search;
    canvas.fill(search, 11.0, palette.field);
    if app.focus == Some(Target::Search) {
        canvas.outline_alpha(search, 11.0, palette.blue, 240);
    }
    symbols::search(canvas, search.x + 17.0, search.y + 15.0, palette.muted);
    let populated = !app.query.is_empty();
    canvas.text(
        Area::new(
            search.x + 32.0,
            search.y,
            search.w - if populated { 57.0 } else { 38.0 },
            search.h,
        ),
        if populated { &app.query } else { "Search" },
        12.0,
        if populated {
            palette.text
        } else {
            palette.muted
        },
        false,
        false,
    );
    if populated {
        let x = layout.clear.x + layout.clear.w * 0.5;
        let y = search.y + search.h * 0.5;
        canvas.stroke(&[(x - 3.0, y - 3.0), (x + 3.0, y + 3.0)], palette.muted);
        canvas.stroke(&[(x + 3.0, y - 3.0), (x - 3.0, y + 3.0)], palette.muted);
    }
    for &(page, bounds) in &layout.nav {
        let target = Some(Target::Page(page));
        if app.pressed == target && hover == target {
            canvas.fill(bounds, 8.0, palette.selected);
            canvas.fill_alpha(bounds, 8.0, palette.blue, 26);
        } else if app.page == page {
            canvas.fill(bounds, 8.0, palette.selected);
        } else if hover == target {
            canvas.fill(bounds, 8.0, palette.hover);
        }
        if app.focus == target && hover != target {
            canvas.outline_alpha(bounds, 8.0, palette.blue, 230);
        }
        if page == Page::Account {
            let avatar = Area::new(bounds.x + 10.0, bounds.y + 7.0, 36.0, 36.0);
            canvas.fill(avatar, 18.0, 0x354f60);
            canvas.outline_alpha(avatar, 18.0, 0xa3c3cf, 96);
            canvas.text(avatar, &app.account.initials(), 13.0, 0xf2f9fb, true, true);
            let w = bounds.w - 60.0;
            canvas.text(
                Area::new(bounds.x + 56.0, bounds.y + 9.0, w, 16.0),
                &app.account.name,
                12.0,
                palette.text,
                true,
                false,
            );
            canvas.text(
                Area::new(bounds.x + 56.0, bounds.y + 26.0, w, 15.0),
                "Local Account",
                10.0,
                palette.muted,
                false,
                false,
            );
        } else {
            symbols::badge(canvas, page, bounds.x + 7.0, bounds.y + 6.0);
            canvas.text(
                Area::new(bounds.x + 37.0, bounds.y, bounds.w - 42.0, bounds.h),
                page.title(),
                13.0,
                palette.text,
                false,
                false,
            );
        }
    }
    if layout.nav.is_empty() && populated {
        canvas.text(
            Area::new(15.0, 77.0, layout.side - 30.0, 21.0),
            "No matches",
            12.0,
            palette.muted,
            false,
            false,
        );
    }
}

fn pane(
    canvas: &mut Canvas<'_>,
    app: &App,
    layout: &Layout,
    palette: &Palette,
    hover: Option<Target>,
) {
    let card = layout.card;
    canvas.text(
        Area::new(
            card.x,
            19.0,
            layout.width - card.x - senin_ui::WINDOW_GUTTER,
            27.0,
        ),
        app.page.title(),
        18.0,
        palette.text,
        true,
        false,
    );
    canvas.fill(card, 12.0, palette.card);
    let row = |top, height| Area::new(card.x, card.y + top, card.w, height);
    match app.page {
        Page::Appearance => {
            let reserve = theme_chip_width(card.w) * 2.0 + 26.0;
            label(
                canvas,
                palette,
                row(0.0, 78.0),
                reserve,
                "Appearance",
                "Choose a light or dark theme.",
            );
            divider(canvas, palette, row(78.0, 0.0));
            label(
                canvas,
                palette,
                row(78.0, 57.0),
                55.0,
                "Reduced Motion",
                "Minimize animations across the desktop.",
            );
        }
        Page::General => {
            label(
                canvas,
                palette,
                row(0.0, 57.0),
                55.0,
                "Opaque Panels",
                "Use solid panel backgrounds.",
            );
            divider(canvas, palette, row(57.0, 0.0));
            label(
                canvas,
                palette,
                row(57.0, 57.0),
                55.0,
                "Increase Contrast",
                "Strengthen panel borders and text.",
            );
        }
        Page::Desktop => {
            label(
                canvas,
                palette,
                row(0.0, 57.0),
                55.0,
                "Show Desktop Items",
                "Show files and folders on the desktop.",
            );
            divider(canvas, palette, row(57.0, 0.0));
            label(
                canvas,
                palette,
                row(57.0, 57.0),
                55.0,
                "24-Hour Clock",
                "Show 24-hour time in the dock.",
            );
        }
        Page::Displays => {
            let resolution = if app.settings.width == 0 {
                "Unavailable".to_owned()
            } else {
                format!("{} × {}", app.settings.width, app.settings.height)
            };
            let refresh = if app.settings.refresh_hz == 0 {
                "Unavailable".to_owned()
            } else {
                format!("{} Hz", app.settings.refresh_hz)
            };
            label(
                canvas,
                palette,
                row(0.0, 52.0),
                0.0,
                "Desktop Resolution",
                &resolution,
            );
            divider(canvas, palette, row(52.0, 0.0));
            label(
                canvas,
                palette,
                row(52.0, 52.0),
                0.0,
                "Display Refresh Rate",
                &refresh,
            );
            divider(canvas, palette, row(104.0, 0.0));
            label(
                canvas,
                palette,
                row(100.0, 33.0),
                0.0,
                "Frame Rate Limit",
                "",
            );
        }
        Page::Account => {
            label(
                canvas,
                palette,
                row(0.0, 55.0),
                0.0,
                "Full Name",
                &app.account.name,
            );
            divider(canvas, palette, row(55.0, 0.0));
            label(
                canvas,
                palette,
                row(55.0, 55.0),
                0.0,
                "Username",
                &app.account.login,
            );
            divider(canvas, palette, row(110.0, 0.0));
            label(
                canvas,
                palette,
                row(110.0, 55.0),
                0.0,
                "Home Folder",
                &app.account.home,
            );
        }
    }
    for &(target, bounds) in &layout.controls {
        let Target::Value(setting, value) = target else {
            continue;
        };
        let current = app.settings.get(setting);
        let focused = app.focus == Some(target) && hover != Some(target);
        let pressed = app.pressed == Some(target) && hover == Some(target);
        match (setting, value) {
            (Setting::LightTheme, Some(value)) => {
                let preview = Area::new(bounds.x, bounds.y, bounds.w, 36.0);
                canvas.fill(preview, 9.0, if value == 1 { 0xeeeeef } else { 0x1a1b1d });
                if current == value || focused {
                    canvas.outline_alpha(
                        Area::new(
                            preview.x - 1.0,
                            preview.y - 1.0,
                            preview.w + 2.0,
                            preview.h + 2.0,
                        ),
                        10.0,
                        palette.blue,
                        255,
                    );
                } else if pressed {
                    canvas.outline_alpha(preview, 9.0, palette.blue, 190);
                } else {
                    canvas.outline_alpha(preview, 9.0, palette.line, 220);
                }
                canvas.text(
                    Area::new(bounds.x, bounds.y + 39.0, bounds.w, 15.0),
                    if value == 1 { "Light" } else { "Dark" },
                    10.0,
                    palette.text,
                    true,
                    true,
                );
            }
            (Setting::FrameLimit, Some(value)) => {
                let selected = current == value;
                let button = Area::new(bounds.x + 1.0, bounds.y, bounds.w - 2.0, bounds.h);
                canvas.fill(
                    button,
                    6.0,
                    if selected {
                        palette.blue
                    } else {
                        palette.field
                    },
                );
                if focused || pressed {
                    canvas.outline_alpha(button, 6.0, palette.text, 220);
                }
                let label = match value {
                    0 => "Auto",
                    30 => "30 fps",
                    _ => "60 fps",
                };
                canvas.text(
                    button,
                    label,
                    10.5,
                    if selected { 0xffffff } else { palette.text },
                    true,
                    true,
                );
            }
            (_, None) => {
                let track = switch_track(bounds);
                paint_switch(
                    canvas,
                    track,
                    palette.off,
                    palette.blue,
                    switch_position(setting, current),
                );
                if focused || pressed {
                    canvas.outline_alpha(track, 11.5, palette.text, 230);
                }
            }
            _ => {}
        }
    }
    let status = if !app.settings.available {
        Some("Session settings are unavailable.")
    } else if app.settings.save_error {
        Some("Settings could not be saved.")
    } else {
        None
    };
    if let Some(status) = status {
        canvas.text(
            Area::new(card.x, card.y + card.h + 8.0, card.w, 19.0),
            status,
            11.0,
            palette.muted,
            false,
            false,
        );
    }
}

fn label(
    canvas: &mut Canvas<'_>,
    palette: &Palette,
    row: Area,
    reserve: f32,
    title: &str,
    detail: &str,
) {
    let width = (row.w - 30.0 - reserve).max(0.0);
    let y = row.y + (row.h - if detail.is_empty() { 16.0 } else { 32.0 }) * 0.5;
    canvas.text(
        Area::new(row.x + 15.0, y, width, 16.0),
        title,
        if row.w < 260.0 { 12.0 } else { 13.0 },
        palette.text,
        true,
        false,
    );
    if !detail.is_empty() {
        canvas.text(
            Area::new(row.x + 15.0, y + 16.0, width, 15.0),
            detail,
            11.0,
            palette.muted,
            false,
            false,
        );
    }
}

fn divider(canvas: &mut Canvas<'_>, palette: &Palette, row: Area) {
    canvas.fill(
        Area::new(row.x + 1.0, row.y, row.w - 2.0, 1.0),
        0.0,
        palette.line,
    );
}
