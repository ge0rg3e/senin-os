use super::{
    art::{paint, AMBER, WHITE},
    rect, Greeter, Layout, Point, Rectangle, Scene, Target,
};
use crate::shell::{network_connected, AudioChange, Power, PowerMenu, Quick};
use senin_display::{Key, NamedKey, LAYOUTS};
use senin_ui::Area;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Accounts,
    Layout,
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
    layout: Option<u8>,
    checked: bool,
    request: Option<u8>,
    connected: bool,
    sound: Quick,
    power: PowerMenu,
    error: Option<String>,
}
impl Controls {
    pub fn new(login: bool) -> Self {
        Self {
            menu: None,
            cursor: 0,
            layout: None,
            checked: false,
            request: None,
            connected: false,
            sound: Quick::new(login),
            power: PowerMenu::new(login),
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
            self.error = error;
            self.menu = Some(Menu::Power);
        }
        self.sound.poll() || changed
    }
    fn actions(&self) -> impl Iterator<Item = Power> + '_ {
        self.power
            .options
            .iter()
            .copied()
            .filter(|a| !matches!(a, Power::Logout | Power::SignOut))
    }
}

impl Layout {
    fn footer(&self) -> [(Menu, Rectangle); 4] {
        let y = self.output.h - self.pad - 33;
        [
            (Menu::Layout, rect(self.pad - 8, y, 46, 40)),
            (Menu::Network, rect(self.pad + 42, y, 40, 40)),
            (Menu::Sound, rect(self.pad + 86, y, 40, 40)),
            (Menu::Power, rect(self.output.w - self.pad - 78, y, 88, 40)),
        ]
    }
}

const ROW: i32 = 38;
const PAGE: usize = 8;
impl Greeter {
    pub(crate) fn layout_known(&self) -> bool {
        self.controls.checked
    }
    pub(crate) fn report_layout(&mut self, value: Option<u8>) {
        self.controls.layout = value;
        self.controls.checked = true;
    }
    pub(crate) fn take_layout_request(&mut self) -> Option<u8> {
        self.controls.request.take()
    }

    fn rows(&self, menu: Menu) -> usize {
        match menu {
            Menu::Accounts => self.accounts.len(),
            Menu::Layout => LAYOUTS.len(),
            Menu::Power => {
                self.controls.actions().count() + usize::from(self.controls.error.is_some())
            }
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
            Menu::Power | Menu::Confirm(_) => 220,
            _ => 282,
        }
        .min(layout.output.w - 24);
        let height = self.rows(menu).min(PAGE) as i32 * ROW + 12;
        let (x, y) = if menu == Menu::Accounts {
            (layout.account.loc.x, layout.account.loc.y - 8)
        } else {
            let anchor = layout
                .footer()
                .into_iter()
                .find(|(m, _)| *m == menu)
                .unwrap_or(layout.footer()[3])
                .1;
            (anchor.loc.x, anchor.loc.y - 9)
        };
        rect(
            x.min(layout.output.w - width - 12),
            (y - height).max(10),
            width,
            height,
        )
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
        let index = self.first() + ((y - 6) / ROW) as usize;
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
            Menu::Layout => self.controls.layout.unwrap_or_default().into(),
            Menu::Sound => {
                self.controls.sound.apply(AudioChange::Load);
                0
            }
            Menu::Network => {
                self.controls.connected = network_connected();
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
            Menu::Layout => self.controls.request = Some(index as u8),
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
                let action = self.controls.actions().nth(index);
                if let Some(action) = action {
                    return self.open_menu(Menu::Confirm(action));
                }
            }
            Menu::Confirm(action) if index == 1 && self.controls.actions().any(|a| a == action) => {
                self.controls.power.run(action);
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
            Menu::Layout => (
                LAYOUTS[i].0,
                if self.controls.layout == Some(i as u8) {
                    "tick"
                } else {
                    ""
                },
            ),
            Menu::Network => (
                if self.controls.connected {
                    "Network connected"
                } else {
                    "No network connection"
                },
                "desk",
            ),
            Menu::Sound => (
                match self.controls.sound.output_level() {
                    Some((_, true)) => "Unmute",
                    Some(_) => "Mute",
                    None => "No audio output",
                },
                "vol",
            ),
            Menu::Power => match self.controls.actions().nth(i) {
                Some(action) => (
                    action.label(),
                    match action {
                        Power::Restart => "restart",
                        Power::Suspend => "moon",
                        _ => "power",
                    },
                ),
                None => (
                    self.controls
                        .error
                        .as_deref()
                        .unwrap_or("Power unavailable"),
                    "",
                ),
            },
            Menu::Confirm(action) => {
                if i == 0 {
                    ("Cancel", "")
                } else {
                    (action.label(), "power")
                }
            }
        }
    }

    pub(super) fn draw_controls(&self, scene: &mut impl Scene, layout: &Layout, pointer: Point) {
        if self.socket.is_none() {
            return;
        }
        let hover = self.tool_at(layout, pointer);
        for (menu, bounds) in layout.footer() {
            paint(scene, bounds, |c, a| {
                if hover == Some(Tool::Open(menu)) || self.controls.menu == Some(menu) {
                    c.fill_alpha(a, 10., WHITE, 30);
                }
                match menu {
                    Menu::Layout => {
                        let code = self.controls.layout.map_or("KBD", |i| {
                            ["ENG", "UK", "RO", "RO", "DE", "FR", "ES", "IT"][i as usize]
                        });
                        c.text(a, code, 12., WHITE, true, true);
                    }
                    Menu::Network => c.icon(20., 20., 19., "desk", WHITE),
                    Menu::Sound => c.icon(20., 20., 19., "vol", WHITE),
                    Menu::Power => {
                        c.icon(20., 20., 19., "power", WHITE);
                        c.text(
                            Area::new(36., 0., 52., 40.),
                            "Power",
                            13.,
                            WHITE,
                            false,
                            false,
                        );
                    }
                    _ => unreachable!(),
                }
            });
        }
        let Some(menu) = self.controls.menu else {
            return;
        };
        let panel = self.panel(layout, menu);
        paint(scene, panel, |c, a| {
            c.fill(a, 15., 0x222326);
            c.outline_alpha(a, 15., WHITE, 36);
            let first = self.first();
            for i in first..self.rows(menu).min(first + PAGE) {
                let y = 6. + (i - first) as f32 * ROW as f32;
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
                if hover == Some(Tool::Row(i)) || (hover.is_none() && self.controls.cursor == i) {
                    c.fill_alpha(area, 9., WHITE, 23);
                }
                let (label, icon) = self.row_label(menu, i);
                if !icon.is_empty() {
                    c.icon(
                        25.,
                        mid,
                        17.,
                        icon,
                        if icon == "tick" { AMBER } else { WHITE },
                    );
                }
                let x = if icon.is_empty() && !matches!(menu, Menu::Accounts | Menu::Layout) {
                    18.
                } else {
                    45.
                };
                c.text(
                    Area::new(x, y, a.w - x - 10., 38.),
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
