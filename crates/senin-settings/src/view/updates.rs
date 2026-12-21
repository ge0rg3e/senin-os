use super::{divider, section_heading, App, Area, Canvas, Layout, Page, Palette, Target};
use crate::updates::Action;
use senin_software::{apt::Task, catalog::bytes, desktop::Status, drivers::Driver};

#[derive(Default)]
pub(super) struct Panel {
    pub start: usize,
    pub max_scroll: usize,
    sections: Vec<Section>,
    dialog: Option<Area>,
}

struct Section {
    name: &'static str,
    heading: Area,
    checking: Option<(Action, Area)>,
    card: Area,
    rows: Vec<(Item, Area)>,
}

enum Item {
    Installed,
    Previous,
    Summary,
    Package(usize),
    Driver(usize),
    DriverPackage(usize),
    Message(&'static str),
    Error,
}

impl Section {
    fn new(
        name: &'static str,
        a: Area,
        action: Action,
        enabled: bool,
        controls: &mut Vec<(Target, Area)>,
    ) -> Self {
        let mut heading = Area::new(a.x, a.y, a.w, 28.);
        let button = if action == Action::Refresh && a.w < 330. {
            Area::new(a.x, a.y + 32., a.w, 30.)
        } else {
            let w = match action {
                Action::Refresh => 166.,
                _ if a.w < 280. => 70.,
                _ => 82.,
            };
            heading.w -= w + 10.;
            Area::new(a.x + a.w - w, a.y, w, 28.)
        };
        if enabled {
            controls.push((Target::Update(action), button));
        }
        Self {
            name,
            heading,
            checking: (!enabled).then_some((action, button)),
            card: Area::new(a.x, button.y + button.h + 8., a.w, 0.),
            rows: vec![],
        }
    }

    fn next(&self) -> Area {
        Area {
            y: self.card.y + self.card.h + 16.,
            ..self.card
        }
    }

    fn row(
        &mut self,
        item: Item,
        height: f32,
        action: Option<Action>,
        controls: &mut Vec<(Target, Area)>,
    ) {
        let mut text = Area::new(
            self.card.x + 14.,
            self.card.y + self.card.h,
            self.card.w - 28.,
            height,
        );
        self.card.h += height;
        if let Some(action) = action {
            let w = match action {
                Action::Driver(_) => 144.,
                Action::UpgradeAll => 156.,
                _ => 91.,
            };
            let y = if self.card.w < 360. {
                self.card.h += 36.;
                text.y + height - 4.
            } else {
                text.w -= w + 12.;
                text.y + (height - 30.) / 2.
            };
            controls.push((
                Target::Update(action),
                Area::new(self.card.x + self.card.w - w - 12., y, w, 30.),
            ));
        }
        self.rows.push((item, text));
    }
}

impl Panel {
    pub fn new(app: &App, a: Area, controls: &mut Vec<(Target, Area)>) -> Self {
        if app.page != Page::Updates {
            return Self::default();
        }
        let u = &app.updates;
        let idle = u.running().is_none();
        let mut system = Section::new("System updates", a, Action::Refresh, !u.busy(), controls);
        system.row(
            Item::Installed,
            if a.w < 360. { 96. } else { 78. },
            (idle && matches!(u.desktop.status, Status::Available(_)))
                .then_some(Action::InstallDesktop),
            controls,
        );
        if u.desktop.previous.is_some() {
            system.row(
                Item::Previous,
                58.,
                (idle && u.desktop.can_check()).then_some(Action::Rollback),
                controls,
            );
        }

        if u.running()
            .is_some_and(|task| !task.is_desktop() && !matches!(task, Task::Refresh))
        {
            system.row(Item::Message("Continue in Terminal"), 48., None, controls);
        } else if u.error.is_some() {
            system.row(Item::Error, 68., None, controls);
        }
        if matches!(u.running(), Some(Task::Refresh)) {
            system.row(
                Item::Message("Refreshing package lists…"),
                50.,
                None,
                controls,
            );
        } else if u.loading() || u.system.is_empty() {
            let message = if u.loading() {
                "Reading package lists…"
            } else if u.package_error {
                "Could not read package lists"
            } else {
                "No pending package updates"
            };
            system.row(Item::Message(message), 50., None, controls);
        } else {
            if u.system.len() > 1 {
                system.row(
                    Item::Summary,
                    52.,
                    idle.then_some(Action::UpgradeAll),
                    controls,
                );
            }
            for i in 0..u.system.len() {
                system.row(
                    Item::Package(i),
                    58.,
                    idle.then_some(Action::Upgrade(i)),
                    controls,
                );
            }
        }

        let mut drivers = Section::new(
            "Drivers",
            system.next(),
            Action::Rescan,
            idle && !u.scanning(),
            controls,
        );
        if u.scanning() || u.cards.is_empty() {
            let message = if u.scanning() {
                "Scanning graphics hardware…"
            } else if u.scan_error {
                "Could not scan graphics hardware"
            } else {
                "No graphics adapters detected"
            };
            drivers.row(Item::Message(message), 50., None, controls);
        } else {
            for (i, card) in u.cards.iter().enumerate() {
                let action = (idle && card.install.is_some()).then_some(Action::Driver(i));
                let width = a.w
                    - 28.
                    - if action.is_some() && a.w >= 360. {
                        156.
                    } else {
                        0.
                    };
                let lines = (card.status.chars().count() as f32 * 7. / width.max(1.))
                    .ceil()
                    .max(1.);
                drivers.row(Item::Driver(i), 62. + 17. * lines, action, controls);
            }
        }
        if !u.loading() {
            for i in 0..u.driver_packages.len() {
                drivers.row(
                    Item::DriverPackage(i),
                    96.,
                    idle.then_some(Action::UpgradeDriver(i)),
                    controls,
                );
            }
        }

        let max_scroll = (drivers.card.y + drivers.card.h - a.y - a.h).ceil().max(0.) as usize;
        let start = if u.jump_to_drivers {
            (drivers.heading.y - a.y) as usize
        } else {
            u.scroll
        }
        .min(max_scroll);
        let mut sections = vec![system, drivers];
        for section in &mut sections {
            section.heading.y -= start as f32;
            section.card.y -= start as f32;
            if let Some((_, area)) = &mut section.checking {
                area.y -= start as f32;
            }
            for (_, area) in &mut section.rows {
                area.y -= start as f32;
            }
        }
        let dialog = if u.confirm.is_some() {
            controls.clear();
            let width = a.w.min(390.);
            let area = Area::new(
                a.x + (a.w - width) / 2.,
                a.y + (a.h - 158.) / 2.,
                width,
                158.,
            );
            let w = ((width - 36.) / 2.).min(102.);
            for (action, offset) in [(Action::Cancel, w + 8.), (Action::Confirm, 0.)] {
                controls.push((
                    Target::Update(action),
                    Area::new(area.x + width - w - 14. - offset, area.y + 112., w, 32.),
                ));
            }
            Some(area)
        } else {
            for (_, b) in controls {
                b.y -= start as f32;
            }
            None
        };
        Self {
            start,
            max_scroll,
            sections,
            dialog,
        }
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
        let visible =
            |area: Area| area.y + area.h >= senin_ui::HEADER_HEIGHT && area.y < layout.height;
        for section in &self.sections {
            if visible(section.heading) {
                section_heading(c, p, section.heading, section.name);
            }
            if let Some((action, area)) = section.checking {
                let status = match action {
                    Action::Refresh if matches!(u.running(), None | Some(Task::Refresh)) => {
                        "Checking…"
                    }
                    Action::Rescan if u.scanning() => "Scanning…",
                    _ => "",
                };
                if visible(area) {
                    c.text(area, status, 12., p.muted, false, true);
                }
            }
            if !visible(section.card) {
                continue;
            }
            c.fill(section.card, 14., p.card);
            c.outline_alpha(section.card, 14., p.text, 18);
            for (i, (item, area)) in section.rows.iter().enumerate() {
                if !visible(*area) {
                    continue;
                }
                if i > 0 {
                    divider(
                        c,
                        p,
                        Area {
                            y: area.y,
                            ..section.card
                        },
                    );
                }
                item.paint(c, app, p, *area);
            }
        }
        if self.max_scroll > 0 {
            let h = layout.height - 60.;
            let thumb = (h * h / (h + self.max_scroll as f32)).max(24.);
            let y = 50. + (h - thumb) * self.start as f32 / self.max_scroll as f32;
            c.fill_alpha(Area::new(layout.width - 8., y, 4., thumb), 2., p.muted, 140);
        }
        if let (Some(task), Some(area)) = (&u.confirm, self.dialog) {
            c.fill_alpha(
                Area::new(
                    layout.side + 1.,
                    senin_ui::HEADER_HEIGHT,
                    layout.width - layout.side - 1.,
                    layout.height - senin_ui::HEADER_HEIGHT,
                ),
                0.,
                0,
                104,
            );
            c.fill(area, 14., p.side);
            c.outline_alpha(area, 14., p.text, 36);
            let line = |y, h| Area::new(area.x + 14., area.y + y, area.w - 28., h);
            let title = task.title();
            if c.label_width(&title, 14.) > area.w - 36. {
                paragraph(c, line(10., 36.), &title, p.text);
            } else {
                c.text(line(12., 24.), &title, 14., p.text, true, false);
            }
            let hint = if task.is_desktop() {
                "Authorize in Terminal. Sign out and back in to apply the change."
            } else {
                "Review the packages in Terminal and authorize the change."
            };
            paragraph(c, line(48., 58.), hint, p.muted);
        }
        for &(target, b) in &layout.controls {
            let Target::Update(action) = target else {
                continue;
            };
            if !visible(b) {
                continue;
            }
            let active = hover == Some(target) || app.focus == Some(target);
            let label = match action {
                Action::Driver(i) => match u.cards[i].install {
                    Some(Driver::Detector) => "Set up detection",
                    _ => "Install driver",
                },
                Action::Confirm => u.confirm.as_ref().unwrap().label(),
                _ => action.label(),
            };
            c.fill(b, 9., if active { p.hover } else { p.field });
            if active {
                c.outline_alpha(b, 9., p.blue, 190);
            }
            let primary = !matches!(action, Action::Cancel | Action::Rollback | Action::Rescan);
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
        if self.start > 0 {
            // Clip both labels and buttons below the fixed title bar.
            c.fill(
                Area::new(
                    layout.side + 1.,
                    0.,
                    layout.width - layout.side - 1.,
                    senin_ui::HEADER_HEIGHT,
                ),
                0.,
                p.main,
            );
        }
    }
}

impl Item {
    fn paint(&self, c: &mut Canvas, app: &App, p: &Palette, a: Area) {
        let u = &app.updates;
        let line = |dy, h| Area::new(a.x, a.y + dy, a.w, h);
        let (title, detail, notes) = match *self {
            Self::Installed => (
                "Senin Desktop",
                u.desktop.version.as_deref().unwrap_or("Unavailable"),
                u.desktop.description(),
            ),
            Self::Previous => (
                "Previous desktop version",
                u.desktop.previous.as_deref().unwrap_or_default(),
                String::new(),
            ),
            Self::Driver(i) => {
                let card = &u.cards[i];
                (
                    card.name.as_str(),
                    card.detail.as_str(),
                    card.status.clone(),
                )
            }
            Self::Package(i) | Self::DriverPackage(i) => {
                let driver = matches!(self, Self::DriverPackage(_));
                let package = if driver {
                    &u.driver_packages[i]
                } else {
                    &u.system[i]
                };
                let detail = format!(
                    "{} → {}",
                    package.installed.as_deref().unwrap_or_default(),
                    package.version
                );
                c.text(line(8., 20.), &package.id, 12.5, p.text, false, false);
                c.text(line(28., 19.), &detail, 12., p.muted, false, false);
                if driver {
                    paragraph(c, line(50., 38.), &package.description, p.muted);
                }
                return;
            }
            Self::Summary => {
                let summary = format!(
                    "{} package updates · {}",
                    u.system.len(),
                    bytes(u.system.iter().map(|p| p.size).sum())
                );
                c.text(a, &summary, 12.5, p.text, false, false);
                return;
            }
            Self::Message(msg) => {
                c.text(a, msg, 12.5, p.muted, false, false);
                return;
            }
            Self::Error => {
                paragraph(
                    c,
                    line(9., 52.),
                    u.error.as_deref().unwrap_or_default(),
                    p.blue,
                );
                return;
            }
        };
        c.text(line(8., 20.), title, 12.5, p.text, false, false);
        c.text(line(28., 19.), detail, 12., p.muted, false, false);
        if !notes.is_empty() {
            paragraph(c, line(50., a.h - 56.), &notes, p.muted);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use senin_display::Configure;

    fn sample() -> App {
        let mut app = App::new();
        app.page = Page::Updates;
        app.updates.desktop.status = Status::Available("2.0.0".into());
        app.updates.desktop.previous = Some("1.0.0".into());
        app.updates.cards.push(senin_software::drivers::Card {
            name: "Graphics".into(),
            detail: "PCI".into(),
            status: "Available".into(),
            install: Some(Driver::Intel),
        });
        app
    }

    #[test]
    fn all_sections_share_one_page_and_controls_scroll_into_view() {
        let fonts = senin_ui::Fonts::load().unwrap();
        for (width, height) in [(376, 285), (707, 527), (1200, 800)] {
            let mut app = sample();
            let config = Configure {
                width,
                height,
                serial: 1,
            };
            let layout = Layout::new(&app, config);
            assert_eq!(layout.updates.max_scroll > 0, height == 285);
            let sections = &layout.updates.sections;
            assert_eq!(sections.len(), 2);
            assert_eq!(sections[0].name, "System updates");
            assert_eq!(sections[1].name, "Drivers");
            assert!(matches!(
                sections[0].rows.as_slice(),
                [
                    (Item::Installed, _),
                    (Item::Previous, _),
                    (Item::Message(_), _)
                ]
            ));
            assert_eq!(
                layout
                    .controls
                    .iter()
                    .filter(|(t, _)| *t == Target::Update(Action::Refresh))
                    .count(),
                1
            );
            for action in [
                Action::Refresh,
                Action::InstallDesktop,
                Action::Rollback,
                Action::Rescan,
                Action::Driver(0),
            ] {
                let target = Target::Update(action);
                app.focus = Some(target);
                app.reveal_focused(&Layout::new(&app, config));
                let layout = Layout::new(&app, config);
                let (_, b) = layout.controls.iter().find(|(t, _)| *t == target).unwrap();
                assert!(b.x >= layout.side && b.x + b.w <= width as f32);
                assert!(b.y >= senin_ui::HEADER_HEIGHT && b.y + b.h <= height as f32);
                assert!(layout.hit((b.x + b.w / 2., b.y + b.h / 2.)) == Some(target));
            }
            let layout = Layout::new(&app, config);
            super::super::paint(
                &app,
                &fonts,
                &layout,
                tiny_skia::Pixmap::new(width, height).unwrap(),
            );
        }
    }

    #[test]
    fn clipped_controls_and_background_actions_do_not_receive_clicks() {
        let mut app = sample();
        let config = Configure {
            width: 376,
            height: 285,
            serial: 1,
        };
        app.updates.scroll = 52;
        let layout = Layout::new(&app, config);
        let b = layout.controls[0].1;
        assert!(layout.hit((b.x + 10., 38.)).is_none());
        assert!(layout.hit((b.x + 10., 48.)) == Some(Target::Update(Action::Refresh)));
        app.updates.jump_to_drivers = true;
        let layout = Layout::new(&app, config);
        assert!(layout.update_start() > 0);
        let (_, driver) = layout.controls.last().unwrap();
        assert!(driver.y + driver.h <= layout.height);
        app.updates.activate(Action::Driver(0));
        let confirm = Layout::new(&app, config);
        assert_eq!(confirm.controls.len(), 2);
        assert!(confirm
            .controls
            .iter()
            .all(|(t, _)| matches!(t, Target::Update(Action::Confirm | Action::Cancel))));
        app.updates.activate(Action::Cancel);
        assert_eq!(
            layout.update_start(),
            Layout::new(&app, config).update_start()
        );
    }
}
