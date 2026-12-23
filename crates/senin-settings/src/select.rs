use crate::{App, Layout, Target};
use senin_audio::{Direction, Id};
use senin_display::{DisplayAction as Mode, Setting};
use senin_ui::{Area, ContextMenu, MenuItem};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Updates,
    Region,
    Effect,
    Input(Setting),
    Resolution,
    Rate,
    Scale,
    Profile,
    Device(Direction),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Value {
    Update(Option<crate::updates::Action>),
    Region(crate::regions::Region),
    Effect(crate::peripherals::Fx),
    Input(Setting, u8),
    Display(Mode),
    Profile(usize),
    Device(Option<Id>),
}
pub(super) struct Menu {
    pub view: ContextMenu<Value>,
    pub bounds: Area,
    pub query: String,
    max_height: f32,
}

impl Choice {
    pub fn current(self, app: &App) -> Value {
        let s = app.settings;
        match self {
            Self::Updates => Value::Update(None),
            Self::Region => Value::Region(crate::regions::current(
                app.region,
                s.get(Setting::DateFormat),
            )),
            Self::Effect => Value::Effect(app.peripherals.panel.light.fx),
            Self::Input(k) => Value::Input(k, s.get(k)),
            Self::Profile => Value::Profile(app.network.profile),
            Self::Device(dir) => Value::Device(app.mixer.current(dir).map(|d| d.id)),
            _ => Value::Display(Mode::Select {
                width: s.width,
                height: s.height,
                rate: s.refresh_hz,
                scale: s.display.scale,
            }),
        }
    }

    pub fn label(self, app: &App, value: Value) -> String {
        match value {
            Value::Update(None) => "Update options".into(),
            Value::Update(Some(crate::updates::Action::Rescan)) => "Rescan drivers".into(),
            Value::Update(Some(a)) => a.label().into(),
            Value::Region(r) => r.name.into(),
            Value::Effect(fx) => format!("{fx:?}"),
            Value::Profile(i) => app
                .network
                .profiles()
                .get(i)
                .map_or_else(String::new, |p| p.name.clone()),
            Value::Device(id) => id
                .and_then(|id| app.mixer.channel(id))
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "Select device".into()),
            Value::Input(Setting::LockMinutes | Setting::SleepMinutes, n) => match n {
                0 => "Never".into(),
                1 => "1 minute".into(),
                _ => format!("{n} minutes"),
            },
            Value::Input(Setting::Layout, n) => senin_display::LAYOUTS[n as usize].0.into(),
            Value::Input(Setting::PointerSpeed, n) => {
                if n == 5 {
                    "Default".into()
                } else {
                    format!(
                        "{}% {}",
                        n.abs_diff(5) * 20,
                        if n < 5 { "slower" } else { "faster" }
                    )
                }
            }
            Value::Input(k, n) => {
                let (_, _, key) = Setting::SHORTCUTS.iter().find(|(s, ..)| *s == k).unwrap();
                let (shift, alt) = k.shortcut_modifiers(n);
                let modifier = if shift {
                    "Shift + "
                } else if alt {
                    "Alt + "
                } else {
                    ""
                };
                format!("Super + {modifier}{key}")
            }
            Value::Display(Mode::Select {
                width,
                height,
                rate,
                scale,
            }) => match self {
                Self::Resolution => format!("{width} × {height}"),
                Self::Rate => format!("{rate} Hz"),
                _ => format!("{scale}%"),
            },
            _ => unreachable!(),
        }
    }

    pub(super) fn values(self, app: &App) -> Vec<Value> {
        let s = app.settings;
        match self {
            Self::Input(k) if k.idle_index().is_some() => Setting::IDLE_MINUTES
                .into_iter()
                .map(|n| Value::Input(k, n))
                .collect(),
            Self::Input(k) => {
                let count = match k {
                    Setting::Layout => senin_display::LAYOUTS.len() as u8,
                    Setting::PointerSpeed => 11,
                    _ => 3,
                };
                (0..count).map(|n| Value::Input(k, n)).collect()
            }
            Self::Updates => [
                crate::updates::Action::Refresh,
                crate::updates::Action::Rescan,
            ]
            .map(|a| Value::Update(Some(a)))
            .to_vec(),
            Self::Region => crate::regions::REGIONS
                .iter()
                .copied()
                .map(Value::Region)
                .collect(),
            Self::Effect => app.peripherals.panel.device().map_or_else(Vec::new, |d| {
                d.kind
                    .effects()
                    .iter()
                    .copied()
                    .map(Value::Effect)
                    .collect()
            }),
            Self::Profile => (0..app.network.profiles().len())
                .map(Value::Profile)
                .collect(),
            Self::Device(dir) => app
                .mixer
                .devices
                .iter()
                .filter(|d| d.direction == Some(dir))
                .map(|d| Value::Device(Some(d.id)))
                .collect(),
            Self::Scale => [100, 125, 150, 175, 200]
                .into_iter()
                .filter(|&scale| senin_display::scale_fits((s.width, s.height), scale))
                .map(|scale| {
                    Value::Display(Mode::Select {
                        width: s.width,
                        height: s.height,
                        rate: s.refresh_hz,
                        scale,
                    })
                })
                .collect(),
            _ => {
                let mut modes = vec![(s.width, s.height, s.refresh_hz)];
                if let Some(path) = std::env::var_os(senin_display::DISPLAY_ENV) {
                    let path = std::path::PathBuf::from(path).with_extension("modes");
                    if let Ok(data) = std::fs::read_to_string(path) {
                        for line in data.lines() {
                            let mut fields = line.split_whitespace().map(str::parse::<u16>);
                            if let (Some(Ok(w)), Some(Ok(h)), Some(Ok(rate))) =
                                (fields.next(), fields.next(), fields.next())
                            {
                                if self == Self::Resolution || (w, h) == (s.width, s.height) {
                                    modes.push((w, h, rate));
                                }
                            }
                        }
                    }
                }
                if self == Self::Resolution {
                    modes.sort_by_key(|&(w, h, hz)| (w, h, hz.abs_diff(s.refresh_hz)));
                    modes.dedup_by_key(|m| (m.0, m.1));
                } else {
                    modes.sort_unstable();
                    modes.dedup();
                }
                modes
                    .into_iter()
                    .map(|(width, height, rate)| {
                        let mut scale = s.display.scale;
                        while scale > 100 && !senin_display::scale_fits((width, height), scale) {
                            scale -= 25;
                        }
                        Value::Display(Mode::Select {
                            width,
                            height,
                            rate,
                            scale,
                        })
                    })
                    .collect()
            }
        }
    }

    pub fn open(self, app: &App, layout: &Layout) -> Option<Menu> {
        let a = layout
            .controls
            .iter()
            .find(|(t, _)| *t == Target::Select(self))?
            .1;
        let values = self.values(app);
        if values.is_empty() {
            return None;
        }
        let current = self.current(app);
        let selected = values
            .iter()
            .position(|v| *v == current)
            .unwrap_or_default();
        let width = (a.w + 14.).max(if self == Self::Updates {
            208.
        } else if self == Self::Input(Setting::Layout) {
            235.
        } else {
            145.
        });
        let below = layout.height - 16. - a.y - a.h - 5.;
        let above = a.y - 63.;
        let height = above.max(below).clamp(46., 284.);
        let viewport = Area::new(
            (a.x + a.w - width).max(4.),
            58.,
            width.min(layout.width - 8.),
            height,
        );
        let mut view = ContextMenu::new(
            (viewport.x, 58.),
            values.into_iter().map(|v| MenuItem {
                label: self.label(app, v).into(),
                action: v,
                shortcut: "",
                icon: if self == Self::Updates {
                    if matches!(v, Value::Update(Some(crate::updates::Action::Refresh))) {
                        "updates"
                    } else {
                        "desk"
                    }
                } else if v == current {
                    "tick"
                } else {
                    "blank"
                },
                image: None,
                enabled: true,
                starts_group: false,
            }),
        );
        let mut bounds = view.bounds(viewport);
        if matches!(self, Self::Device(_) | Self::Profile | Self::Region) {
            // Keep long device names readable in narrow windows.
            bounds.w =
                a.w.max(if self == Self::Region { 305. } else { 250. })
                    .min(layout.width - layout.side - 24.);
            bounds.x = a.x + a.w - bounds.w;
        }
        bounds.h = 12. + ((bounds.h - 12.) / 34.).floor() * 34.;
        bounds.y = if bounds.h <= below {
            a.y + a.h + 5.
        } else {
            (a.y - bounds.h - 5.).max(58.)
        };
        view.select_index(selected);
        view.reveal_selected(bounds);
        Some(Menu {
            view,
            bounds,
            query: String::new(),
            max_height: bounds.h,
        })
    }
}

impl Menu {
    pub fn filter_regions(
        &mut self,
        key: senin_display::Key,
        current: crate::regions::Region,
    ) -> bool {
        use senin_display::{Key, NamedKey};
        match key {
            Key::Text(c) if !c.is_control() && self.query.len() < 64 => self.query.push(c),
            Key::Named(NamedKey::Backspace) => {
                self.query.pop();
            }
            _ => return false,
        }
        let query = self.query.trim().to_lowercase();
        let mut matches: Vec<_> = crate::regions::REGIONS
            .iter()
            .copied()
            .filter(|r| {
                r.name.to_lowercase().contains(&query) || r.code.eq_ignore_ascii_case(&query)
            })
            .collect();
        matches.sort_by_key(|r| {
            (
                !r.code.eq_ignore_ascii_case(&query),
                !r.name.to_lowercase().starts_with(&query),
            )
        });
        let selected = if query.is_empty() {
            matches
                .iter()
                .position(|r| *r == current)
                .unwrap_or_default()
        } else {
            0
        };
        let count = matches.len();
        self.view = ContextMenu::new(
            (self.bounds.x, self.bounds.y),
            matches.into_iter().map(|r| MenuItem {
                label: r.name.into(),
                action: Value::Region(r),
                shortcut: "",
                icon: if r == current { "tick" } else { "blank" },
                image: None,
                enabled: true,
                starts_group: false,
            }),
        );
        if count == 0 {
            self.view.push(MenuItem {
                label: "No regions found".into(),
                action: Value::Region(current),
                shortcut: "",
                icon: "",
                image: None,
                enabled: false,
                starts_group: false,
            });
        } else {
            self.view.select_index(selected);
        }
        self.bounds.h = self.max_height.min(12. + 34. * count.max(1) as f32);
        self.view.reveal_selected(self.bounds);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use senin_display::{Configure, Key, NamedKey};
    use senin_ui::MenuInput;

    #[test]
    fn opens_at_current_value_and_keeps_choices_inside_the_window() {
        let mut app = App::new();
        app.page = crate::Page::Input;
        app.settings.available = true;
        app.settings.set(Setting::Layout, 4);
        for (width, height) in [(480, 360), (707, 527)] {
            let layout = Layout::new(
                &app,
                Configure {
                    width,
                    height,
                    serial: 1,
                },
            );
            let mut menu = Choice::Input(Setting::Layout).open(&app, &layout).unwrap();
            assert!(menu.bounds.x >= 0. && menu.bounds.y >= 56.);
            assert!(menu.bounds.y + menu.bounds.h < height as f32);
            assert_eq!(menu.view.selected_label(), Some("German"));
            menu.view.key(Key::Named(NamedKey::Down));
            assert!(matches!(
                menu.view.key(Key::Named(NamedKey::Enter)),
                MenuInput::Activate(Value::Input(Setting::Layout, 5))
            ));
        }
    }
}
