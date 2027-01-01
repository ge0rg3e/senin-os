use std::{borrow::Cow, sync::Arc};

use senin_display::{Key, NamedKey};

use super::{Area, Canvas, Pixmap, MUTED, TEXT};

const WIDTH: f32 = 250.0;
const PAD: f32 = 6.0;
const ROW: f32 = 34.0;
const SEPARATOR: f32 = 6.0;

#[derive(Clone)]
pub struct MenuItem<A> {
    pub action: A,
    pub label: Cow<'static, str>,
    pub icon: &'static str,
    pub image: Option<Arc<Pixmap>>,
    pub shortcut: &'static str,
    pub enabled: bool,
    pub starts_group: bool,
}

pub enum MenuInput<A> {
    Ignored,
    Updated,
    Dismiss,
    Activate(A),
}

struct Popover {
    title: String,
    icon: Arc<Pixmap>,
    details: usize,
}

impl Popover {
    fn height(&self) -> f32 {
        186. + 25. * self.details as f32
    }
}

pub struct ContextMenu<A> {
    popover: Option<Popover>,
    items: Vec<MenuItem<A>>,
    anchor: (f32, f32),
    selected: Option<usize>,
    first: usize,
    height_limit: f32,
}

impl<A: Copy> ContextMenu<A> {
    pub fn new(anchor: (f32, f32), items: impl IntoIterator<Item = MenuItem<A>>) -> Self {
        Self {
            popover: None,
            items: items.into_iter().collect(),
            anchor,
            selected: None,
            first: 0,
            height_limit: f32::INFINITY,
        }
    }

    pub fn map_actions<B: Copy>(self, map: impl Fn(A) -> B) -> ContextMenu<B> {
        ContextMenu {
            items: self
                .items
                .into_iter()
                .map(|item| MenuItem {
                    action: map(item.action),
                    label: item.label,
                    icon: item.icon,
                    image: item.image,
                    shortcut: item.shortcut,
                    enabled: item.enabled,
                    starts_group: item.starts_group,
                })
                .collect(),
            popover: self.popover,
            selected: self.selected,
            first: self.first,
            height_limit: self.height_limit,
            anchor: self.anchor,
        }
    }

    /// Reserve at most this many standard rows. Separators share the same space.
    pub fn with_row_limit(mut self, count: usize) -> Self {
        self.height_limit = 2.0 * PAD + ROW * count.max(1) as f32;
        self
    }

    pub fn push(&mut self, item: MenuItem<A>) {
        self.popover = None;
        self.items.push(item);
    }

    pub fn selected_action(&self) -> Option<A> {
        self.items.get(self.selected?).map(|i| i.action)
    }

    /// Display a short summary and one or two actions above a status icon.
    /// More complex menus and small screens keep their ordinary row layout.
    pub fn with_popover(mut self, title: String, icon: Arc<Pixmap>) -> Self {
        let details = self.items.iter().take_while(|item| !item.enabled).count();
        if details <= 5
            && (1..=2).contains(&(self.items.len() - details))
            && self.items[details..]
                .iter()
                .all(|i| i.enabled && i.shortcut.is_empty())
        {
            self.popover = Some(Popover {
                title,
                icon,
                details,
            });
        }
        self
    }

    fn panel(&self, area: Area) -> Option<&Popover> {
        self.popover
            .as_ref()
            .filter(|p| area.w >= 280. && area.h >= p.height())
    }

    pub fn bounds(&self, viewport: Area) -> Area {
        if let Some(panel) = self.panel(viewport) {
            let w = viewport.w.min(336.);
            let h = panel.height();
            let x = (self.anchor.0 - w / 2.).clamp(viewport.x, viewport.x + (viewport.w - w));
            return Area::new(x, viewport.y + viewport.h - h, w, h);
        }

        let w = WIDTH.min(viewport.w);
        let h = (PAD * 2.0
            + self
                .items
                .iter()
                .map(|item| ROW + if item.starts_group { SEPARATOR } else { 0.0 })
                .sum::<f32>())
        .min(self.height_limit)
        .min(viewport.h);
        let x = self
            .anchor
            .0
            .clamp(viewport.x, (viewport.x + viewport.w - w).max(viewport.x));
        let y = self
            .anchor
            .1
            .clamp(viewport.y, (viewport.y + viewport.h - h).max(viewport.y));
        Area::new(x, y, w, h)
    }

    fn rows(&self, bounds: Area) -> impl Iterator<Item = (usize, Area, &MenuItem<A>)> {
        let panel = self.panel(bounds);
        let mut y = bounds.y + PAD;
        self.items
            .iter()
            .enumerate()
            .skip(if panel.is_some() { 0 } else { self.first })
            .map(move |(index, item)| {
                if let Some(p) = panel {
                    let area = if index < p.details {
                        Area::new(
                            bounds.x + 12.,
                            bounds.y + 110. + 25. * index as f32,
                            bounds.w - 24.,
                            25.,
                        )
                    } else {
                        let n = (self.items.len() - p.details) as f32;
                        let w = (bounds.w - 32. - 10. * (n - 1.)) / n;
                        Area::new(
                            bounds.x + 16. + (index - p.details) as f32 * (w + 10.),
                            bounds.y + bounds.h - 64.,
                            w,
                            36.,
                        )
                    };
                    return (index, area, item);
                }
                if item.starts_group && index != self.first {
                    y += SEPARATOR;
                }
                let area = Area::new(bounds.x + PAD, y, bounds.w - 2.0 * PAD, ROW);
                y += ROW;
                (index, area, item)
            })
            .take_while(move |(_, row, _)| row.y + row.h <= bounds.y + bounds.h - PAD)
    }

    /// Align the first row with the parent's selected row, flipping at screen edges.
    pub fn position_submenu(&self, child: &mut Self, viewport: Area, prefer_left: bool) -> bool {
        let bounds = self.bounds(viewport);
        let y = self
            .rows(bounds)
            .find(|(i, _, _)| Some(*i) == self.selected)
            .map_or(bounds.y, |(_, row, _)| row.y - PAD);
        let width = child.bounds(viewport).w;
        let left = bounds.x - viewport.x;
        let right = viewport.x + viewport.w - bounds.x - bounds.w;
        let gap = 3.0;
        let opens_left = if left.min(right) >= width + gap {
            prefer_left
        } else {
            left > right
        };
        let x = if opens_left {
            bounds.x - width - gap
        } else {
            bounds.x + bounds.w + gap
        };
        child.anchor = (x, y);
        opens_left
    }

    pub fn scroll(&mut self, bounds: Area, steps: i32) -> bool {
        if self.panel(bounds).is_some() {
            return false;
        }
        let previous = self.first;
        if steps < 0 {
            self.first = self.first.saturating_sub(steps.unsigned_abs() as usize);
        } else {
            for _ in 0..steps {
                if self
                    .rows(bounds)
                    .last()
                    .is_none_or(|(index, _, _)| index + 1 == self.items.len())
                {
                    break;
                }
                self.first += 1;
            }
        }
        if self.first == previous {
            return false;
        }
        self.selected = None;
        true
    }

    pub fn selected_label(&self) -> Option<&str> {
        self.items.get(self.selected?).map(|i| i.label.as_ref())
    }

    pub fn select_index(&mut self, index: usize) {
        self.selected = self.items.get(index).filter(|i| i.enabled).map(|_| index);
    }

    pub fn reveal_selected(&mut self, bounds: Area) {
        if let Some(selected) = self.selected {
            self.first = self.first.min(selected);
            while self.first < selected && self.rows(bounds).all(|(index, _, _)| index != selected)
            {
                self.first += 1;
            }
        }
    }

    pub fn hover(&mut self, bounds: Area, point: (f32, f32)) -> bool {
        let selected = self
            .rows(bounds)
            .find(|(_, area, item)| item.enabled && area.contains(point))
            .map(|(index, _, _)| index);
        if self.selected == selected {
            return false;
        }
        self.selected = selected;
        true
    }

    pub fn clickable(&self, bounds: Area, point: (f32, f32)) -> bool {
        matches!(self.click(bounds, point), MenuInput::Activate(_))
    }

    pub fn click(&self, bounds: Area, point: (f32, f32)) -> MenuInput<A> {
        if !bounds.contains(point) {
            return MenuInput::Dismiss;
        }
        match self
            .rows(bounds)
            .find(|(_, area, item)| item.enabled && area.contains(point))
        {
            Some((_, _, item)) => MenuInput::Activate(item.action),
            None => MenuInput::Ignored,
        }
    }

    pub fn key(&mut self, key: Key) -> MenuInput<A> {
        match key {
            Key::Named(NamedKey::Escape) => MenuInput::Dismiss,
            Key::Named(NamedKey::Enter) => self
                .selected
                .and_then(|index| self.items.get(index))
                .map_or(MenuInput::Ignored, |item| MenuInput::Activate(item.action)),
            Key::Named(NamedKey::Up | NamedKey::Down) => {
                let len = self.items.len() as i32;
                let down = key == Key::Named(NamedKey::Down);
                let step = if down { 1 } else { -1 };
                let start = self
                    .selected
                    .map_or(if down { -1 } else { len }, |index| index as i32);
                self.selected = (1..=len)
                    .map(|offset| (start + step * offset).rem_euclid(len) as usize)
                    .find(|&index| self.items[index].enabled);
                MenuInput::Updated
            }
            _ => MenuInput::Ignored,
        }
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, bounds: Area) {
        self.paint_at(canvas, bounds, bounds.x)
    }

    /// The global origin is needed when drawing an anchored panel into its own image.
    pub fn paint_at(&self, canvas: &mut Canvas<'_>, bounds: Area, origin_x: f32) {
        if let Some(panel) = self.panel(bounds) {
            let body = Area::new(bounds.x, bounds.y, bounds.w, bounds.h - 11.);
            let cx = bounds.x + bounds.w * 0.5;
            let arrow = bounds.x + (self.anchor.0 - origin_x).clamp(22., bounds.w - 22.);
            canvas.fill_alpha(body, 19., super::SIDE, 242);
            canvas.outline_alpha(body, 19., TEXT, 51);
            for j in 0..11 {
                let dx = (11 - j) as f32;
                canvas.fill(
                    Area::new(arrow - dx, body.y + body.h - 1. + j as f32, dx * 2., 1.),
                    0.,
                    super::SIDE,
                );
            }
            canvas.image(cx, bounds.y + 46., 62., &panel.icon);
            canvas.text(
                Area::new(bounds.x + 12., bounds.y + 80., bounds.w - 24., 27.),
                &panel.title,
                17.,
                TEXT,
                true,
                true,
            );
            for (index, row, item) in self.rows(bounds) {
                if item.enabled {
                    canvas.fill_alpha(
                        row,
                        10.,
                        TEXT,
                        if self.selected == Some(index) { 58 } else { 24 },
                    );
                    canvas.outline_alpha(row, 10., TEXT, 40);
                }
                canvas.text(
                    row.inset(3.),
                    &item.label,
                    13.,
                    if item.enabled || index == 0 {
                        TEXT
                    } else {
                        MUTED
                    },
                    item.enabled,
                    true,
                );
            }
            return;
        }
        canvas.fill(bounds, 13., super::SIDE);
        canvas.outline_alpha(bounds, 13., 0xffffff, 34);
        let count = self.rows(bounds).count();
        if count > 0 && self.items.len() > count {
            let track = bounds.h - 20.;
            let thumb = (track * count as f32 / self.items.len() as f32).max(8.);
            let y = (track - thumb) * self.first as f32 / (self.items.len() - count) as f32;
            canvas.fill_alpha(
                Area::new(bounds.x + bounds.w - 5., bounds.y + 10. + y, 2., thumb),
                1.,
                MUTED,
                150,
            );
        }
        for (index, row, item) in self.rows(bounds) {
            if item.starts_group {
                canvas.fill_alpha(
                    Area::new(row.x + 7.0, row.y - 3.0, row.w - 14.0, 1.0),
                    0.0,
                    super::TEXT,
                    26,
                );
            }
            if self.selected == Some(index) {
                canvas.fill(row, 8., super::HOVER);
            }
            let color = if item.enabled { TEXT } else { 0x88898b };
            let inset = if let Some(image) = &item.image {
                canvas.image(row.x + 18., row.y + row.h * 0.5, 16., image);
                34.
            } else if item.icon.is_empty() {
                9.
            } else {
                canvas.icon(
                    row.x + 18.,
                    row.y + row.h * 0.5,
                    16.,
                    item.icon,
                    if item.enabled { TEXT } else { 0x88898b },
                );
                34.
            };
            let shortcut_width = canvas.label_width(item.shortcut, 11.).ceil();
            let label_width = row.w
                - inset
                - 9.
                - if shortcut_width > 0.0 {
                    shortcut_width + 12.0
                } else {
                    0.0
                };
            canvas.text(
                Area::new(row.x + inset, row.y, label_width, row.h),
                &item.label,
                13.0,
                color,
                false,
                false,
            );
            canvas.text(
                Area::new(
                    row.x + row.w - 9.0 - shortcut_width,
                    row.y,
                    shortcut_width,
                    row.h,
                ),
                item.shortcut,
                11.0,
                MUTED,
                false,
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Fonts;

    #[test]
    fn clamps_to_viewport_and_skips_disabled_commands() {
        let item = |action, enabled| MenuItem {
            action,
            label: "Action".into(),
            icon: "",
            image: None,
            shortcut: "",
            enabled,
            starts_group: false,
        };
        let mut menu = ContextMenu::new((395.0, 291.0), [item(1, false), item(2, true)]);
        let bounds = menu.bounds(Area::new(0.0, 0.0, 400.0, 300.0));
        assert!(!menu.clickable(bounds, (bounds.x + 10., bounds.y + 1.)));
        assert!(!menu.clickable(bounds, (bounds.x + 10., bounds.y + 10.)));
        assert!(menu.clickable(bounds, (bounds.x + 10., bounds.y + ROW + 10.)));
        assert!(!menu.clickable(bounds, (bounds.x - 1., bounds.y + ROW + 10.)));
        assert_eq!(bounds.x + bounds.w, 400.0);
        assert_eq!(bounds.y + bounds.h, 300.0);
        assert!(matches!(
            menu.click(bounds, (bounds.x + 10.0, bounds.y + 10.0)),
            MenuInput::Ignored
        ));
        assert!(matches!(
            menu.key(Key::Named(NamedKey::Down)),
            MenuInput::Updated
        ));
        assert!(matches!(
            menu.key(Key::Named(NamedKey::Enter)),
            MenuInput::Activate(2)
        ));
    }

    #[test]
    fn submenu_follows_visible_row_and_flips_at_edges() {
        let item = MenuItem {
            action: (),
            label: "More".into(),
            icon: "",
            image: None,
            shortcut: "",
            enabled: true,
            starts_group: false,
        };
        let viewport = Area::new(6., 6., 1200., 300.);
        let mut parent = ContextMenu::new((6., 6.), vec![item.clone(); 16]);
        let mut child = ContextMenu::new((0., 0.), vec![item; 3]);
        assert!(parent.scroll(parent.bounds(viewport), 4));
        parent.select_index(5);
        assert!(!parent.position_submenu(&mut child, viewport, false));
        let bounds = child.bounds(viewport);
        assert!(bounds.x > viewport.x + WIDTH);
        assert_eq!(bounds.y, viewport.y + ROW);
        parent.anchor.0 = 1200.;
        parent.select_index(11);
        assert!(parent.position_submenu(&mut child, viewport, false));
        let bounds = child.bounds(viewport);
        assert!(bounds.x + bounds.w < parent.bounds(viewport).x);
        assert_eq!(bounds.y + bounds.h, viewport.y + viewport.h);
    }

    #[test]
    fn text_keeps_translucent_menu_pixels_premultiplied() {
        let fonts = Fonts::load().expect("DejaVu Sans");
        let pixmap = tiny_skia::Pixmap::new(240, 50).unwrap();
        let mut canvas = Canvas::new(pixmap, 1.0, &fonts);
        let menu = ContextMenu::new(
            (0.0, 0.0),
            [MenuItem {
                action: (),
                label: "New folder".into(),
                icon: "",
                image: None,
                shortcut: "",
                enabled: true,
                starts_group: false,
            }],
        );
        menu.paint(&mut canvas, Area::new(0.0, 0.0, 234.0, 46.0));
        assert!(canvas
            .pixels
            .data()
            .chunks_exact(4)
            .all(|pixel| pixel[..3].iter().all(|&channel| channel <= pixel[3])));
    }
}

#[cfg(test)]
mod popover_tests {
    use super::*;
    #[test]
    fn tray_popover_anchors_and_routes_buttons() {
        let actions = [
            "Time today · 42 min",
            "Level 2 · 100 XP",
            "Connected",
            "Sync",
            "Open",
        ];
        let menu = ContextMenu::new(
            (490., 400.),
            actions.into_iter().enumerate().map(|(i, text)| MenuItem {
                action: i,
                label: text.into(),
                enabled: i >= 3,
                starts_group: i == 3,
                icon: "",
                image: None,
                shortcut: "",
            }),
        )
        .with_popover(
            "Breaks".into(),
            Arc::new(Pixmap::decode_png(include_bytes!("../../../icons/document.png")).unwrap()),
        );
        let b = menu.bounds(Area::new(0., 0., 500., 400.));
        assert_eq!(b.x + b.w, 500.);
        assert_eq!(b.y + b.h, 400.);
        assert!(matches!(
            menu.click(b, (b.x + 32., 360.)),
            MenuInput::Activate(3)
        ));
        assert!(matches!(
            menu.click(b, (b.x + 260., 360.)),
            MenuInput::Activate(4)
        ));
        assert!(matches!(
            menu.click(b, (b.x + 70., b.y + 60.)),
            MenuInput::Ignored
        ));
        let compact = menu.bounds(Area::new(0., 0., 220., 170.));
        assert!(menu.panel(compact).is_none());
        let fonts = crate::Fonts::load().unwrap();
        let mut c = Canvas::new(Pixmap::new(500, 400).unwrap(), 1., &fonts);
        menu.paint(&mut c, b);
        assert!(c.pixels.pixel(478, 396).unwrap().alpha() > 0);
        assert_eq!(c.pixels.pixel(190, 396).unwrap().alpha(), 0);
    }
}
