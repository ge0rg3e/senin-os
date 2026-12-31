mod frame;
mod network;
mod peripherals;
use peripherals::Action as Peripheral;
mod regions;
mod select;
mod services;
mod updates;
mod view;
mod wallpaper;

use std::{
    env, fs, io,
    os::unix::net::UnixStream,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use frame::Frames;
use network::Action as Net;
use senin_audio::{Id, Setting as Audio};
use senin_display::{Configure, Event, Key, Modifiers, NamedKey, Setting, Settings};
use senin_ui::{Fonts, WindowControls};
use updates::{Action as Update, Updates};
use view::{Layout, Page, Target};

type Error = Box<dyn std::error::Error>;
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

#[derive(Clone, Copy, Default)]
enum Change {
    #[default]
    Instant,
    Page,
    Menu,
    Setting(Setting),
}

struct Account {
    name: String,
    login: String,
    home: String,
}

impl Account {
    fn current() -> Self {
        let uid = rustix::process::geteuid().as_raw();
        if let Ok(accounts) = fs::read_to_string("/etc/passwd") {
            for entry in accounts.lines() {
                let info: Vec<_> = entry.split(':').collect();
                if let [login, _, id, _, gecos, home, _] = info.as_slice() {
                    if id.parse() == Ok(uid) {
                        let name = gecos.split(',').next().unwrap_or_default();
                        return Self {
                            name: if name.is_empty() { login } else { name }.to_string(),
                            login: login.to_string(),
                            home: home.to_string(),
                        };
                    }
                }
            }
        }
        let login = env::var("USER").unwrap_or_else(|_| uid.to_string());
        Self {
            name: login.clone(),
            login,
            home: env::var("HOME").unwrap_or_default(),
        }
    }
}

struct App {
    wallpaper: wallpaper::Gallery,
    menu: Option<select::Menu>,
    region: Option<regions::Region>,
    region_error: bool,
    services: services::Services,
    peripherals: peripherals::Peripherals,
    network: network::Network,
    mixer: senin_audio::Mixer,
    updates: Updates,
    account: Account,
    history: senin_ui::Navigation<Page>,
    page: Page,
    query: String,
    query_input: senin_ui::TextInput,
    scroll: usize,
    pane_scroll: usize,
    focus: Option<Target>,
    pressed: Option<Target>,
    pointer: (f32, f32),
    config: Option<Configure>,
    settings: Settings,
    settings_loaded: bool,
    chrome: WindowControls,
    change: Change,
    animated_setting: Option<Setting>,
}

impl App {
    fn spoken_focus(&self) -> String {
        if let Some(label) = self
            .menu
            .as_ref()
            .and_then(|menu| menu.view.selected_label())
        {
            return label.into();
        }

        match self.focus {
            Some(Target::Wallpaper(action)) => self.wallpaper.label(action),
            Some(Target::Network(action)) => self.network.label(action),
            Some(Target::Peripheral(action)) => view::peripheral_label(self, action),
            Some(Target::Update(action)) => self.updates.description(action),
            Some(Target::Search) => format!("Search. {} results", self.pages().len()),
            Some(Target::Clear) => "Clear search".into(),
            Some(Target::Page(page)) => format!("{} page", page.title()),
            Some(Target::Service(None)) => "Refresh".into(),
            Some(Target::Service(Some(i))) => self.services.rows.get(i).map_or_else(
                || "Working".into(),
                |row| {
                    format!(
                        "{}. {}. {}",
                        row.title,
                        row.detail,
                        if self.services.confirm == Some(i) {
                            "Confirm"
                        } else {
                            row.button
                        }
                    )
                },
            ),
            Some(Target::Choose(i)) => format!("Choose application for {}", services::TYPES[i].0),
            Some(Target::Next(next)) => if next { "Next" } else { "Previous" }.into(),
            Some(Target::Value(setting, value)) => {
                let current = self.settings.get(setting);
                let name = match setting {
                    Setting::HideDesktopItems => "Show desktop items",
                    Setting::Clock24Hour => "24 hour clock",
                    Setting::KeepDock => "Keep dock visible",
                    Setting::LargeText => match value {
                        Some(0) => "100%",
                        Some(1) => "110%",
                        Some(2) => "90%",
                        _ => "Larger text",
                    },
                    Setting::DisableShadows => "Window shadows",
                    Setting::Compact => {
                        if value == Some(1) {
                            "Compact"
                        } else {
                            "Standard"
                        }
                    }
                    Setting::ScreenReader => "Screen reader",
                    Setting::HighContrast => "High contrast",
                    Setting::OpaquePanels => "Transparency",
                    Setting::ReducedMotion => "Reduce motion",
                    Setting::NaturalScroll => "Natural scrolling",
                    Setting::KeyRepeat => "Key repeat",
                    Setting::TapToClick => "Tap to click",
                    Setting::DateFormat => "Region",
                    Setting::Accent => ["Amber", "Mint", "Blue", "Purple", "Rose", "Silver"]
                        [value.unwrap_or(0) as usize],
                    Setting::LightTheme => {
                        if value == Some(1) {
                            "Light theme"
                        } else {
                            "Dark theme"
                        }
                    }
                    _ => self.page.title(),
                };
                let state = match value {
                    Some(v) if current == v => "Selected",
                    Some(_) => "Not selected",
                    None if (current != 0)
                        != (matches!(
                            setting,
                            Setting::HideDesktopItems | Setting::DisableShadows
                        )) =>
                    {
                        "On"
                    }
                    None => "Off",
                };
                format!("{name}. {state}")
            }
            Some(Target::Mute(id) | Target::Volume(id)) => self
                .mixer
                .channel(id)
                .map(|d| {
                    let action = if matches!(self.focus, Some(Target::Volume(_))) {
                        "Volume"
                    } else if d.muted {
                        "Unmute"
                    } else {
                        "Mute"
                    };
                    format!(
                        "{action} {}, {} percent{}",
                        d.name,
                        d.volume,
                        if d.muted { ", muted" } else { "" }
                    )
                })
                .unwrap_or_default(),
            Some(Target::Select(select::Choice::Updates)) => "Update options".into(),
            Some(Target::Select(choice)) => {
                format!("Choose {}", choice.label(self, choice.current(self)))
            }
            Some(Target::Display(mode)) => {
                use senin_display::DisplayAction::*;
                match mode {
                    Smaller => "Lower resolution",
                    Larger => "Higher resolution",
                    Slower => "Lower refresh rate",
                    Faster => "Higher refresh rate",
                    Keep => "Keep changes",
                    Revert => "Revert changes",
                    ScaleDown => "Decrease scale",
                    Select { .. } => "Display mode",
                    ScaleUp => "Increase scale",
                }
                .into()
            }
            None => self.page.title().into(),
        }
    }

    fn new() -> Self {
        Self {
            wallpaper: Default::default(),
            services: Default::default(),
            menu: None,
            region: regions::load(),
            region_error: false,
            account: Account::current(),
            peripherals: Default::default(),
            network: Default::default(),
            mixer: senin_audio::Mixer::with_devices(),
            updates: Updates::default(),
            history: Default::default(),
            page: Page::Appearance,
            query: String::new(),
            query_input: senin_ui::TextInput::chars(80),
            scroll: 0,
            pane_scroll: 0,
            focus: None,
            pressed: None,
            pointer: (-1.0, -1.0),
            config: None,
            settings: Settings::default(),
            settings_loaded: false,
            chrome: WindowControls::default(),
            change: Change::Instant,
            animated_setting: None,
        }
    }

    fn reduced_motion(&self) -> bool {
        self.settings.get(Setting::ReducedMotion) != 0
    }

    fn pages(&self) -> Vec<Page> {
        let query = self.query.trim().to_lowercase();
        Page::ALL
            .into_iter()
            .filter(|page| {
                page.title().to_lowercase().contains(&query) || page.keywords().contains(&query)
            })
            .collect()
    }

    fn show(&mut self, page: Page) {
        if self.page != page {
            self.history.leaving(self.page);
        }
        self.visit(page);
    }

    fn visit(&mut self, page: Page) {
        if self.page != page {
            if page == Page::Appearance {
                self.wallpaper.refresh();
            }
            self.updates.confirm = None;
            self.pane_scroll = 0;
            self.updates.jump_to_drivers = false;
            if page == Page::Updates {
                self.updates.load();
            }
            self.network.confirm = None;

            if page == Page::Network {
                self.network.refresh();
            }
            self.services = Default::default();
            if page.service() {
                self.services.activate(page, None);
            }
        }
        if page == Page::Input {
            self.pane_scroll = 0;
            self.peripherals.activate(Peripheral::Refresh);
        }
        self.page = page;
        if !self.query.is_empty() {
            self.pane_scroll = page.search_scroll(&self.query);
            self.query.clear();
            self.scroll = 0;
        }
        self.query_input.reset();
        self.focus = Some(Target::Page(page));
        if let Some(config) = self.config {
            self.reveal_focused(&Layout::new(self, config));
        }
    }

    fn activate(
        &mut self,
        stream: &mut UnixStream,
        target: Target,
        pointer: bool,
    ) -> io::Result<()> {
        match target {
            Target::Mute(id) | Target::Volume(id) => {
                if let Some(d) = self.mixer.channel(id) {
                    self.audio(id, Audio::Muted(!d.muted));
                    self.focus = Some(target);
                }
            }
            Target::Peripheral(action) => {
                if self.page == Page::Input && self.settings.available && !self.peripherals.busy() {
                    if matches!(
                        action,
                        Peripheral::Select(_)
                            | Peripheral::Refresh
                            | Peripheral::Back
                            | Peripheral::Lighting(_)
                    ) {
                        self.pane_scroll = 0;
                    }
                    self.peripherals.activate(action);
                    self.focus = Some(target);
                }
            }
            Target::Network(action) => {
                if self.page != Page::Network || !self.settings.available {
                    return Ok(());
                }
                self.network.activate(action);
                self.focus = if self.network.busy() {
                    None
                } else {
                    Some(target)
                };
                if matches!(
                    action,
                    Net::Back | Net::Configure | Net::Refresh | Net::Save
                ) {
                    self.pane_scroll = 0;
                    self.focus = None;
                }
                if self.network.confirm.is_some() {
                    self.focus = Some(Target::Network(Net::Cancel));
                    if let Some(config) = self.config {
                        self.reveal_focused(&Layout::new(self, config));
                    }
                }
            }
            Target::Update(action) => {
                self.updates.activate(action);
                self.focus = if self.updates.confirm.is_some() {
                    Some(Target::Update(Update::Cancel))
                } else {
                    None
                };
            }
            Target::Wallpaper(action) => {
                self.wallpaper.activate(action);
                if !matches!(action, wallpaper::Action::Adjust(..)) {
                    self.focus = None;
                }
            }
            Target::Service(index) => {
                self.services.activate(self.page, index);
                self.focus = Some(target);
            }
            Target::Choose(kind) => {
                self.services.expanded = (self.services.expanded != Some(kind)).then_some(kind);
                self.services.confirm = None;
                self.services.offset = if self.services.expanded.is_some() {
                    kind
                } else {
                    0
                };
                self.focus = Some(target);
            }
            Target::Next(forward) => {
                self.services.offset = if forward {
                    self.services.offset + 1
                } else {
                    self.services.offset.saturating_sub(1)
                };
                self.services.confirm = None;
                self.focus = None;
            }
            Target::Search => self.focus = Some(target),
            Target::Clear => {
                self.query_input.reset();
                self.query.clear();
                self.scroll = 0;
                self.focus = Some(Target::Search);
            }
            Target::Page(page) => {
                if page != self.page {
                    self.change = if pointer {
                        Change::Page
                    } else {
                        Change::Instant
                    };
                }
                self.show(page);
            }
            Target::Select(choice) if self.settings.available => {
                self.focus = Some(target);
                self.change = Change::Menu;
                self.menu = self
                    .config
                    .and_then(|config| choice.open(self, &Layout::new(self, config)));
            }
            Target::Display(action) if self.settings.available => {
                action.send(stream)?;
                self.focus = Some(target);
            }
            Target::Value(setting, value) if self.settings.available => {
                let value = value.unwrap_or_else(|| u8::from(self.settings.get(setting) == 0));
                if self.settings.get(setting) != value {
                    self.animated_setting = (pointer
                        && !matches!(setting, Setting::Layout | Setting::PointerSpeed))
                    .then_some(setting);
                    senin_display::change_setting(stream, setting, value)?;
                }
                self.focus = Some(target);
            }
            _ => {}
        }
        Ok(())
    }

    fn poll_audio(&mut self) -> bool {
        let open = self.page == Page::Sound;
        let menu = match self.focus {
            Some(Target::Select(choice @ select::Choice::Device(_))) if self.menu.is_some() => {
                Some((choice, choice.values(self), choice.current(self)))
            }
            _ => None,
        };
        if !self.mixer.poll(open) || !open {
            return false;
        }
        // Never reinterpret a click on an old menu after a hotplug.
        if let Some((choice, options, current)) = menu {
            if options != choice.values(self) || current != choice.current(self) {
                self.menu = None;
                self.focus = None;
            }
        }
        if let Some(Target::Volume(id) | Target::Mute(id)) = self.focus {
            if !self
                .mixer
                .channel(id)
                .is_some_and(|c| c.direction.is_none() || c.default)
            {
                self.focus = None;
                self.pressed = None;
            }
        }
        true
    }

    fn audio(&mut self, id: Id, setting: Audio) {
        if self.page == Page::Sound
            && self.settings.available
            && env::var_os("SENIN_SESSION").is_some()
        {
            self.mixer.set(id, setting);
        }
    }

    fn drag_peripheral(&mut self, layout: &Layout, id: peripherals::Slider) {
        if let Some((_, area)) = layout
            .controls
            .iter()
            .find(|(t, _)| *t == Target::Peripheral(Peripheral::Slider(id)))
        {
            let ratio = ((self.pointer.0 - area.x - 6.) / (area.w - 12.).max(1.)).clamp(0., 1.);
            let p = &mut self.peripherals.panel;
            let (_, lo, hi) = p.slider(id);
            p.adjust(
                id,
                i32::from(lo) + (ratio * f32::from(hi - lo)).round() as i32,
            );
        }
    }

    fn drag_volume(&mut self, layout: &Layout, id: Id) {
        if let Some((_, area)) = layout
            .controls
            .iter()
            .find(|(t, _)| *t == Target::Volume(id))
        {
            let percent = ((self.pointer.0 - area.x) / area.w * 100.)
                .clamp(0., 100.)
                .round() as u16;
            if self.mixer.channel(id).is_some_and(|c| c.volume != percent) {
                self.audio(id, Audio::Volume(percent));
            }
        }
    }

    fn keyboard(
        &mut self,
        stream: &mut UnixStream,
        layout: &Layout,
        key: Key,
        modifiers: Modifiers,
    ) -> io::Result<bool> {
        if let Some(forward) = senin_ui::navigation_direction(key, modifiers) {
            if !forward && self.page == Page::Input && self.peripherals.panel.detail {
                self.activate(stream, Target::Peripheral(Peripheral::Back), false)?;
            } else if !forward && self.page == Page::Network && self.network.editor.is_some() {
                self.activate(stream, Target::Network(Net::Back), false)?;
            } else if let Some(page) = self.history.go(forward, self.page) {
                self.change = Change::Instant;
                self.visit(page);
            }
            return Ok(true);
        }
        if self.page == Page::Input
            && self.peripherals.panel.detail
            && self.focus != Some(Target::Search)
            && key == Key::Named(NamedKey::Escape)
        {
            self.activate(stream, Target::Peripheral(Peripheral::Back), false)?;
            return Ok(true);
        }
        if self.page == Page::Network && self.focus != Some(Target::Search) {
            if key == Key::Named(NamedKey::Escape) && self.network.confirm.is_some() {
                self.network.confirm = None;
                self.focus = None;
                return Ok(true);
            }
            if let Some(Target::Network(Net::Input(field))) = self.focus {
                match key {
                    Key::Named(NamedKey::Tab) => (),
                    Key::Named(NamedKey::Escape | NamedKey::Enter) => {
                        self.focus = None;
                        return Ok(true);
                    }
                    _ => {
                        let net = &mut self.network;
                        if let Some(editor) = &mut net.editor {
                            let i = field as usize;
                            if net.inputs[i].key(
                                &mut editor.draft.values[i],
                                key,
                                modifiers,
                                stream,
                            ) {
                                net.changed();
                            }
                            return Ok(true);
                        }
                    }
                }
            }
            if key == Key::Named(NamedKey::Escape) && self.network.editor.is_some() {
                self.activate(stream, Target::Network(Net::Back), false)?;
                return Ok(true);
            }
        }
        if let Some(Target::Peripheral(Peripheral::Slider(id))) = self.focus.filter(|_| {
            !self.peripherals.busy() && !modifiers.ctrl && !modifiers.alt && !modifiers.logo
        }) {
            let p = &mut self.peripherals.panel;
            let (v, lo, hi) = p.slider(id);
            let step = if id == peripherals::Slider::Dpi {
                if v >= 30000 {
                    100
                } else {
                    50
                }
            } else {
                1
            };
            let value = match key {
                Key::Named(NamedKey::Left | NamedKey::Down) => Some(i32::from(v) - step),
                Key::Named(NamedKey::Right | NamedKey::Up) => Some(i32::from(v) + step),
                Key::Named(NamedKey::Home) => Some(lo.into()),
                Key::Named(NamedKey::End) => Some(hi.into()),
                _ => None,
            };
            if let Some(value) = value {
                p.adjust(id, value);
                return Ok(true);
            }
        }
        if let Some(Target::Volume(id)) = self
            .focus
            .filter(|_| !modifiers.ctrl && !modifiers.alt && !modifiers.logo)
        {
            if let Some(d) = self.mixer.channel(id) {
                let level = match key {
                    Key::Named(NamedKey::Left | NamedKey::Down) => Some(d.volume.saturating_sub(5)),
                    Key::Named(NamedKey::Right | NamedKey::Up) => {
                        Some(d.volume.saturating_add(5).min(100))
                    }
                    Key::Named(NamedKey::Home) => Some(0),
                    Key::Named(NamedKey::End) => Some(100),
                    _ => None,
                };
                if let Some(level) = level {
                    self.audio(id, Audio::Volume(level));
                    return Ok(true);
                }
            }
        }
        if self.page == Page::Updates || layout.pane_max > 0 {
            match key {
                Key::Named(NamedKey::Home | NamedKey::End)
                    if self.focus != Some(Target::Search) && self.updates.confirm.is_none() =>
                {
                    self.pane_scroll = if key == Key::Named(NamedKey::Home) {
                        0
                    } else {
                        layout.scroll_pane(isize::MAX)
                    };
                    self.updates.jump_to_drivers = false;
                    self.focus = None;
                    return Ok(true);
                }
                Key::Named(NamedKey::F5) if self.page == Page::Updates => {
                    self.updates.activate(Update::Refresh);
                    return Ok(true);
                }
                Key::Named(NamedKey::Escape) if self.updates.confirm.is_some() => {
                    self.updates.activate(Update::Cancel);
                    self.focus = None;
                    return Ok(true);
                }
                _ => {}
            }
        }
        if modifiers.ctrl && matches!(key, Key::Text('f' | 'F')) {
            self.focus = Some(Target::Search);
            self.query_input.select_all();
            return Ok(true);
        }
        if key == Key::Named(NamedKey::Escape) {
            self.services.confirm = None;
            if self.services.expanded.take().is_some() {
                self.services.offset = 0;
            }
            if self.settings.display.seconds > 0 {
                senin_display::DisplayAction::Revert.send(stream)?;
                return Ok(true);
            }
            self.query.clear();
            self.query_input.reset();
            self.focus = None;
            self.scroll = 0;
            return Ok(true);
        }
        let pages = self.pages();
        if key == Key::Named(NamedKey::Tab) && !modifiers.ctrl && !modifiers.alt && !modifiers.logo
        {
            let targets: Vec<_> = std::iter::once(Target::Search)
                .chain(pages.iter().copied().map(Target::Page))
                .chain(layout.controls.iter().map(|(target, _)| *target))
                .collect();
            let index = targets
                .iter()
                .position(|target| Some(*target) == self.focus);
            let index = match (index, modifiers.shift) {
                (Some(index), true) => (index + targets.len() - 1) % targets.len(),
                (Some(index), false) => (index + 1) % targets.len(),
                (None, true) => targets.len() - 1,
                (None, false) => 0,
            };
            self.focus = Some(targets[index]);
            self.reveal_focused(layout);
            return Ok(true);
        }
        if self.focus == Some(Target::Search) {
            match key {
                Key::Named(NamedKey::Enter) => {
                    if let Some(&page) = pages.first() {
                        self.change = Change::Instant;
                        self.show(page);
                    }
                }
                Key::Named(NamedKey::Down) => {
                    self.focus = pages.first().copied().map(Target::Page).or(self.focus);
                    self.reveal_focused(layout);
                    return Ok(true);
                }
                _ => {
                    self.query_input
                        .key(&mut self.query, key, modifiers, stream);
                }
            }
            return Ok(true);
        }
        if modifiers.ctrl || modifiers.alt || modifiers.logo {
            return Ok(false);
        }
        if let Some(target) = self.focus {
            if let Target::Wallpaper(wallpaper::Action::Slider(control)) = target {
                if matches!(key, Key::Named(NamedKey::Left | NamedKey::Right)) {
                    self.wallpaper.activate(wallpaper::Action::Adjust(
                        control,
                        key == Key::Named(NamedKey::Right),
                    ));
                    return Ok(true);
                }
            }
            if matches!(key, Key::Named(NamedKey::Enter) | Key::Text(' ')) {
                self.activate(stream, target, false)?;
                self.reveal_focused(layout);
                return Ok(true);
            }
            if let Target::Page(page) = target {
                if let Some(index) = pages.iter().position(|&item| item == page) {
                    let next = match key {
                        Key::Named(NamedKey::Up) => index.checked_sub(1),
                        Key::Named(NamedKey::Down) => Some(index + 1),
                        _ => return Ok(false),
                    };
                    self.focus = next
                        .and_then(|index| pages.get(index).copied())
                        .map(Target::Page)
                        .or(Some(Target::Search));
                    self.reveal_focused(layout);
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn reveal_focused(&mut self, layout: &Layout) {
        if let Some(Target::Page(page)) = self.focus {
            let pages = self.pages();
            if let Some(index) = pages.iter().position(|&item| item == page) {
                self.scroll = self
                    .scroll
                    .min(index)
                    .max((index + 1).saturating_sub(layout.rows));
            }
        } else if let Some(target) = self.focus.filter(|_| layout.pane_max > 0) {
            if self.updates.confirm.is_none() {
                self.pane_scroll = layout.reveal_control(target);
                self.updates.jump_to_drivers = false;
            }
        }
    }

    fn input(&mut self, stream: &mut UnixStream, event: Event) -> io::Result<bool> {
        if let Event::Configure(config) = event {
            self.menu = None;
            self.config = Some(config);
            if self.page == Page::Updates && self.query.is_empty() {
                self.scroll = Layout::new(self, config).max_scroll;
            }
            self.pressed = None;
            self.change = Change::Instant;
            return Ok(true);
        }
        if let Event::Settings(settings) = event {
            if let Some(setting) = self
                .animated_setting
                .filter(|&setting| settings.get(setting) != self.settings.get(setting))
            {
                self.animated_setting = None;
                if !matches!(setting, Setting::LightTheme | Setting::Accent) {
                    self.change = Change::Setting(setting);
                }
            }
            if (settings.display.seconds > 0) != (self.settings.display.seconds > 0) {
                self.pressed = None;
                if self.page == Page::Displays {
                    self.focus = (settings.display.seconds > 0)
                        .then_some(Target::Display(senin_display::DisplayAction::Revert));
                }
            }
            if self.settings != settings {
                self.menu = None;
            }
            self.settings = settings;
            self.settings_loaded = true;
            return Ok(true);
        }
        let Some(config) = self.config else {
            return Ok(false);
        };
        let layout = Layout::new(self, config);
        self.services.offset = layout.service_start();
        self.pane_scroll = layout.pane_scroll;
        if !self.updates.busy() {
            self.updates.jump_to_drivers = false;
        }
        let old_hover = layout.hover(self, self.pointer);
        if let Event::Motion { x, y } | Event::Button { x, y, .. } = event {
            self.pointer = (x as f32, y as f32);
        }
        if matches!(event, Event::Focus(false)) {
            self.menu = None;
        }
        if let Some(menu) = &mut self.menu {
            use senin_ui::MenuInput;
            if self.focus == Some(Target::Select(select::Choice::Region)) {
                if let Event::Key { key, modifiers } = event {
                    if !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.logo
                        && menu.filter_regions(
                            key,
                            regions::current(self.region, self.settings.get(Setting::DateFormat)),
                        )
                    {
                        return Ok(true);
                    }
                }
            }
            let bounds = menu.bounds;
            let result = match event {
                Event::Motion { .. } => {
                    return Ok(
                        bounds.contains(self.pointer) && menu.view.hover(bounds, self.pointer)
                    )
                }
                Event::Scroll { lines } => {
                    return Ok(menu.view.scroll(bounds, lines.saturating_neg()))
                }
                Event::Button { pressed: true, .. } => menu.view.click(bounds, self.pointer),
                Event::Key {
                    key: Key::Named(NamedKey::Tab),
                    ..
                } => MenuInput::Dismiss,
                Event::Key { key, .. } => menu.view.key(key),
                _ => return Ok(false),
            };
            if matches!(result, MenuInput::Dismiss | MenuInput::Activate(_)) {
                self.change = Change::Menu;
            }
            match result {
                MenuInput::Ignored => return Ok(false),
                MenuInput::Updated => menu.view.reveal_selected(bounds),
                MenuInput::Dismiss => self.menu = None,
                MenuInput::Activate(value) => {
                    self.menu = None;
                    if let Some(Target::Select(choice)) = self.focus {
                        if choice.current(self) != value {
                            match value {
                                select::Value::Update(Some(action)) => {
                                    self.updates.activate(action);
                                    self.focus = None;
                                }
                                select::Value::Update(None) => (),
                                select::Value::Region(r) => {
                                    self.region_error = r.save().is_err();
                                    if !self.region_error {
                                        self.region = Some(r);
                                        if self.settings.get(Setting::DateFormat) != r.format {
                                            senin_display::change_setting(
                                                stream,
                                                Setting::DateFormat,
                                                r.format,
                                            )?;
                                        }
                                    }
                                }
                                select::Value::Input(key, n) => {
                                    senin_display::change_setting(stream, key, n)?
                                }
                                select::Value::Display(mode) => mode.send(stream)?,
                                select::Value::Device(Some(id)) => self.audio(id, Audio::Default),
                                select::Value::Device(None) => (),
                                select::Value::Effect(fx) => {
                                    self.peripherals.activate(Peripheral::Effect(fx))
                                }
                                select::Value::Profile(i) => {
                                    self.network.profile = i;
                                    self.network.changed();
                                }
                            }
                        }
                    }
                }
            }
            return Ok(true);
        }
        let hover_changed = old_hover != layout.hover(self, self.pointer);
        if self.page == Page::Network && self.network.editor.is_some() && !self.network.busy() {
            let hit = layout.hit(self.pointer);
            for field in network::Field::ALL {
                let t = Target::Network(Net::Input(field));
                if self.network.inputs[field as usize].pointer(&event, hit == Some(t)) {
                    self.pressed = None;
                    self.focus = Some(t);
                    return Ok(true);
                }
            }
            if let (Event::ClipboardText(text), Some(Target::Network(Net::Input(field)))) =
                (&event, self.focus)
            {
                let i = field as usize;
                let net = &mut self.network;
                if net.inputs[i].paste(&mut net.editor.as_mut().unwrap().draft.values[i], text) {
                    net.changed();
                }
                return Ok(true);
            }
        }
        if matches!(
            self.pressed,
            Some(Target::Wallpaper(
                wallpaper::Action::Position | wallpaper::Action::Slider(_)
            ))
        ) && matches!(
            event,
            Event::Motion { .. } | Event::Button { pressed: false, .. }
        ) {
            let save = matches!(event, Event::Button { .. });
            if let Some((Target::Wallpaper(action), a)) = layout
                .controls
                .iter()
                .find(|(t, _)| Some(*t) == self.pressed)
            {
                self.wallpaper.drag(
                    *action,
                    (self.pointer.0 - a.x) / a.w,
                    (self.pointer.1 - a.y) / a.h,
                    save,
                );
            }
            if save {
                self.pressed = None;
            }
            return Ok(true);
        }
        if let Some(Target::Peripheral(Peripheral::Slider(id))) = self.pressed {
            if matches!(
                event,
                Event::Motion { .. } | Event::Button { pressed: false, .. }
            ) {
                self.drag_peripheral(&layout, id);
                if matches!(event, Event::Button { .. }) {
                    self.pressed = None;
                }
                return Ok(true);
            }
        }
        if let Some(Target::Volume(id)) = self.pressed {
            if matches!(
                event,
                Event::Motion { .. } | Event::Button { pressed: false, .. }
            ) {
                self.drag_volume(&layout, id);
                if matches!(event, Event::Button { .. }) {
                    self.pressed = None;
                }
                return Ok(true);
            }
        }
        if self
            .query_input
            .pointer(&event, layout.hit(self.pointer) == Some(Target::Search))
        {
            self.focus = Some(Target::Search);
            self.pressed = None;
            return Ok(true);
        }
        let window_input = self
            .chrome
            .input(stream, &event, layout.titlebar(), layout.width)?;
        if let Event::Focus(focused) = event {
            if !focused {
                self.pressed = None;
                self.pointer = (-1.0, -1.0);
                self.query_input.reset();
            }
            return Ok(true);
        }
        if let Some(repaint) = window_input {
            if matches!(event, Event::Button { pressed: true, .. }) {
                self.pressed = None;
            }
            return Ok(repaint || hover_changed);
        }
        match event {
            Event::Motion { .. } => Ok(hover_changed),
            Event::Button { pressed, .. } => {
                let target = layout.hit(self.pointer);
                if pressed {
                    self.focus = None;
                    self.query_input.reset();
                    self.pressed = target;
                    if target == Some(Target::Wallpaper(wallpaper::Action::Position)) {
                        if let Some((_, a)) =
                            layout.controls.iter().find(|(t, _)| Some(*t) == target)
                        {
                            self.wallpaper
                                .grab((self.pointer.0 - a.x) / a.w, (self.pointer.1 - a.y) / a.h);
                        }
                    }
                    if let Some(Target::Wallpaper(action @ wallpaper::Action::Slider(_))) = target {
                        self.focus = target;
                        if let Some((_, a)) =
                            layout.controls.iter().find(|(t, _)| Some(*t) == target)
                        {
                            self.wallpaper
                                .drag(action, (self.pointer.0 - a.x) / a.w, 0., false);
                        }
                    }
                    if let Some(Target::Peripheral(Peripheral::Slider(id))) = target {
                        self.focus = target;
                        self.drag_peripheral(&layout, id);
                    }
                    if let Some(Target::Volume(id)) = target {
                        self.focus = target;
                        self.drag_volume(&layout, id);
                    }
                } else if let Some(target) =
                    self.pressed.take().filter(|item| Some(*item) == target)
                {
                    self.activate(stream, target, true)?;
                }
                Ok(true)
            }
            Event::ClipboardText(text) if self.focus == Some(Target::Search) => {
                Ok(self.query_input.paste(&mut self.query, &text))
            }
            Event::Key { key, modifiers } => self.keyboard(stream, &layout, key, modifiers),
            Event::Scroll { lines } if self.pointer.0 < layout.side => {
                let scroll = self
                    .scroll
                    .saturating_add_signed(-(lines as isize))
                    .min(layout.max_scroll);
                Ok(std::mem::replace(&mut self.scroll, scroll) != scroll)
            }
            Event::Scroll { lines } if layout.pane_max > 0 && self.updates.confirm.is_none() => {
                self.updates.jump_to_drivers = false;
                let next = layout.scroll_pane(-(lines as isize) * 40);
                Ok(std::mem::replace(&mut self.pane_scroll, next) != next)
            }
            Event::Scroll { lines } if self.page.service() && lines != 0 => {
                let next = Target::Next(lines < 0);
                if layout.controls.iter().any(|(target, _)| *target == next) {
                    self.activate(stream, next, true)?;
                    return Ok(true);
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }
}

fn main() -> Result<(), Error> {
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--account-task")) {
        return services::account_task();
    }
    let args: Vec<_> = env::args().skip(1).collect();
    if let [flag, id, keys @ ..] = args.as_slice() {
        if flag == "--save-keyd" {
            return peripherals::keyfilter::install(id, keys).map_err(Into::into);
        }
    }
    if matches!(
        args.first().map(String::as_str),
        Some("--apt" | "--desktop")
    ) {
        return Ok(senin_software::apt::interactive(&args, "Settings")?);
    }
    let path = env::var_os(senin_display::DISPLAY_ENV).ok_or("start Settings from Senin")?;
    let mut stream = UnixStream::connect(path)?;
    let fonts = Fonts::load()?;
    let mut app = App::new();
    if args == ["--peripherals"] || args == ["--input"] {
        app.show(Page::Input);
    } else if args == ["--displays"] {
        app.show(Page::Displays);
    } else if args == ["--wallpaper"] {
        app.show(Page::Appearance);
        app.pane_scroll = Page::Appearance.search_scroll("wallpaper");
        app.wallpaper.refresh();
    } else if args == ["--region"] {
        app.show(Page::Region);
    } else if args == ["--network"] {
        app.show(Page::Network);
    } else if args == ["--sound"] {
        app.show(Page::Sound);
    } else if args == ["--updates"] || args == ["--drivers"] {
        app.show(Page::Updates);
        if args == ["--drivers"] {
            app.updates.jump_to_drivers = true;
        }
    } else {
        app.wallpaper.refresh();
    }
    senin_display::hello_idle(&mut stream)?;
    let mut speech = senin_display::FocusLabel::default();
    senin_display::title(&mut stream, "Settings")?;
    let mut reader = stream.try_clone()?;
    let (sender, events) = mpsc::sync_channel(64);
    let usb = sender.clone();
    if let Err(e) = peripherals::watch(move || usb.send(None).is_ok()) {
        eprintln!("USB notifications unavailable: {e}");
    }
    thread::spawn(move || loop {
        let event = Event::read_from(&mut reader);
        let done = event.is_err() || matches!(event, Ok(Event::Close));
        if sender.send(Some(event)).is_err() || done {
            break;
        }
    });

    let mut menu_cursor = senin_display::MenuCursor::default();
    let mut frames = Frames::default();
    let mut next_frame = Instant::now();
    'display: loop {
        let first = if frames.animating()
            || app.page == Page::Sound
            || (app.page == Page::Network && app.network.editor.is_none())
            || app.mixer.busy()
            || app.peripherals.busy()
            || app.network.busy()
            || app.services.busy()
            || app.wallpaper.busy()
            || app.updates.busy()
        {
            let wait = if frames.animating() {
                next_frame.saturating_duration_since(Instant::now())
            } else {
                Duration::from_millis(80)
            };
            match events.recv_timeout(wait) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match events.recv() {
                Ok(event) => Some(event),
                Err(_) => break,
            }
        };
        let mut dirty = app.services.poll();
        if dirty {
            app.pressed = None;
            // A service refresh can finish while the user is typing in Search.
            if matches!(
                app.focus,
                Some(Target::Service(_) | Target::Choose(_) | Target::Next(_))
            ) {
                app.focus = Some(Target::Page(app.page));
            }
        }
        if app.updates.poll() && app.page == Page::Updates {
            if matches!(app.pressed, Some(Target::Update(_))) {
                app.pressed = None;
            }
            dirty = true;
        }
        if app.peripherals.poll() && app.page == Page::Input {
            if matches!(app.pressed, Some(Target::Peripheral(_))) {
                app.pressed = None;
            }
            if !app.peripherals.panel.detail
                && app.focus == Some(Target::Select(select::Choice::Effect))
            {
                app.menu = None;
                app.focus = None;
            }
            dirty = true;
        }
        let scan_network = app.page == Page::Network && app.menu.is_none() && app.pressed.is_none();
        if app.network.poll(scan_network) && app.page == Page::Network {
            app.pressed = None;
            if matches!(
                app.focus,
                Some(Target::Network(_) | Target::Select(select::Choice::Profile))
            ) {
                app.focus = None;
                app.menu = None;
            }
            dirty = true;
        }
        dirty |= app.poll_audio();
        dirty |= app.wallpaper.poll() && app.page == Page::Appearance;
        for event in first.into_iter().chain(events.try_iter()).take(32) {
            let Some(event) = event else {
                if app.page == Page::Input {
                    app.peripherals.activate(Peripheral::Hotplug);
                }
                continue;
            };
            match event {
                Ok(Event::Close) => break 'display,
                Ok(event) => {
                    speech.event(&event);
                    dirty |= app.input(&mut stream, event)?;
                }
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break 'display,
                Err(error) => return Err(error.into()),
            }
        }
        menu_cursor.update(
            &mut stream,
            app.menu
                .as_ref()
                .map(|menu| menu.view.clickable(menu.bounds, app.pointer)),
        )?;
        let Some(config) = app.config.filter(|_| app.settings_loaded) else {
            continue;
        };
        let now = Instant::now();
        if dirty {
            speech.update(&mut stream, || app.spoken_focus())?;
            let change = std::mem::take(&mut app.change);
            frames.update(&mut stream, &app, &fonts, config, change, now)?;
        }
        if frames.animating() && now >= next_frame {
            frames.animate(&mut stream, config, &fonts, now)?;
            next_frame = now + FRAME_INTERVAL;
        }
    }
    Ok(())
}

#[test]
fn navigation_revisits_settings_pages() {
    let (mut stream, _peer) = UnixStream::pair().unwrap();
    let mut app = App::new();
    let config = Configure {
        width: 707,
        height: 527,
        serial: 1,
    };
    app.show(Page::General);
    app.show(Page::Shortcuts);
    for (key, page) in [
        (NamedKey::Left, Page::General),
        (NamedKey::Right, Page::Shortcuts),
    ] {
        let layout = Layout::new(&app, config);
        app.keyboard(
            &mut stream,
            &layout,
            Key::Named(key),
            Modifiers {
                alt: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(app.page == page);
    }
}
