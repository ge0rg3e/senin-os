use super::{
    art::{paint, AMBER, WHITE},
    rect, Greeter, Layout, Point, Rectangle, Scene, Target,
};
use crate::shell::{icon, AudioChange, Icon, Network, Player, Power, PowerMenu, Quick, Sound};
use senin_display::{Key, NamedKey};
use senin_ui::Area;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Accounts,
    Network,
    Sound,
    Power,
    Confirm(Power),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Open(Menu),
    Row(usize),
    Level(u16),
}

pub(super) struct Controls {
    pub menu: Option<Menu>,
    cursor: usize,
    network: Network,
    sound: Quick,
    power: PowerMenu,
    sounds: Player,
    error: Option<String>,
}
impl Controls {
    pub fn new(login: bool) -> Self {
        let mut sound = Quick::new(login);
        if login {
            sound.apply(AudioChange::Load);
        }
        Self {
            menu: None,
            cursor: 0,
            network: Network::Offline,
            sound,
            power: PowerMenu::new(login),
            sounds: Player::new(),
            error: None,
        }
    }
    pub fn close(&mut self) {
        self.menu = None;
        self.error = None;
    }
    pub fn poll(&mut self) -> bool {
        let (changed, error) = self.power.poll();
        if error.is_some() {
            self.sounds.play(Sound::Error);
            self.error = error;
            self.menu = Some(Menu::Power);
        }
        self.sound.poll() || changed
    }
}

impl Menu {
    fn row_height(self) -> i32 {
        match self {
            Self::Power | Self::Confirm(_) => PowerMenu::ROW,
            _ => 38,
        }
    }
}

impl Layout {
    fn footer(&self) -> [(Menu, Rectangle); 3] {
        let x = self.output.w - self.pad - 30;
        let y = self.footer_y;
        [
            (Menu::Network, rect(x - 100, y, 40, 40)),
            (Menu::Sound, rect(x - 58, y, 40, 40)),
            (Menu::Power, rect(x, y, 40, 40)),
        ]
    }
}

const PAGE: usize = 8;
impl Greeter {
    pub(crate) fn update_network(&mut self, network: Network) -> bool {
        std::mem::replace(&mut self.controls.network, network) != network
    }

    fn rows(&self, menu: Menu) -> usize {
        match menu {
            Menu::Accounts => self.accounts.len(),
            Menu::Power => Power::SYSTEM.len() + usize::from(self.controls.error.is_some()),
            Menu::Confirm(_) => 2,
            Menu::Network => 1,
            Menu::Sound => {
                if self.controls.sound.output_level().is_some() {
                    2
                } else {
                    1
                }
            }
        }
        .max(1)
    }
    fn panel(&self, layout: &Layout, menu: Menu) -> Rectangle {
        let width = match menu {
            Menu::Power if self.controls.error.is_some() => 246,
            Menu::Power | Menu::Confirm(_) => PowerMenu::WIDTH,
            _ => 282,
        }
        .min(layout.output.w - 24);
        let height = self.rows(menu).min(PAGE) as i32 * menu.row_height() + 12;
        let (x, y) = if menu == Menu::Accounts {
            ((layout.output.w - width) / 2, layout.account.loc.y - 8)
        } else {
            (layout.output.w - layout.pad - width, layout.footer_y - 9)
        };
        rect(x.max(12), (y - height).max(10), width, height)
    }
    fn first(&self) -> usize {
        self.controls.cursor.saturating_sub(PAGE - 1)
    }
    pub(super) fn tool_at(&self, layout: &Layout, point: Point) -> Option<Tool> {
        self.socket.as_ref()?;
        for (menu, bounds) in layout.footer() {
            if bounds.contains(point) {
                return Some(Tool::Open(menu));
            }
        }
        let menu = self.controls.menu?;
        let panel = self.panel(layout, menu);
        let (x, y) = (point.x - panel.loc.x, point.y - panel.loc.y);
        if !(6..panel.size.w - 6).contains(&x) || !(6..panel.size.h - 6).contains(&y) {
            return None;
        }
        let index = self.first() + ((y - 6) / menu.row_height()) as usize;
        if menu == Menu::Sound && index == 1 {
            return Some(Tool::Level(
                ((x - 21) * 100 / (panel.size.w - 92)).clamp(0, 100) as u16,
            ));
        }
        Some(Tool::Row(index))
    }

    pub(super) fn open_menu(&mut self, menu: Menu) {
        if self.socket.is_none() {
            return;
        }
        let close = self.controls.menu == Some(menu);
        self.leave();
        self.focus = Target::Answer;
        if close {
            return;
        }
        self.controls.menu = Some(menu);
        self.controls.cursor = match menu {
            Menu::Accounts => self.selected,
            Menu::Power => Power::SYSTEM
                .iter()
                .position(|a| self.controls.power.options.contains(a))
                .unwrap_or_default(),
            Menu::Sound => {
                self.controls.sound.apply(AudioChange::Load);
                0
            }
            _ => 0,
        };
    }

    pub(super) fn activate_tool(&mut self, tool: Tool) {
        if self.socket.is_none() {
            return;
        }
        let index = match tool {
            Tool::Open(menu) => return self.open_menu(menu),
            Tool::Level(value) => return self.controls.sound.set_volume(value),
            Tool::Row(i) => i,
        };
        let Some(menu) = self.controls.menu else {
            return;
        };
        if index >= self.rows(menu) {
            return;
        }
        match menu {
            Menu::Accounts if !self.waiting() && index != self.selected => {
                self.selected = index;
                self.denied = false;
                self.select();
            }
            Menu::Sound if self.controls.sound.output_level().is_some() => {
                if index == 0 {
                    self.controls.sound.apply(AudioChange::Mute(false));
                }
                return;
            }
            Menu::Power => {
                if let Some(&action) = Power::SYSTEM.get(index) {
                    if self.controls.power.options.contains(&action) {
                        self.open_menu(Menu::Confirm(action));
                    }
                    return;
                }
            }
            Menu::Confirm(action)
                if index == 1 && self.controls.power.options.contains(&action) =>
            {
                self.controls
                    .power
                    .run(action, self.controls.sounds.clone());
            }
            _ => {}
        }
        self.controls.close();
    }

    pub(super) fn menu_key(&mut self, key: Key) -> bool {
        let Some(menu) = self.controls.menu else {
            return false;
        };
        let count = self.rows(menu);
        let i = self.controls.cursor;
        match key {
            Key::Named(NamedKey::Escape) => self.controls.close(),
            Key::Named(NamedKey::Down | NamedKey::Tab) => self.controls.cursor = (i + 1) % count,
            Key::Named(NamedKey::Up) => self.controls.cursor = (i + count - 1) % count,
            Key::Named(NamedKey::Enter) => self.activate_tool(Tool::Row(i)),
            Key::Named(NamedKey::Left | NamedKey::Right) if menu == Menu::Sound => {
                self.controls
                    .sound
                    .adjust_volume(key == Key::Named(NamedKey::Right));
            }
            _ => {}
        }
        true
    }

    fn row_label(&self, menu: Menu, i: usize) -> (&str, &str) {
        match menu {
            Menu::Accounts => (
                &self.accounts[i].label,
                if self.selected == i { "tick" } else { "" },
            ),
            Menu::Network => (
                match self.controls.network {
                    Network::Offline => "No network connection",
                    Network::Limited => "No internet access",
                    Network::Wired => "Ethernet connected",
                    Network::Wifi => "Wi-Fi connected",
                },
                "",
            ),
            Menu::Sound => (
                match self.controls.sound.output_level() {
                    Some((_, true)) => "Unmute",
                    Some(_) => "Mute",
                    None => "No audio output",
                },
                "",
            ),
            Menu::Power => match Power::SYSTEM.get(i) {
                Some(action) => (action.label(), action.icon()),
                None => (self.controls.error.as_deref().unwrap_or_default(), ""),
            },
            Menu::Confirm(action) => {
                if i == 0 {
                    ("Cancel", "close")
                } else {
                    (action.label(), action.icon())
                }
            }
        }
    }

    fn status_icon(&self, menu: Menu, c: &mut senin_ui::Canvas<'_>, x: i32, y: i32) {
        let glyph = match menu {
            Menu::Network => Icon::Network(self.controls.network),
            Menu::Sound => Icon::Speaker(self.controls.sound.muted()),
            _ => return,
        };
        let stride = c.pixels.width() as i32;
        icon(
            c.pixels.data_mut(),
            stride,
            (x - 9, y - 9),
            glyph,
            [240, 240, 240, 255],
        );
    }

    pub(super) fn draw_controls(&self, scene: &mut impl Scene, layout: &Layout, pointer: Point) {
        if self.socket.is_none() {
            return;
        }
        let hover = self.tool_at(layout, pointer);
        let power = layout.footer()[2].1;
        scene.fill_translucent(rect(power.loc.x - 9, power.loc.y + 12, 1, 16), WHITE, 75);
        for (menu, bounds) in layout.footer() {
            paint(scene, bounds, |c, a| {
                if hover == Some(Tool::Open(menu)) || self.controls.menu == Some(menu) {
                    c.fill_alpha(a, 10., WHITE, 30);
                }
                if menu == Menu::Power {
                    c.icon(20., 20., 16., "power", WHITE);
                } else {
                    self.status_icon(menu, c, 20, 20);
                }
            });
        }
        let Some(menu) = self.controls.menu else {
            return;
        };
        let panel = self.panel(layout, menu);
        paint(scene, panel, |c, a| {
            let active =
                |i| hover == Some(Tool::Row(i)) || (hover.is_none() && self.controls.cursor == i);
            if matches!(menu, Menu::Power | Menu::Confirm(_)) {
                PowerMenu::paint(
                    c,
                    a,
                    (0..self.rows(menu)).map(|i| {
                        let (label, icon) = self.row_label(menu, i);
                        let enabled = menu != Menu::Power
                            || Power::SYSTEM
                                .get(i)
                                .is_some_and(|action| self.controls.power.options.contains(action));
                        (label, icon, enabled, active(i))
                    }),
                );
                return;
            }
            c.fill(a, 15., 0x222326);
            c.outline_alpha(a, 15., WHITE, 36);
            let first = self.first();
            for i in first..self.rows(menu).min(first + PAGE) {
                let y = 6. + (i - first) as f32 * menu.row_height() as f32;
                let mid = y + 19.;
                let area = Area::new(6., y, a.w - 12., 38.);
                if menu == Menu::Sound && i == 1 {
                    if let Some((level, _)) = self.controls.sound.output_level() {
                        let w = a.w - 92.;
                        let fill = w * level.min(100) as f32 / 100.;
                        c.fill(Area::new(21., mid - 2., w, 4.), 2., 0x565762);
                        c.fill(Area::new(21., mid - 2., fill, 4.), 2., AMBER);
                        c.fill(Area::new(15. + fill, mid - 6., 12., 12.), 6., AMBER);
                        c.text(
                            Area::new(a.w - 58., y, 54., 38.),
                            &format!("{level}%"),
                            12.,
                            WHITE,
                            false,
                            true,
                        );
                    }
                    continue;
                }
                if active(i) {
                    c.fill_alpha(area, 9., WHITE, 23);
                }
                let (label, icon) = self.row_label(menu, i);
                if menu == Menu::Accounts {
                    if !icon.is_empty() {
                        c.icon(25., mid, 17., icon, AMBER);
                    }
                } else {
                    self.status_icon(menu, c, 25, mid as i32);
                }
                c.text(
                    Area::new(45., y, a.w - 55., 38.),
                    label,
                    13.,
                    WHITE,
                    false,
                    false,
                );
            }
        });
    }
}
