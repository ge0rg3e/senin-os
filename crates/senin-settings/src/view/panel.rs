use super::{divider, label, symbols, App, Area, Canvas, Page, Palette, Target};
use crate::services::{Services, TYPES};

const HEADER: f32 = 76.;
const ROW: f32 = 60.;
const LIST: f32 = HEADER + 42.;

struct Item {
    title: String,
    detail: String,
    action: Option<Target>,
    eject: Option<usize>,
    volume: bool,
    selected: bool,
    category: Option<usize>,
}

#[derive(Default)]
pub(super) struct Panel {
    items: Vec<Item>,
    pub(super) start: usize,
    capacity: usize,
}

impl Panel {
    pub fn new(app: &App, width: f32, height: f32) -> Self {
        if !app.page.service() || app.services.busy() {
            return Self::default();
        }
        let services = &app.services;
        let items = if app.page == Page::Defaults && !services.unavailable {
            applications(services)
        } else if app.page == Page::Sound {
            services
                .rows
                .iter()
                .enumerate()
                .map(|(i, entry)| Item {
                    title: entry.title.clone(),
                    detail: entry.detail.clone(),
                    action: Some(Target::Service(Some(i))),
                    volume: true,
                    eject: None,
                    selected: false,
                    category: None,
                })
                .collect()
        } else {
            devices(services, width)
        };
        let capacity = ((height - 94. - LIST - 34.) / ROW).floor().max(1.) as usize;
        let start = services.offset.min(items.len().saturating_sub(capacity));
        Self {
            items,
            start,
            capacity,
        }
    }

    fn visible(&self) -> impl ExactSizeIterator<Item = &Item> {
        self.items.iter().skip(self.start).take(self.capacity)
    }

    pub fn height(&self) -> f32 {
        if self.items.is_empty() {
            HEADER
        } else {
            LIST + ROW * self.visible().len() as f32
        }
    }

    pub fn controls(&self, app: &App, card: Area, controls: &mut Vec<(Target, Area)>) {
        if app.services.busy() {
            return;
        }
        let right = card.x + card.w - 14.;
        controls.push((
            Target::Service(None),
            Area::new(right - 78., card.y + 24., 78., 28.),
        ));
        for (i, item) in self.visible().enumerate() {
            let y = card.y + LIST + i as f32 * ROW + 16.;
            if item.volume {
                if let Some(Target::Service(Some(base))) = item.action {
                    let w = (card.w * 0.26).clamp(64., 90.);
                    controls.push((
                        Target::Service(Some(base)),
                        Area::new(right - w - 78., y, 70., 30.),
                    ));
                    controls.push((
                        Target::Select(crate::select::Choice::Volume(base)),
                        Area::new(right - w, y, w, 30.),
                    ));
                }
                continue;
            }
            if let Some(target) = item.action {
                controls.push((
                    target,
                    Area::new(right - button_width(card), y, button_width(card), 28.),
                ));
            }
            if let Some(eject) = item.eject {
                controls.push((
                    Target::Service(Some(eject)),
                    Area::new(right - button_width(card) - 84., y, 76., 28.),
                ));
            }
        }
        if self.start > 0 {
            controls.push((
                Target::Next(false),
                Area::new(right - 58., card.y + HEADER + 8., 26., 26.),
            ));
        }
        if self.start + self.capacity < self.items.len() {
            controls.push((
                Target::Next(true),
                Area::new(right - 26., card.y + HEADER + 8., 26., 26.),
            ));
        }
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, app: &App, card: Area, p: &Palette) {
        let (heading, hint, group) = summary(app, self.items.is_empty());
        let header = Area::new(card.x, card.y, card.w, HEADER);
        canvas.fill(header, 14., p.card);
        canvas.outline_alpha(header, 14., p.text, 18);
        let mut text = header;
        if card.w >= 350. {
            let name = match app.page {
                Page::Users => "user",
                Page::Printers => "print",
                Page::Defaults => "apps",
                Page::Sound => "vol",
                Page::Bluetooth => "blue",
                _ => "disk",
            };
            let badge = Area::new(card.x + 16., card.y + 18., 40., 40.);
            canvas.fill_alpha(badge, 12., p.blue, 26);
            canvas.icon(badge.x + 20., badge.y + 20., 22., name, p.blue);
            text.x += 54.;
            text.w -= 54.;
        }
        label(
            canvas,
            p,
            text,
            if app.services.busy() { 0. } else { 86. },
            heading,
            hint,
        );
        if self.items.is_empty() {
            return;
        }
        canvas.text(
            Area::new(
                card.x + 3.,
                card.y + HEADER + 3.,
                (card.w - 86.).max(0.),
                39.,
            ),
            group,
            12.,
            p.muted,
            true,
            false,
        );
        let top = card.y + LIST;
        let list = Area::new(card.x, top, card.w, card.h - LIST);
        canvas.fill(list, 14., p.card);
        canvas.outline_alpha(list, 14., p.text, 18);
        for (i, item) in self.visible().enumerate() {
            let mut row = Area::new(card.x, top + i as f32 * ROW, card.w, ROW);
            if i > 0 {
                divider(canvas, p, row);
            }
            if let Some(kind) = item.category {
                if card.w >= 320. {
                    symbols::category(canvas, kind, row.x + 16., row.y + 18.);
                    row.x += 36.;
                    row.w -= 36.;
                }
            }
            if item.selected {
                let area = Area::new(row.x + row.w - 88., row.y + 18., 74., 24.);
                canvas.fill_alpha(area, 12., p.blue, 35);
                canvas.text(area, "Default", 12., p.text, true, true);
            }
            let reserve = if item.volume {
                (card.w * 0.26).clamp(64., 90.) + 78.
            } else if item.eject.is_some() {
                button_width(card) + 84.
            } else if item.action.is_some() || item.selected {
                button_width(card)
            } else {
                0.
            };
            label(canvas, p, row, reserve, &item.title, &item.detail);
        }
    }
}

fn button_width(card: Area) -> f32 {
    if card.w < 270. {
        78.
    } else {
        96.
    }
}

fn devices(services: &Services, width: f32) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for (i, row) in services.rows.iter().enumerate() {
        if width >= 380. && i > 0 && services.rows[i - 1].shares_drive(row) {
            if let Some(previous) = items.last_mut() {
                previous.eject = Some(i);
                continue;
            }
        }
        let selected = row.button == "Default";
        items.push(Item {
            title: row.title.clone(),
            detail: row.detail.clone(),
            action: (!selected).then_some(Target::Service(Some(i))),
            selected,
            eject: None,
            volume: false,
            category: None,
        });
    }
    items
}

fn applications(services: &Services) -> Vec<Item> {
    let mut items = Vec::new();
    for (kind, (title, _)) in TYPES.iter().enumerate() {
        let choices: Vec<_> = services
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let (k, id) = r.handler()?;
                (k == kind).then_some((i, r, id))
            })
            .collect();
        let current = choices.iter().find(|(_, r, _)| r.button == "Default");
        let detail = match current {
            Some((_, row, _)) => row.detail.clone(),
            None if choices.is_empty() => "No compatible apps installed".into(),
            None => "No default selected".into(),
        };
        items.push(Item {
            title: (*title).into(),
            detail,
            action: (choices.len() > usize::from(current.is_some()))
                .then_some(Target::Choose(kind)),
            selected: false,
            eject: None,
            volume: false,
            category: Some(kind),
        });
        if services.expanded == Some(kind) {
            for (i, row, id) in choices {
                let selected = row.button == "Default";
                items.push(Item {
                    title: row.detail.clone(),
                    detail: id.into(),
                    action: (!selected).then_some(Target::Service(Some(i))),
                    selected,
                    eject: None,
                    volume: false,
                    category: None,
                });
            }
        }
    }
    items
}

fn summary(app: &App, empty: bool) -> (&'static str, &'static str, &'static str) {
    if app.services.busy() {
        let title = match app.page {
            Page::Sound => "Checking audio devices…",
            Page::Bluetooth => "Checking Bluetooth…",
            Page::Printers => "Checking print queues…",
            Page::Defaults => "Checking applications…",
            Page::Users => "Reading local accounts…",
            _ => "Checking drives…",
        };
        return (title, "", "");
    }
    if app.services.unavailable {
        return ("Could not load settings", "Refresh to try again.", "");
    }
    match (app.page, empty) {
        (Page::Sound, true) => ("No audio devices", "Connect a device and refresh.", ""),
        (Page::Sound, false) => (
            "Default devices",
            "Adjust playback and microphone levels.",
            "Volume",
        ),
        (Page::Users, _) => (
            "Local accounts",
            "Add a user or change a password in Terminal.",
            "Users & Passwords",
        ),
        (Page::Bluetooth, true) => (
            "No Bluetooth adapter",
            "Connect an adapter, then refresh.",
            "",
        ),
        (Page::Bluetooth, false) => (
            "Wireless accessories",
            "Manage nearby and paired devices.",
            "Devices",
        ),
        (Page::Printers, true) => (
            "No printers configured",
            "Add a printer in CUPS, then refresh.",
            "",
        ),
        (Page::Printers, false) => (
            "Default printer",
            "Files sends documents to the selected printer.",
            "Print Queues",
        ),
        (Page::Defaults, _) => (
            "Open with",
            "Choose which apps open links and documents.",
            "Applications",
        ),
        (_, true) => (
            "No removable drives",
            "Connect a USB drive, then refresh.",
            "",
        ),
        (_, false) => (
            "External storage",
            "Mounted volumes appear in Files.",
            "Drives",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_choices_expand_without_repeating_the_category() {
        let mut services = Services::default();
        services.rows = crate::services::handlers(
            0,
            "Default application for https: one.desktop\n  two.desktop",
        );
        let categories = applications(&services);
        assert_eq!(categories.len(), 3);
        assert_eq!(categories[0].detail, "one");
        assert!(categories[0].action == Some(Target::Choose(0)));
        assert!(categories[1].action.is_none());
        services.expanded = Some(0);
        let expanded = applications(&services);
        assert!(expanded[1].selected && expanded[1].action.is_none());
        assert!(expanded[2].action == Some(Target::Service(Some(1))));
    }

    #[test]
    fn volume_controls_fit_on_separate_rows_when_narrow() {
        let mut app = App::new();
        app.page = Page::Storage;
        app.services.rows =
            crate::services::parse_drives("/dev/sda disk 1 usb  ext4  SeninUSB 8:0 ABC 123\n");
        for (width, count) in [(600., 1), (250., 2)] {
            let panel = Panel::new(&app, width, 640.);
            assert_eq!(panel.items.len(), count);
            let mut controls = Vec::new();
            panel.controls(
                &app,
                Area::new(0., 0., width, panel.height()),
                &mut controls,
            );
            assert_eq!(controls.len(), 3);
            let (_, mount) = controls[1];
            let (_, eject) = controls[2];
            assert!(eject.x + eject.w <= mount.x || eject.y >= mount.y + mount.h);
        }
    }
}
