mod network;
mod peripherals;
pub(super) use peripherals::peripheral_label;
mod panel;
mod sound;
mod symbols;
mod updates;
mod wallpaper;

use senin_display::{Configure, DisplayAction as Mode, Region, Setting};
use senin_ui::{Area, Canvas, Fonts};
use tiny_skia::Pixmap;

use crate::{select::Choice, App};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Account,
    General,
    Updates,
    Appearance,
    Displays,
    Input,
    Shortcuts,
    Sound,
    Network,
    Bluetooth,
    Printers,
    Defaults,
    Storage,
    Region,
    Users,
}

impl Page {
    const WALLPAPER_OFFSET: usize = 176;

    pub fn search_scroll(self, query: &str) -> usize {
        let query = query.trim().to_lowercase();
        if self != Self::Appearance || query.is_empty() {
            return 0;
        }
        if "wallpaper background pictures photos images downloads fundal clock depth font"
            .contains(&query)
        {
            Self::WALLPAPER_OFFSET
        } else if "transparency reduce motion reduced motion animations".contains(&query) {
            // Layout clamps to the last row for the current window size.
            usize::MAX
        } else {
            0
        }
    }

    pub const ALL: [Self; 15] = [
        Self::General,
        Self::Appearance,
        Self::Displays,
        Self::Input,
        Self::Network,
        Self::Bluetooth,
        Self::Sound,
        Self::Region,
        Self::Users,
        Self::Shortcuts,
        Self::Account,
        Self::Printers,
        Self::Defaults,
        Self::Storage,
        Self::Updates,
    ];

    pub fn service(self) -> bool {
        matches!(
            self,
            Self::Bluetooth | Self::Printers | Self::Defaults | Self::Storage | Self::Users
        )
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::General => "General",
            Self::Updates => "Updates",
            Self::Appearance => "Appearance",
            Self::Displays => "Displays",
            Self::Input => "Keyboard & Mouse",
            Self::Shortcuts => "Keyboard Shortcuts",
            Self::Sound => "Sound",
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth",
            Self::Printers => "Printers",
            Self::Defaults => "Default Apps",
            Self::Storage => "Removable Drives",
            Self::Region => "Region & Time",
            Self::Users => "Users",
        }
    }

    pub fn keywords(self) -> &'static str {
        match self {
            Self::Updates => "system updates senin desktop operating system os packages security apt drivers graphics firmware nvidia intel amd rollback roll back",
            Self::Account => "profile user username local account home",
            Self::General => "desktop icons taskbar clock time 24 hour accessibility large text font size screen reader speech voice lock sleep suspend idle inactivity",
            Self::Appearance => "theme dark light transparency reduce motion reduced motion animations accent color spacing layout text size wallpaper background pictures photos images downloads fundal clock depth font",
            Self::Network => "network settings internet wi-fi wifi ethernet lan wired wireless connection adapter ip address dns gateway dhcp subnet ipv4 ipv6 mtu mac autoconnect",
            Self::Sound=>"sound speaker volume audio microphone mute output input headphones speakers mixer playback recording",Self::Bluetooth=>"bluetooth pair scan wireless headphones mouse",
            Self::Printers=>"print printer cups default queue",
            Self::Defaults=>"default browser email applications pdf",
            Self::Storage=>"storage usb mount unmount eject removable drives",
            Self::Region => "regional formats date clock time 24 hour calendar romania iso",
            Self::Users => "users password add reset change local accounts",
            Self::Shortcuts=>"hotkey shortcuts keyboard center notification zoom magnifier quick",
            Self::Input=>"peripherals devices keyboard mouse rgb lighting dpi brightness game mode polling rate sensor corsair razer logitech pulsar input layout language typing mouse speed pointer natural scrolling touchpad tap click",
            Self::Displays => "resolution refresh rate scale scaling zoom monitor screen",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Wallpaper(crate::wallpaper::Action),
    Peripheral(crate::peripherals::Action),
    Network(crate::network::Action),
    Update(crate::updates::Action),
    Search,
    Clear,
    Page(Page),
    Value(Setting, Option<u8>),
    Display(Mode),
    Select(Choice),
    Volume(senin_audio::Id),
    Mute(senin_audio::Id),
    Service(Option<usize>),
    Choose(usize),
    Next(bool),
}

pub(super) struct Layout {
    pub width: f32,
    pub height: f32,
    pub side: f32,
    search: Area,
    clear: Area,
    populated: bool,
    pub rows: usize,
    pub max_scroll: usize,
    pub pane_scroll: usize,
    pub pane_max: usize,
    nav: Vec<(Page, Area)>,
    card: Area,
    panel: panel::Panel,
    updates: updates::Panel,
    pub controls: Vec<(Target, Area)>,
}

fn theme_chip_width(card_width: f32) -> f32 {
    ((card_width - 20.) / 2.).clamp(31., 128.)
}

fn input_rows(
    input: senin_display::InputSettings,
) -> &'static [(Setting, &'static str, &'static str)] {
    const ROWS: &[(Setting, &str, &str)] = &[
        (Setting::Layout, "Keyboard layout", ""),
        (Setting::PointerSpeed, "Pointer speed", ""),
        (
            Setting::NaturalScroll,
            "Natural scrolling",
            "Move content with the scroll gesture.",
        ),
        (
            Setting::TapToClick,
            "Tap to click",
            "Tap the touchpad to click.",
        ),
    ];
    if input.supports(Setting::TapToClick) {
        ROWS
    } else {
        &ROWS[..3]
    }
}

impl Layout {
    pub fn scroll_pane(&self, delta: isize) -> usize {
        self.pane_scroll
            .saturating_add_signed(delta)
            .min(self.pane_max)
    }

    pub fn reveal_control(&self, target: Target) -> usize {
        let Some((_, area)) = self.controls.iter().find(|(t, _)| *t == target) else {
            return self.pane_scroll;
        };
        let delta = (area.y - 50.).min(0.) + (area.y + area.h + 10. - self.height).max(0.);
        self.scroll_pane(delta.ceil() as isize)
    }

    pub fn service_start(&self) -> usize {
        self.panel.start
    }

    pub fn new(app: &App, config: Configure) -> Self {
        let width = config.width as f32;
        let height = config.height as f32;
        let extra = ((width - 900.) / 10.).clamp(0., 30.).floor();
        let side = (width * 0.34).clamp(128., 194. + extra).min(width * 0.5);
        let search = Area::new(12., 48., side - 24., 30.);
        let clear = Area::new(side - 33.0, search.y, 23.0, search.h);
        let pages = app.pages();
        let mut nav = Vec::new();
        let mut y = search.y + search.h + 8.;
        let available = (height - y - 6.).max(0.);
        let pitch = if app.settings.get(Setting::Compact) != 0 {
            27.
        } else {
            (available / Page::ALL.len() as f32).floor().clamp(27., 30.)
        };
        let rows = (available / pitch).floor() as usize;
        let max_scroll = pages.len().saturating_sub(rows);
        for &page in pages.iter().skip(app.scroll.min(max_scroll)).take(rows) {
            nav.push((page, Area::new(8., y, side - 16., pitch - 2.)));
            y += pitch;
        }
        let inset = if width >= 600.0 { 18.0 } else { 12.0 };
        let available = width - side - 1. - 2. * inset;
        let w = available.min(680.);
        let x = side + 1. + inset + ((available - w) * 0.5).floor();
        let input = app.settings.input.unwrap_or_default();
        let count = if input.supports(Setting::TapToClick) {
            5
        } else {
            4
        };
        let rows_in_card = if app.page == Page::Region { 2 } else { count };
        let row_height = ((height - 115.) / rows_in_card as f32).clamp(38., 56.);
        let panel = panel::Panel::new(app, w, height);
        let h = match app.page {
            Page::Network => network::height(app, w),
            Page::Sound => sound::height(app),
            Page::Bluetooth | Page::Printers | Page::Defaults | Page::Storage | Page::Users => {
                panel.height()
            }
            Page::Region => 2. * row_height,
            Page::Shortcuts => 4. * row_height,
            Page::Input => {
                peripherals::height(app, w)
                    + if app.peripherals.panel.detail {
                        0.
                    } else {
                        input_rows(input).len() as f32 * 48.
                    }
            }
            Page::Appearance => {
                wallpaper::Panel::new(x, Page::WALLPAPER_OFFSET as f32, w, app.wallpaper.advanced)
                    .bottom
                    + 269.
            }
            Page::Account => 186.,
            Page::Displays if app.settings.display.seconds > 0 => 217.0,
            Page::Displays => 156.0,
            Page::Updates => height - 60.,
            Page::General if app.settings.idle.is_some() => 438.,
            Page::General => 276.,
        };
        let mut controls = Vec::new();
        let updates = updates::Panel::new(app, Area::new(x, 50., w, height - 60.), &mut controls);
        let pane_max = match app.page {
            Page::General => (82. + h + 7. - height).max(0.) as usize,
            Page::Appearance | Page::Sound | Page::Network | Page::Input => {
                (51. + h + 12. - height).ceil().max(0.) as usize
            }
            _ => updates.max_scroll,
        };
        let pane_scroll = if app.page == Page::Updates {
            updates.start
        } else {
            app.pane_scroll.min(pane_max)
        };
        let card = Area::new(
            x,
            if matches!(
                app.page,
                Page::Appearance | Page::Sound | Page::Network | Page::Input
            ) {
                51. - pane_scroll as f32
            } else {
                82. - pane_scroll as f32
            },
            w,
            h,
        );
        let select = |choice: Choice, top: f32, height: f32| {
            let width = (w * 0.49).min(188.);
            (
                Target::Select(choice),
                Area::new(
                    x + w - width - 12.,
                    card.y + top + (height - 32.) * 0.5,
                    width,
                    32.,
                ),
            )
        };
        if app.settings.available {
            let mut toggle = |setting, top, height| {
                controls.push((Target::Value(setting, None), Area::new(x, top, w, height)));
            };
            match app.page {
                Page::Network => network::controls(app, card, &mut controls),
                Page::Sound => sound::controls(app, card, &mut controls),
                Page::Bluetooth | Page::Printers | Page::Defaults | Page::Storage | Page::Users => {
                    panel.controls(app, card, &mut controls);
                }
                Page::Region => {
                    toggle(Setting::Clock24Hour, card.y, row_height);
                    controls.push(select(Choice::Region, row_height, row_height));
                }
                Page::Shortcuts => {
                    for (i, (key, _, _)) in Setting::SHORTCUTS.into_iter().enumerate() {
                        controls.push(select(
                            Choice::Input(key),
                            i as f32 * row_height,
                            row_height,
                        ));
                    }
                }
                Page::Input => {
                    peripherals::controls(app, card, &mut controls);
                    if !app.peripherals.panel.detail {
                        let offset = peripherals::height(app, w);
                        let row_height = 48.;
                        for (i, &(key, ..)) in input_rows(input).iter().enumerate() {
                            if !input.supports(key) {
                                continue;
                            }
                            let y = card.y + offset + i as f32 * row_height;
                            if matches!(key, Setting::Layout | Setting::PointerSpeed) {
                                controls.push(select(
                                    Choice::Input(key),
                                    offset + i as f32 * row_height,
                                    row_height,
                                ));
                            } else {
                                controls.push((
                                    Target::Value(key, None),
                                    Area::new(x, y, w, row_height),
                                ));
                            }
                        }
                    }
                }
                Page::Appearance => {
                    let chip = theme_chip_width(w);
                    for (left, value) in [(x + 1., 1), (x + chip + 19., 0)] {
                        controls.push((
                            Target::Value(Setting::LightTheme, Some(value)),
                            Area::new(left, card.y + 33., chip, 94.),
                        ));
                    }
                    let spacing = (w / 9.).clamp(16., 29.);
                    for value in 0..6 {
                        let left = x + w + 5. - spacing * f32::from(6 - value);
                        controls.push((
                            Target::Value(Setting::Accent, Some(value)),
                            Area::new(left, card.y + 134., spacing, 28.),
                        ));
                    }
                    let gallery = wallpaper::Panel::new(
                        x,
                        card.y + Page::WALLPAPER_OFFSET as f32,
                        w,
                        app.wallpaper.advanced,
                    );
                    gallery.controls(app, &mut controls);
                    let top = gallery.bottom + 24.;
                    for (key, values, y, width) in [
                        (Setting::Compact, &[1, 0][..], 44., 159.),
                        (Setting::LargeText, &[2, 0, 1][..], 89., 168_f32),
                    ] {
                        let width = width.min(w * 0.66);
                        let step = (width - 8.) / values.len() as f32;
                        for (i, &value) in values.iter().enumerate() {
                            controls.push((
                                Target::Value(key, Some(value)),
                                Area::new(
                                    x + w - width + 4. + i as f32 * step,
                                    top + y - 12.5,
                                    step,
                                    25.,
                                ),
                            ));
                        }
                    }
                    for (key, y) in [
                        (Setting::OpaquePanels, 157.),
                        (Setting::ReducedMotion, 201.),
                    ] {
                        controls.push((Target::Value(key, None), Area::new(x, top + y, w, 44.)));
                    }
                }
                Page::General => {
                    toggle(Setting::HideDesktopItems, card.y, 57.);
                    toggle(Setting::Clock24Hour, card.y + 57., 57.);
                    toggle(Setting::LargeText, card.y + 162., 57.);
                    toggle(Setting::ScreenReader, card.y + 219., 57.);
                    if app.settings.idle.is_some() {
                        controls.push(select(Choice::Input(Setting::LockMinutes), 324., 57.));
                        controls.push(select(Choice::Input(Setting::SleepMinutes), 381., 57.));
                    }
                }
                Page::Displays => {
                    let display = app.settings.display;
                    if display.seconds > 0 {
                        for (idx, action) in [Mode::Revert, Mode::Keep].into_iter().enumerate() {
                            let bw = ((w - 36.0) / 2.0).min(88.0);
                            controls.push((
                                Target::Display(action),
                                Area::new(
                                    x + w - 15.0 - 2.0 * bw - 6.0 + idx as f32 * (bw + 6.0),
                                    card.y + 180.,
                                    bw,
                                    28.0,
                                ),
                            ));
                        }
                    } else {
                        for (enabled, top, choice) in [
                            (display.resolution, 0., Choice::Resolution),
                            (display.refresh, 52., Choice::Rate),
                            (display.scale > 0, 104., Choice::Scale),
                        ] {
                            if enabled {
                                controls.push(select(choice, top, 52.));
                            }
                        }
                    }
                }
                Page::Account | Page::Updates => {}
            }
        }
        if app.page != Page::Appearance {
            for (target, area) in &mut controls {
                if matches!(target, Target::Value(_, None)) {
                    area.w -= 14.;
                }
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
            pane_scroll,
            pane_max,
            nav,
            card,
            panel,
            updates,
            controls,
        }
    }

    pub fn titlebar(&self) -> Area {
        Area::new(0.0, 0.0, self.width, senin_ui::HEADER_HEIGHT)
    }

    pub fn pane_region(&self) -> Region {
        let x = self.card.x as u16;
        let y = 46_u16.min(self.height as u16);
        Region {
            x,
            y,
            width: ((self.card.x + self.card.w).ceil().min(self.width) as u16).saturating_sub(x),
            height: (self.height as u16).saturating_sub(y),
        }
    }

    pub fn setting_region(&self, setting: Setting) -> Option<Region> {
        let &(target, row) = self
            .controls
            .iter()
            .find(|(target, _)| matches!(target, Target::Value(item, _) if *item == setting))?;
        let (x, y, width, height) = match target {
            Target::Value(_, None) => (
                row.x + row.w - 39.0,
                row.y + (row.h - 23.0) * 0.5 - 1.0,
                41.0,
                25.0,
            ),
            _ => return None,
        };
        if y < senin_ui::HEADER_HEIGHT || y + height > self.height {
            return None;
        }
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
        let palette = Palette::new(app.settings);
        let mut track = switch_track(*row);
        track.x -= f32::from(region.x);
        track.y -= f32::from(region.y);
        Some(Switch {
            track,
            card: if app.page == Page::Appearance {
                palette.main
            } else {
                palette.card
            },
            palette,
            position: switch_position(setting, app.settings.get(setting)),
        })
    }

    pub fn hover(&self, app: &App, point: (f32, f32)) -> Option<Target> {
        self.hit(point).filter(|target| {
            matches!(
                target,
                Target::Page(_)
                    | Target::Service(_)
                    | Target::Update(_)
                    | Target::Wallpaper(_)
                    | Target::Choose(_)
                    | Target::Next(_)
                    | Target::Display(_)
                    | Target::Peripheral(_)
                    | Target::Network(_)
                    | Target::Mute(_)
                    | Target::Volume(_)
                    | Target::Select(_)
            ) || Some(*target) == app.pressed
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
            .find_map(|(target, area)| {
                (area.contains(point) && (self.pane_max == 0 || point.1 >= senin_ui::HEADER_HEIGHT))
                    .then_some(target)
            })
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
}

pub(super) struct Switch {
    track: Area,
    card: u32,
    palette: Palette,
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
            &self.palette,
            position.clamp(0.0, 1.0),
        );
        canvas.pixels
    }
}

#[test]
fn transparency_search_reveals_both_effects_in_display_order() {
    let mut app = App::new();
    app.page = Page::Appearance;
    app.settings.available = true;
    app.query = "Transparency".into();
    assert!(app.pages().contains(&Page::Appearance));
    app.pane_scroll = app.page.search_scroll(&app.query);
    let layout = Layout::new(
        &app,
        Configure {
            width: 376,
            height: 285,
            serial: 1,
        },
    );
    let effects = &layout.controls[layout.controls.len() - 2..];
    assert!(effects[0].1.y < effects[1].1.y);
    for ((target, area), key) in effects
        .iter()
        .zip([Setting::OpaquePanels, Setting::ReducedMotion])
    {
        assert!(*target == Target::Value(key, None));
        assert!(area.y + area.h <= layout.height);
        assert!(layout.hit((area.x + 10., area.y + 10.)) == Some(*target));
    }
}

#[test]
fn general_keeps_desktop_accessibility_and_power_controls_reachable() {
    let mut app = App::new();
    app.page = Page::General;
    app.settings.available = true;
    app.settings.idle = Some([5, 15]);
    for query in ["desktop icons", "taskbar", "clock"] {
        app.query = query.into();
        assert!(app.pages().contains(&Page::General));
    }
    app.query.clear();
    let config = Configure {
        width: 376,
        height: 285,
        serial: 1,
    };
    let layout = Layout::new(&app, config);
    assert_eq!(layout.controls.len(), 6);
    for (i, key) in [
        Setting::HideDesktopItems,
        Setting::Clock24Hour,
        Setting::LargeText,
        Setting::ScreenReader,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(layout.controls[i].0 == Target::Value(key, None));
    }
    let last = Target::Select(Choice::Input(Setting::SleepMinutes));
    app.focus = Some(last);
    app.reveal_focused(&layout);
    let scrolled = Layout::new(&app, config);
    let (_, b) = scrolled.controls.last().unwrap();
    assert!(b.y + b.h <= scrolled.height);
    assert!(scrolled.hit((b.x + 10., b.y + 10.)) == Some(last));
}

#[test]
fn sidebar_fits_default_window_and_scrolls_in_short_windows() {
    let mut app = App::new();
    for height in [527, 360] {
        let config = Configure {
            width: 707,
            height,
            serial: 1,
        };
        let layout = Layout::new(&app, config);
        assert_eq!(layout.max_scroll == 0, height == 527);
        app.scroll = layout.max_scroll;
        let last = Layout::new(&app, config);
        let (page, bounds) = last.nav.last().unwrap();
        assert!(Some(page) == Page::ALL.last());
        assert!(bounds.y + bounds.h <= height as f32);
    }
}

fn switch_track(row: Area) -> Area {
    Area::new(row.x + row.w - 34.0, row.y + (row.h - 19.) * 0.5, 34., 19.)
}

fn switch_position(setting: Setting, value: u8) -> f32 {
    f32::from(u8::from(
        (value != 0) != (matches!(setting, Setting::HideDesktopItems | Setting::DisableShadows)),
    ))
}

fn paint_switch(canvas: &mut Canvas<'_>, track: Area, palette: &Palette, position: f32) {
    canvas.fill(track, 10., palette.main);
    canvas.fill_alpha(track, 10., palette.blue, (position * 255.).round() as u8);
    let active = position > 0.5;
    canvas.outline_alpha(
        track,
        10.,
        if active { palette.blue } else { palette.muted },
        255,
    );
    let knob = Area::new(track.x + 3. + 15. * position, track.y + 3., 13., 13.);
    canvas.fill(knob, 6.5, if active { palette.main } else { palette.muted });
}

#[test]
fn switch_thumb_contrasts_with_the_track_in_both_themes() {
    let fonts = Fonts::load().unwrap();
    let mut settings = senin_display::Settings::default();
    for light in [0, 1] {
        settings.set(Setting::LightTheme, light);
        for accent in 0..6 {
            settings.set(Setting::Accent, accent);
            let palette = Palette::new(settings);
            let mut canvas = Canvas::new(Pixmap::new(34, 19).unwrap(), 1., &fonts);
            let track = Area::new(0., 0., 34., 19.);
            for (position, knob, fill) in [(0., 9, 24), (1., 24, 9)] {
                paint_switch(&mut canvas, track, &palette, position);
                let luma = |x| {
                    let p = canvas.pixels.pixel(x, 9).unwrap();
                    (3 * i32::from(p.red()) + 6 * i32::from(p.green()) + i32::from(p.blue())) / 10
                };
                assert!((luma(knob) - luma(fill)).abs() > 100);
            }
        }
    }
}

impl Palette {
    fn new(settings: senin_display::Settings) -> Self {
        let light = settings.get(Setting::LightTheme) != 0;
        let blue = senin_ui::accents(light)[settings.get(Setting::Accent) as usize];
        if light {
            Self {
                main: 0xf6f6f7,
                side: 0xeaeaec,
                card: 0xffffff,
                field: 0xfafafb,
                hover: 0xe8e8ec,
                selected: 0xd7d8dc,
                line: 0xd1d2d6,
                text: 0x232326,
                muted: 0x50515a,
                blue,
            }
        } else {
            Self {
                main: senin_ui::BG,
                side: senin_ui::SIDE,
                card: senin_ui::BAR,
                field: senin_ui::WELL,
                hover: senin_ui::HOVER,
                selected: senin_ui::SELECT,
                line: 0x404145,
                text: 0xeaeaea,
                muted: senin_ui::MUTED,
                blue,
            }
        }
    }
}

pub(super) fn paint(app: &App, fonts: &Fonts, layout: &Layout, pixels: Pixmap) -> Pixmap {
    let palette = Palette::new(app.settings);
    let (width, height) = (pixels.width(), pixels.height());
    let mut canvas = Canvas::new(pixels, 1.0, fonts);
    canvas.set_text_size(app.settings.get(Setting::LargeText));
    canvas.fill(
        Area::new(0.0, 0.0, layout.width, layout.height),
        0.0,
        palette.main,
    );
    canvas.fill(
        Area::new(0., 0., layout.side, layout.height),
        0.,
        palette.side,
    );
    canvas.fill(
        Area::new(layout.side, 0., 1., layout.height),
        0.,
        palette.line,
    );
    canvas.text(
        Area::new(45., 0., layout.side - 48., senin_ui::HEADER_HEIGHT),
        "Settings",
        14.,
        palette.text,
        true,
        false,
    );
    let hover = layout.hover(app, app.pointer);
    sidebar(&mut canvas, app, layout, &palette, hover);
    pane(&mut canvas, app, layout, &palette, hover);
    if layout.pane_max > 0 {
        let h = layout.height - 60.;
        let thumb = (h * h / (h + layout.pane_max as f32)).max(24.);
        let y = 50. + (h - thumb) * layout.pane_scroll as f32 / layout.pane_max as f32;
        canvas.fill_alpha(
            Area::new(layout.width - 8., y, 4., thumb),
            2.,
            palette.muted,
            140,
        );
        // Keep scrolled content below the window title and controls.
        canvas.fill(
            Area::new(
                layout.side + 1.,
                0.,
                layout.width - layout.side - 1.,
                senin_ui::HEADER_HEIGHT,
            ),
            0.,
            palette.main,
        );
    }
    canvas.text(
        Area::new(
            layout.card.x,
            8.5,
            layout.width - layout.card.x - senin_ui::WINDOW_GUTTER,
            27.0,
        ),
        app.page.title(),
        16.5,
        palette.text,
        true,
        false,
    );
    if app.page == Page::Input {
        let state = &app.peripherals;
        let text = if state.panel.message == "Applied" || layout.pane_scroll > 0 {
            &state.panel.message
        } else {
            ""
        };
        let room = layout.card.w - 306.;
        if room > 64. {
            canvas.text(
                Area::new(layout.card.x + 192., 9., room, 27.),
                text,
                11.,
                palette.muted,
                false,
                false,
            );
        }
    }
    app.chrome.paint(
        canvas.pixels.data_mut(),
        width,
        height,
        senin_ui::Mark::Settings,
        app.settings.get(senin_display::Setting::LightTheme) != 0,
    );
    // The shared text field and menu resolve colors through Canvas. The rest
    // of Settings already draws with the resolved palette.
    canvas.appearance(app.settings);
    paint_search(&mut canvas, app, layout, &palette);
    if let Some(menu) = &app.menu {
        menu.view.paint(&mut canvas, menu.bounds);
    }
    canvas.pixels
}

fn paint_search(canvas: &mut Canvas<'_>, app: &App, layout: &Layout, palette: &Palette) {
    let search = layout.search;
    canvas.fill(search, 11., palette.field);
    canvas.outline_alpha(search, 11., palette.text, 20);
    if app.focus == Some(Target::Search) {
        canvas.outline_alpha(search, 11.0, palette.blue, 240);
    }
    symbols::search(canvas, search.x + 17.0, search.y + 15.0, palette.muted);
    let populated = !app.query.is_empty();
    app.query_input.paint(
        canvas,
        Area::new(
            search.x + 32.,
            search.y,
            search.w - if populated { 57. } else { 38. },
            search.h,
        ),
        &app.query,
        "Search settings",
        12.,
        app.focus == Some(Target::Search),
    );
    if populated {
        let x = layout.clear.x + layout.clear.w * 0.5;
        let y = search.y + search.h * 0.5;
        canvas.stroke(&[(x - 3.0, y - 3.0), (x + 3.0, y + 3.0)], palette.muted);
        canvas.stroke(&[(x + 3.0, y - 3.0), (x - 3.0, y + 3.0)], palette.muted);
    }
}

fn sidebar(
    canvas: &mut Canvas<'_>,
    app: &App,
    layout: &Layout,
    palette: &Palette,
    hover: Option<Target>,
) {
    for &(page, bounds) in &layout.nav {
        let target = Some(Target::Page(page));
        if app.pressed == target && hover == target {
            canvas.fill(bounds, 8.0, palette.selected);
            canvas.fill_alpha(bounds, 8.0, palette.blue, 26);
        } else if app.page == page {
            canvas.fill(bounds, 8.0, palette.selected);
        } else if hover == target || app.focus == target {
            canvas.fill(bounds, 8.0, palette.hover);
        }
        let icon = match page {
            Page::General => "sliders",
            Page::Updates => "updates",
            Page::Appearance => "look",
            Page::Displays => "desk",
            Page::Input | Page::Shortcuts => "keys",
            Page::Network => "globe",
            Page::Sound => "vol",
            Page::Bluetooth => "blue",
            Page::Region => "time",
            Page::Users | Page::Account => "user",
            Page::Storage => "disk",
            Page::Printers => "print",
            Page::Defaults => "apps",
        };
        let on = page == app.page;
        let color = if on { palette.blue } else { palette.muted };
        let cy = bounds.y + bounds.h / 2.;
        canvas.icon(bounds.x + 16., cy, 16., icon, color);
        canvas.text(
            Area::new(bounds.x + 33., bounds.y, bounds.w - 35., bounds.h),
            page.title(),
            12.5,
            if on { palette.blue } else { palette.text },
            on,
            false,
        );
    }
    if layout.nav.is_empty() && layout.populated {
        canvas.text(
            Area::new(15.0, 88.0, layout.side - 30.0, 21.0),
            "No matches",
            12.0,
            palette.muted,
            false,
            false,
        );
    }
}

fn section_heading(canvas: &mut Canvas, palette: &Palette, area: Area, heading: &str) {
    let inset = canvas.label_width(heading, 12.5) + 18.;
    canvas.text(area, heading, 12.5, palette.text, true, false);
    if area.w > inset {
        canvas.fill(
            Area::new(area.x + inset, area.y + area.h * 0.5, area.w - inset, 1.),
            0.,
            palette.line,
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
    if app.page == Page::Updates {
        layout.updates.paint(canvas, app, layout, palette, hover);
        return;
    }
    if !matches!(
        app.page,
        Page::Appearance | Page::General | Page::Sound | Page::Network | Page::Input
    ) {
        let heading = match app.page {
            Page::General => unreachable!(),
            Page::Updates => unreachable!(),
            Page::Displays => "Screen",
            Page::Shortcuts => "System shortcuts",
            Page::Account => "Local profile",
            Page::Region => "Date and time",
            Page::Sound | Page::Network | Page::Input => unreachable!(),
            Page::Bluetooth => "Wireless devices",
            Page::Printers => "Print queues",
            Page::Storage => "Connected drives",
            Page::Users => "Local accounts",
            Page::Defaults => "File and link handlers",
            Page::Appearance => unreachable!(),
        };
        section_heading(
            canvas,
            palette,
            Area::new(card.x, 50., card.w, 24.),
            heading,
        );
        if !app.page.service() {
            canvas.fill(card, 14., palette.card);
            canvas.outline_alpha(card, 14., palette.text, 18);
        }
    }
    let row = |top, height| Area::new(card.x, card.y + top, card.w, height);
    match app.page {
        Page::Appearance => {
            let gallery = wallpaper::Panel::new(
                card.x,
                card.y + Page::WALLPAPER_OFFSET as f32,
                card.w,
                app.wallpaper.advanced,
            );
            gallery.paint(canvas, app, layout, palette, hover);
            let top = gallery.bottom + 24.;
            for (heading, y) in [
                ("Theme", card.y + 12.),
                ("Layout", top),
                ("Effects", top + 135.),
            ] {
                section_heading(
                    canvas,
                    palette,
                    Area::new(card.x, y - 12., card.w, 24.),
                    heading,
                );
            }
            for (title, y, reserve) in [
                (
                    if card.w < 275. {
                        "Accent"
                    } else {
                        "Accent color"
                    },
                    card.y + 148.,
                    176_f32,
                ),
                ("Spacing", top + 44., 159.),
                ("Text size", top + 89., 168.),
                ("Transparency", top + 179., 40.),
                ("Reduce motion", top + 223., 40.),
            ] {
                let w = reserve.min(card.w * 0.66);
                if matches!(title, "Spacing" | "Text size") {
                    let a = Area::new(card.x + card.w - w, y - 16.5, w, 33.);
                    canvas.fill(a, 11., palette.side);
                    canvas.outline_alpha(a, 11., palette.text, 22);
                }
                canvas.text(
                    Area::new(card.x, y - 12., card.w - w, 24.),
                    title,
                    12.5,
                    palette.text,
                    false,
                    false,
                );
            }
        }
        Page::General => {
            let mut section = |top, heading| {
                section_heading(canvas, palette, row(top - 32., 24.), heading);
                canvas.fill(row(top, 114.), 14., palette.card);
                canvas.outline_alpha(row(top, 114.), 14., palette.text, 18);
                divider(canvas, palette, row(top + 57., 0.));
            };
            section(0., "Desktop & Taskbar");
            section(162., "Accessibility");
            if app.settings.idle.is_some() {
                section(324., "Power");
            }
            for (top, title, detail) in [
                (
                    0.,
                    "Show desktop items",
                    "Show files and folders on the desktop.",
                ),
                (57., "24-hour clock", "Show 24-hour time on the taskbar."),
                (
                    162.,
                    "Larger text",
                    "Enlarge labels in Settings and desktop panels.",
                ),
                (
                    219.,
                    "Screen reader",
                    "Super+Alt+S toggles speech. Super+Alt+R repeats.",
                ),
            ] {
                label(canvas, palette, row(top, 57.), 55., title, detail);
            }
            if app.settings.idle.is_some() {
                for (y, title) in [(324., "Lock screen"), (381., "Suspend")] {
                    label(
                        canvas,
                        palette,
                        row(y, 57.),
                        (card.w * 0.49).min(188.) + 16.,
                        title,
                        "After inactivity",
                    );
                }
            }
        }
        Page::Updates => unreachable!(),
        Page::Network => network::paint(canvas, app, card, palette, hover),
        Page::Sound => sound::paint(canvas, app, layout, palette, hover),
        Page::Bluetooth | Page::Printers | Page::Defaults | Page::Storage | Page::Users => {
            layout.panel.paint(canvas, app, card, palette);
        }
        Page::Region => {
            let h = card.h / 2.;
            label(
                canvas,
                palette,
                row(0., h),
                55.,
                "24-hour clock",
                "Choose how time appears on the taskbar.",
            );
            divider(canvas, palette, row(h, 0.));
            let region = crate::regions::current(app.region, app.settings.get(Setting::DateFormat));
            label(
                canvas,
                palette,
                row(h, h),
                (card.w * 0.49).min(188.),
                "Region",
                region.example(),
            );
        }
        Page::Shortcuts => {
            let h = card.h / 4.;
            for (i, (_, title, _)) in Setting::SHORTCUTS.into_iter().enumerate() {
                let top = i as f32 * h;
                if i > 0 {
                    divider(canvas, palette, row(top, 0.));
                }
                label(
                    canvas,
                    palette,
                    row(top, h),
                    (card.w * 0.49).min(188.),
                    title,
                    "",
                );
            }
        }
        Page::Input => {
            peripherals::paint(canvas, app, card, palette, hover);
            if !app.peripherals.panel.detail {
                let offset = peripherals::height(app, card.w);
                let area = row(offset, card.h - offset);
                canvas.fill(area, 12., palette.card);
                canvas.outline_alpha(area, 12., palette.text, 24);
                let row = |top, h| Area::new(area.x, area.y + top, area.w, h);
                let input = app.settings.input.unwrap_or_default();
                let rows = input_rows(input);
                let h = area.h / rows.len() as f32;
                for (i, &(key, title, detail)) in rows.iter().enumerate() {
                    let top = i as f32 * h;
                    if i > 0 {
                        divider(canvas, palette, row(top, 0.0));
                    }
                    let reserve = if matches!(key, Setting::Layout | Setting::PointerSpeed) {
                        (card.w * 0.49).min(188.)
                    } else {
                        54.0
                    };
                    let detail = if input.supports(key) {
                        if matches!(key, Setting::Layout | Setting::PointerSpeed) {
                            ""
                        } else {
                            detail
                        }
                    } else {
                        "Unavailable on this device"
                    };
                    label(canvas, palette, row(top, h), reserve, title, detail);
                }
            }
        }
        Page::Displays => {
            let display = app.settings.display;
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
            let scale = if display.scale == 0 {
                "Unavailable".to_string()
            } else {
                format!("{}%", display.scale)
            };
            for (top, title, value, enabled) in [
                (0., "Resolution", resolution, display.resolution),
                (52., "Refresh rate", refresh, display.refresh),
                (104., "Scale", scale, display.scale > 0),
            ] {
                if top > 0. {
                    divider(canvas, palette, row(top, 0.));
                }
                if enabled && display.seconds == 0 {
                    label(
                        canvas,
                        palette,
                        row(top, 52.),
                        (card.w * 0.49).min(188.),
                        title,
                        "",
                    );
                } else {
                    label(canvas, palette, row(top, 52.), 0., title, &value);
                }
            }
            if display.seconds > 0 {
                divider(canvas, palette, row(156.0, 0.0));
                label(
                    canvas,
                    palette,
                    row(152.0, 33.0),
                    0.0,
                    &format!("Reverting in {} s", display.seconds),
                    "",
                );
            }
        }
        Page::Account => {
            let avatar = Area::new(card.x + 15., card.y + 16., 44., 44.);
            canvas.avatar(avatar, palette.blue);
            canvas.text(
                Area::new(card.x + 73., card.y + 14., card.w - 90., 25.),
                &app.account.name,
                15.,
                palette.text,
                true,
                false,
            );
            canvas.text(
                Area::new(card.x + 73., card.y + 39., card.w - 90., 21.),
                "Local account",
                12.,
                palette.muted,
                false,
                false,
            );
            for (top, title, detail) in [
                (76., "Username", &app.account.login),
                (131., "Home folder", &app.account.home),
            ] {
                divider(canvas, palette, row(top, 0.));
                label(canvas, palette, row(top, 55.), 0., title, detail);
            }
        }
    }
    for &(target, bounds) in &layout.controls {
        let button = match target {
            Target::Next(true) => Some("\u{203a}"),
            Target::Next(false) => Some("\u{2039}"),
            Target::Service(None) => Some("Refresh"),
            Target::Choose(kind) => Some(if app.services.expanded == Some(kind) {
                "Done"
            } else {
                "Choose"
            }),
            Target::Service(Some(i)) => Some(if app.services.confirm == Some(i) {
                "Confirm"
            } else {
                app.services.rows[i].button
            }),
            Target::Display(Mode::Keep) => Some("Keep"),
            Target::Display(Mode::Revert) => Some("Revert"),
            Target::Select(choice) => {
                let open = app.menu.is_some() && app.focus == Some(target);
                canvas.fill(
                    bounds,
                    9.,
                    if hover == Some(target) {
                        palette.hover
                    } else {
                        palette.side
                    },
                );
                canvas.outline_alpha(
                    bounds,
                    9.,
                    palette.text,
                    if app.focus == Some(target) { 110 } else { 26 },
                );
                canvas.text(
                    Area::new(bounds.x + 11., bounds.y, bounds.w - 38., bounds.h),
                    &if open && choice == Choice::Region {
                        let query = &app.menu.as_ref().unwrap().query;
                        if query.is_empty() {
                            "Type to search…".to_owned()
                        } else {
                            format!("{query}│")
                        }
                    } else {
                        choice.label(app, choice.current(app))
                    },
                    12.,
                    palette.text,
                    false,
                    false,
                );
                canvas.icon(
                    bounds.x + bounds.w - 16.,
                    bounds.y + bounds.h * 0.5,
                    15.,
                    if open { "chevup" } else { "chevdown" },
                    palette.muted,
                );
                continue;
            }
            _ => None,
        };
        if let Some(name) = button {
            let primary = target == Target::Display(Mode::Keep)
                || matches!(target,Target::Service(Some(i)) if app.services.confirm==Some(i));
            canvas.fill(
                bounds,
                7.0,
                if primary {
                    palette.blue
                } else if hover == Some(target) {
                    palette.selected
                } else if app.page.service() {
                    palette.side
                } else {
                    palette.field
                },
            );
            if app.page.service() && !primary {
                canvas.outline_alpha(bounds, 7., palette.text, 22);
            }
            if app.focus == Some(target) || app.pressed == Some(target) {
                canvas.outline_alpha(bounds, 7.0, palette.text, 210);
            }
            canvas.text(
                bounds,
                name,
                if name.chars().count() == 1 {
                    17.0
                } else {
                    12.0
                },
                if primary { palette.main } else { palette.text },
                primary,
                true,
            );
            continue;
        }
        let Target::Value(setting, value) = target else {
            continue;
        };
        let current = app.settings.get(setting);
        let focused = app.focus == Some(target) && hover != Some(target);
        let pressed = app.pressed == Some(target) && hover == Some(target);
        match (setting, value) {
            (Setting::Accent, Some(value)) => {
                let d = (bounds.w - 6.).min(18.);
                let circle = Area::new(
                    bounds.x + (bounds.w - d) * 0.5,
                    bounds.y + (bounds.h - d) * 0.5,
                    d,
                    d,
                );
                let color =
                    senin_ui::accents(app.settings.get(Setting::LightTheme) != 0)[value as usize];
                canvas.fill(circle, d / 2., color);
                if current == value || focused || pressed {
                    canvas.outline_alpha(
                        Area::new(circle.x - 2., circle.y - 2., d + 4., d + 4.),
                        d / 2. + 2.,
                        palette.text,
                        255,
                    );
                }
            }
            (Setting::LightTheme, Some(value)) => {
                let a = Area::new(bounds.x, bounds.y, bounds.w, bounds.h * 0.755);
                static PREVIEW: std::sync::OnceLock<Pixmap> = std::sync::OnceLock::new();
                let photo = app.wallpaper.current.as_ref().unwrap_or_else(|| {
                    PREVIEW.get_or_init(|| {
                        Pixmap::decode_png(include_bytes!("view/theme.png")).unwrap()
                    })
                });
                canvas.photo_rounded(a, photo, 10.);
                let window = Area::new(a.x + a.w * 0.15, a.y + a.h * 0.15, a.w * 0.70, a.h * 0.70);
                canvas.fill(window, 5., if value == 1 { 0xffffff } else { 0x1c1d1f });
                canvas.fill(
                    Area::new(window.x, window.y, window.w * 0.25, window.h),
                    5.,
                    if value == 1 { 0xeaeaec } else { 0x28292b },
                );
                canvas.fill(
                    Area::new(window.x, window.y, window.w, window.h * 0.19),
                    4.,
                    if value == 1 { 0xe1e2e5 } else { 0x323335 },
                );
                for i in 0..6 {
                    canvas.fill(
                        Area::new(
                            window.x + window.w * (0.30 + 0.19 * (i % 3) as f32),
                            window.y + window.h * (0.34 + 0.25 * (i / 3) as f32),
                            window.w * 0.115,
                            window.h * 0.17,
                        ),
                        0.,
                        0x7cb5eb,
                    );
                }
                if current == value || focused || pressed {
                    canvas.outline_alpha(a.inset(-2.), 12., palette.blue, 255);
                    canvas.outline_alpha(a.inset(-3.), 13., palette.blue, 255);
                    if current == value {
                        canvas.fill(
                            Area::new(a.x + a.w - 22., a.y + 5., 17., 17.),
                            9.,
                            palette.blue,
                        );
                        canvas.icon(a.x + a.w - 13.5, a.y + 13.5, 15., "tick", palette.main);
                    }
                }
                canvas.text(
                    Area::new(bounds.x, a.y + a.h, bounds.w, bounds.h - a.h),
                    if value == 1 { "Light" } else { "Dark" },
                    11.5,
                    palette.text,
                    false,
                    true,
                );
            }
            (Setting::LargeText | Setting::Compact, Some(v)) => {
                if current == v {
                    canvas.fill(bounds, 8., palette.blue);
                } else if pressed || hover == Some(target) {
                    canvas.fill(bounds, 8., palette.hover);
                }
                let name = if setting == Setting::Compact {
                    if v == 1 {
                        "Compact"
                    } else {
                        "Standard"
                    }
                } else {
                    ["100%", "110%", "90%"][v as usize]
                };
                canvas.text(
                    bounds,
                    name,
                    11.5,
                    if current == v {
                        palette.main
                    } else {
                        palette.text
                    },
                    false,
                    true,
                );
            }
            (_, None) => {
                let track = switch_track(bounds);
                paint_switch(canvas, track, palette, switch_position(setting, current));
                if focused || pressed {
                    canvas.outline_alpha(track, 11.5, palette.text, 230);
                }
            }
            _ => {}
        }
    }
    let status = if !app.settings.available {
        Some("Session settings are unavailable.")
    } else if app.page == Page::Region && app.region_error {
        Some("Could not save the selected region.")
    } else if app.page == Page::Displays && app.settings.display.failed {
        Some("Could not change the display mode.")
    } else if app.page == Page::Input && app.settings.input.is_some_and(|input| input.failed) {
        Some("Could not apply the input setting.")
    } else if app.page.service() && !app.services.status.is_empty() {
        Some(app.services.status.as_str())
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
        if row.w < 260.0 { 12.0 } else { 12.5 },
        palette.text,
        false,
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
        Area::new(row.x + 14., row.y, row.w - 28., 1.),
        0.0,
        palette.line,
    );
}

#[test]
fn settings_pages_share_a_centered_column_on_wide_windows() {
    let mut app = App::new();
    app.settings.available = true;
    for page in Page::ALL {
        app.page = page;
        for width in [707, 980, 1581, 1920, 3840] {
            let layout = Layout::new(
                &app,
                Configure {
                    width,
                    height: 800,
                    serial: 1,
                },
            );
            let card = layout.card;
            let left = card.x - layout.side - 1.;
            assert_eq!(layout.search.x, 12.);
            assert_eq!(layout.nav[0].1.x, 8.);
            if width >= 1200 {
                assert_eq!(layout.side, 224.);
            }
            let right = layout.width - card.x - card.w;
            assert!((left - right).abs() <= 1.);
            assert_eq!(card.w, if width == 707 { 476. } else { 680. });
            for (_, area) in layout.controls {
                assert!(
                    area.x >= card.x - 1. && area.x + area.w <= card.x + card.w + 5.,
                    "{}",
                    page.title()
                );
            }
        }
    }
}
