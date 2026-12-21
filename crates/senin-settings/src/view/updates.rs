use super::{App, Area, Canvas, Layout, Page, Palette, Target};
use crate::updates::{Action, Group, Updates};
use senin_software::{apt::Task, catalog::bytes, desktop::Status, drivers::Driver};

#[derive(Default)]
pub(super) struct Panel {
    pub start: usize,
    end: usize,
    total: usize,
    row_h: f32,
}

fn item_count(u: &Updates) -> usize {
    match u.group {
        Group::Overview => 3,
        Group::Desktop => 1 + usize::from(u.desktop.previous.is_some() && u.desktop.can_check()),
        Group::System => u.system.len(),
        Group::Drivers => u.cards.len() + u.driver_packages.len(),
    }
}

fn action_for(u: &Updates, i: usize) -> Option<Action> {
    if u.group == Group::Overview {
        return Some(Action::Open(
            [Group::Desktop, Group::System, Group::Drivers][i],
        ));
    }
    if u.running().is_some() {
        return None;
    }
    match u.group {
        Group::Desktop if i == 1 => Some(Action::Rollback),
        Group::Desktop if matches!(u.desktop.status, Status::Available(_)) => {
            Some(Action::InstallDesktop)
        }
        Group::Drivers if i < u.cards.len() => {
            (!u.scanning() && u.cards[i].install.is_some()).then_some(Action::Driver(i))
        }
        Group::Drivers if !u.loading() => Some(Action::Upgrade(Some(i - u.cards.len()))),
        Group::System if !u.loading() => Some(Action::Upgrade(Some(i))),
        _ => None,
    }
}

impl Panel {
    pub fn new(app: &App, a: Area, controls: &mut Vec<(Target, Area)>) -> Self {
        let mut panel = Self::default();
        if app.page != Page::Updates {
            return panel;
        }
        let u = &app.updates;
        let right = a.x + a.w;
        let add =
            |controls: &mut Vec<_>, action, area| controls.push((Target::Update(action), area));
        if u.confirm.is_some() {
            let w = ((a.w - 32.) / 2.).min(102.);
            add(
                controls,
                Action::Cancel,
                Area::new(right - w * 2. - 20., a.y + 124., w, 32.),
            );
            add(
                controls,
                Action::Confirm,
                Area::new(right - w - 12., a.y + 124., w, 32.),
            );
            return panel;
        }
        let overview = u.group == Group::Overview;
        if !overview {
            add(
                controls,
                Action::Open(Group::Overview),
                Area::new(a.x, a.y, 32., 32.),
            );
        }
        let tool = match u.group {
            Group::Overview if !u.busy() => {
                Some((Action::Refresh, if a.w < 330. { 78. } else { 156. }))
            }
            Group::Desktop if u.running().is_none() && u.desktop.can_check() => {
                Some((Action::CheckDesktop, 78.))
            }
            Group::Drivers if !u.scanning() && u.running().is_none() => Some((Action::Rescan, 78.)),
            Group::System if !u.loading() && !u.system.is_empty() && u.running().is_none() => {
                Some((Action::Upgrade(None), 100.))
            }
            _ => None,
        };
        if let Some((action, w)) = tool {
            add(controls, action, Area::new(right - w, a.y, w, 32.));
        }
        let total = item_count(u);
        let space = a.h - 48.;
        let preferred = match u.group {
            Group::Overview => 98.,
            Group::Desktop if a.w < 330. => 145.,
            Group::Desktop => 110.,
            Group::System => {
                if a.w < 330. {
                    94.
                } else {
                    68.
                }
            }
            Group::Drivers => {
                if a.w < 330. {
                    190.
                } else {
                    150.
                }
            }
        };
        let paging = !overview && total > 1 && total as f32 * preferred > space;
        let available = space
            - if paging || u.error.is_some() || u.running().is_some() {
                34.
            } else {
                0.
            };
        let capacity = if overview {
            3
        } else {
            (available / preferred).floor().max(1.) as usize
        };
        panel.row_h = (available / capacity as f32).min(preferred).floor();
        panel.total = total;
        panel.start = u.scroll.min(total.saturating_sub(capacity));
        panel.end = (panel.start + capacity).min(total);
        for i in panel.start..panel.end {
            let Some(action) = action_for(u, i) else {
                continue;
            };
            let row = panel.area(a, i);
            let area = if overview {
                row
            } else {
                let w = if matches!(action, Action::Driver(_)) {
                    144.
                } else {
                    90.
                };
                let y = if a.w < 330. || u.group == Group::Drivers {
                    row.y + row.h - 39.
                } else {
                    row.y + (row.h - 30.) / 2.
                };
                Area::new(right - w - 12., y, w, 30.)
            };
            add(controls, action, area);
        }
        for (next, enabled, x) in [
            (false, panel.start > 0, right - 70.),
            (true, panel.end < total, right - 32.),
        ] {
            if enabled {
                controls.push((Target::Next(next), Area::new(x, a.y + a.h - 30., 32., 28.)));
            }
        }
        panel
    }

    fn area(&self, a: Area, i: usize) -> Area {
        Area::new(
            a.x,
            a.y + 44. + (i - self.start) as f32 * self.row_h,
            a.w,
            self.row_h - 8.,
        )
    }

    pub fn paint(
        &self,
        c: &mut Canvas,
        app: &App,
        layout: &Layout,
        p: &Palette,
        hover: Option<Target>,
    ) {
        let u = &app.updates;
        let a = Area::new(layout.card.x, 50., layout.card.w, layout.height - 60.);
        let rect = |dx, dy, w, h| Area::new(a.x + dx, a.y + dy, w, h);
        let overview = u.group == Group::Overview;
        if let Some(task) = &u.confirm {
            let area = rect(0., 0., a.w, 170.);
            c.fill(area, 14., p.side);
            if c.label_width(&task.title(), 15.) > a.w - 28. {
                paragraph(c, rect(14., 10., a.w - 28., 40.), &task.title(), p.text);
            } else {
                c.text(
                    rect(14., 10., a.w - 28., 26.),
                    &task.title(),
                    14.,
                    p.text,
                    true,
                    false,
                );
            }
            let hint = if task.is_desktop() {
                "Authorize in Terminal. Sign out and back in to apply the change."
            } else {
                "Review the packages in Terminal and authorize the change."
            };
            paragraph(c, rect(14., 52., a.w - 28., 66.), hint, p.muted);
        } else {
            let left = if overview { 0. } else { 40. };
            let right = layout
                .controls
                .iter()
                .find(|(_, b)| b.y == a.y && b.x > a.x)
                .map_or(a.w, |(_, b)| b.x - a.x - 8.);
            let title = if overview {
                if u.running()
                    .is_some_and(|task| !matches!(task, Task::Refresh))
                {
                    "System updates"
                } else if u.busy() {
                    "Checking for updates…"
                } else {
                    "System updates"
                }
            } else {
                u.group.title()
            };
            c.text(
                rect(left, 0., right - left, 32.),
                title,
                14.,
                p.text,
                true,
                false,
            );
            for i in self.start..self.end {
                let area = self.area(a, i);
                let target = action_for(u, i).map(Target::Update);
                let highlighted =
                    overview && target.is_some() && (hover == target || app.focus == target);
                c.fill(area, 13., if highlighted { p.hover } else { p.side });
                c.outline_alpha(area, 13., p.text, 18);
                if overview {
                    overview_row(c, u, p, area, i);
                } else {
                    detail_row(c, u, p, area, i, target.is_some());
                }
            }
            if self.total == 0 {
                let text = summary(u, u.group);
                c.text(rect(0., 54., a.w, 36.), &text, 13., p.muted, false, false);
            }
            let status = match u.running() {
                Some(Task::Refresh) => "Refreshing package lists…".into(),
                Some(_) => "Continue in Terminal".into(),
                None if u.error.is_some() => u.error.clone().unwrap(),
                None if self.start > 0 || self.end < self.total => {
                    format!("{}–{} of {}", self.start + 1, self.end, self.total)
                }
                None if overview && a.h > 375. => "Find application updates in App Center.".into(),
                _ => String::new(),
            };
            let bottom = if overview && a.h > 375. {
                44. + self.row_h * 3. + 4.
            } else {
                a.h - 30.
            };
            let width = if self.start > 0 || self.end < self.total {
                a.w - 75.
            } else {
                a.w
            };
            c.text(
                rect(0., bottom, width, 28.),
                &status,
                12.,
                if u.error.is_some() { p.blue } else { p.muted },
                false,
                false,
            );
        }
        for &(target, b) in &layout.controls {
            let active = hover == Some(target) || app.focus == Some(target);
            if let Target::Update(Action::Open(group)) = target {
                if group != Group::Overview {
                    if app.focus == Some(target) {
                        c.outline_alpha(b, 13., p.blue, 240);
                    }
                    continue;
                }
            }
            c.fill(b, 9., if active { p.hover } else { p.field });
            if active {
                c.outline_alpha(b, 9., p.blue, 190);
            }
            match target {
                Target::Next(forward) => c.icon(
                    b.x + 16.,
                    b.y + 14.,
                    16.,
                    if forward { "right" } else { "left" },
                    p.text,
                ),
                Target::Update(Action::Open(_)) => {
                    c.icon(b.x + 16., b.y + 16., 16., "left", p.text)
                }
                Target::Update(action) => {
                    let label = match action {
                        Action::Refresh if a.w < 330. => "Check",
                        Action::Driver(i) => match u.cards[i].install {
                            Some(Driver::Detector) => "Set up detection",
                            Some(Driver::NvidiaVulkan) => "Install Vulkan",
                            _ => "Install driver",
                        },
                        Action::Confirm => u.confirm.as_ref().unwrap().label(),
                        _ => action.label(),
                    };
                    let primary = !matches!(action, Action::Cancel | Action::Rollback);
                    if primary {
                        c.fill_alpha(b, 9., p.blue, 28);
                    }
                    c.text(
                        b,
                        label,
                        12.5,
                        if primary { p.blue } else { p.text },
                        true,
                        true,
                    );
                }
                _ => {}
            }
        }
    }
}

fn summary(u: &Updates, group: Group) -> String {
    match group {
        Group::Desktop => u.desktop.description(),
        Group::System if u.loading() => "Reading package lists…".into(),
        Group::System if u.package_error => "Could not read package lists".into(),
        Group::System if u.system.is_empty() => "No updates in the local index".into(),
        Group::System => format!(
            "{} available · {}",
            u.system.len(),
            bytes(u.system.iter().map(|p| p.size).sum())
        ),
        Group::Drivers if u.scanning() => "Scanning graphics hardware…".into(),
        Group::Drivers if u.scan_error => "Could not scan graphics hardware".into(),
        Group::Drivers if u.driver_packages.len() == 1 => "1 package update available".into(),
        Group::Drivers if !u.driver_packages.is_empty() => {
            format!("{} package updates available", u.driver_packages.len())
        }
        Group::Drivers if u.cards.iter().any(|c| c.install.is_some()) => {
            "Recommended drivers available".into()
        }
        Group::Drivers if u.cards.is_empty() => "No graphics adapters detected".into(),
        Group::Drivers => "No additional drivers recommended".into(),
        _ => String::new(),
    }
}

fn overview_row(c: &mut Canvas, u: &Updates, p: &Palette, a: Area, i: usize) {
    let (group, icon) = [
        (Group::Desktop, "desk"),
        (Group::System, "package"),
        (Group::Drivers, "activity"),
    ][i];
    let cy = a.y + a.h / 2.;
    let mut x = a.x + 14.;
    if a.w > 290. {
        c.fill_alpha(Area::new(x, cy - 20., 40., 40.), 12., p.blue, 26);
        c.icon(x + 20., cy, 21., icon, p.blue);
        x += 54.;
    }
    let w = a.x + a.w - x - 35.;
    c.text(
        Area::new(x, cy - 22., w, 22.),
        group.title(),
        14.,
        p.text,
        true,
        false,
    );
    let detail = match group {
        Group::Desktop if w < 230. && u.desktop.status == Status::Failed => {
            "Update check failed".into()
        }
        Group::System if w < 230. && !u.loading() && !u.package_error && u.system.is_empty() => {
            "No pending updates".into()
        }
        Group::Drivers
            if w < 230. && !u.scanning() && u.cards.iter().any(|c| c.install.is_some()) =>
        {
            "Drivers available".into()
        }
        _ => summary(u, group),
    };
    c.text(
        Area::new(x, cy, w, 21.),
        &detail,
        12.5,
        p.muted,
        false,
        false,
    );
    c.icon(a.x + a.w - 21., cy, 16., "right", p.muted);
}

fn detail_row(c: &mut Canvas, u: &Updates, p: &Palette, a: Area, i: usize, action: bool) {
    let driver = u.group == Group::Drivers;
    let (title, detail, notes) = match u.group {
        Group::Desktop if i == 0 => (
            "Installed version".into(),
            u.desktop
                .version
                .clone()
                .unwrap_or_else(|| "Unavailable".into()),
            u.desktop.description(),
        ),
        Group::Desktop => (
            "Previous version".into(),
            u.desktop.previous.clone().unwrap_or_default(),
            String::new(),
        ),
        Group::Drivers if i < u.cards.len() => {
            let card = &u.cards[i];
            (card.name.clone(), card.detail.clone(), card.status.clone())
        }
        _ => {
            let package = &u.listed()[if driver { i - u.cards.len() } else { i }];
            (
                package.id.clone(),
                format!(
                    "{} → {}",
                    package.installed.as_deref().unwrap_or_default(),
                    package.version
                ),
                if driver {
                    package.description.clone()
                } else {
                    String::new()
                },
            )
        }
    };
    let stacked = action && (driver || a.w < 330.);
    let w = if action && !stacked {
        a.w - 130.
    } else {
        a.w - 26.
    };
    let text = |dy, h| Area::new(a.x + 13., a.y + dy, w, h);
    c.text(text(7., 23.), &title, 13., p.text, true, false);
    c.text(text(29., 19.), &detail, 12., p.muted, false, false);
    paragraph(
        c,
        text(51., a.h - 54. - if stacked { 40. } else { 0. }),
        &notes,
        p.muted,
    );
}

fn paragraph(c: &mut Canvas, area: Area, text: &str, color: u32) {
    let mut line = String::new();
    let mut b = Area::new(area.x, area.y, area.w, 17.);
    for word in text.split_whitespace() {
        let next = if line.is_empty() {
            word.into()
        } else {
            format!("{line} {word}")
        };
        if c.label_width(&next, 12.) > area.w && b.y + 34. <= area.y + area.h {
            c.text(b, &line, 12., color, false, false);
            line = word.into();
            b.y += 17.;
        } else {
            line = next;
        }
    }
    if area.h >= 17. {
        c.text(b, &line, 12., color, false, false);
    }
}

#[test]
fn updates_fit_and_only_show_actions_for_the_selected_group() {
    use senin_display::Configure;
    let mut app = App::new();
    app.page = Page::Updates;
    app.updates.package_error = true;
    app.updates.desktop.status = Status::Available("2.0.0".into());
    app.updates.desktop.previous = Some("1.0.0".into());
    app.updates.cards.push(senin_software::drivers::Card {
        name: "Graphics".into(),
        detail: "PCI".into(),
        status: "Available".into(),
        install: Some(Driver::Intel),
    });
    let fonts = senin_ui::Fonts::load().unwrap();
    for (width, height) in [(376, 285), (707, 527), (1200, 800)] {
        let config = Configure {
            width,
            height,
            serial: 1,
        };
        for group in [
            Group::Overview,
            Group::Desktop,
            Group::System,
            Group::Drivers,
        ] {
            app.updates.open(group);
            let layout = Layout::new(&app, config);
            let has = |action| {
                layout
                    .controls
                    .iter()
                    .any(|(target, _)| *target == Target::Update(action))
            };
            assert_eq!(has(Action::InstallDesktop), group == Group::Desktop);
            assert_eq!(has(Action::Driver(0)), group == Group::Drivers);
            assert_eq!(has(Action::Open(Group::System)), group == Group::Overview);
            for (target, b) in &layout.controls {
                assert!(b.x >= layout.side && b.x + b.w <= width as f32);
                assert!(b.y >= senin_ui::HEADER_HEIGHT && b.y + b.h <= height as f32);
                assert!(layout.hit((b.x + b.w / 2., b.y + b.h / 2.)) == Some(*target));
            }
            super::paint(
                &app,
                &fonts,
                &layout,
                tiny_skia::Pixmap::new(width, height).unwrap(),
            );
        }
    }
}
