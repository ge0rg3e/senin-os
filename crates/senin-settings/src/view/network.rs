use super::{section_heading, App, Area, Canvas, Palette, Target};

const FIRST: f32 = 42.;
const ROW: f32 = 40.;
const GAP: f32 = 16.;

fn sections(
    app: &App,
) -> impl Iterator<Item = (usize, f32, &crate::services::Row, &[(&'static str, String)])> {
    let mut top = FIRST;
    app.services
        .rows
        .iter()
        .enumerate()
        .filter_map(move |(i, row)| {
            let fields = row.network()?.fields.as_slice();
            let start = top;
            top += ROW * (1 + fields.len()) as f32 + GAP;
            Some((i, start, row, fields))
        })
}

pub(super) fn height(app: &App) -> f32 {
    sections(app)
        .last()
        .map_or(FIRST + ROW, |(_, top, _, fields)| {
            top + ROW * (1 + fields.len()) as f32
        })
}

pub(super) fn controls(app: &App, card: Area, controls: &mut Vec<(Target, Area)>) {
    if app.services.busy() {
        return;
    }
    let right = card.x + card.w;
    controls.push((
        Target::Service(None),
        Area::new(right - 78., card.y, 78., 28.),
    ));
    for (i, top, row, _) in sections(app) {
        if !row.button.is_empty() {
            controls.push((
                Target::Service(Some(i)),
                Area::new(right - 100., card.y + top + 6., 100., 28.),
            ));
        }
    }
}

pub(super) fn paint(c: &mut Canvas, app: &App, card: Area, p: &Palette) {
    section_heading(
        c,
        p,
        Area::new(card.x, card.y + 2., card.w - 94., 24.),
        "Connections",
    );
    if app.services.rows.is_empty() {
        let message = if app.services.busy() {
            "Checking connections…"
        } else if app.services.unavailable {
            "NetworkManager is unavailable."
        } else {
            "No network adapters found."
        };
        c.text(
            Area::new(card.x, card.y + FIRST, card.w, ROW),
            message,
            12.5,
            p.muted,
            false,
            false,
        );
        return;
    }
    for (i, top, row, fields) in sections(app) {
        let y = card.y + top;
        if i > 0 {
            c.fill(Area::new(card.x, y - GAP / 2., card.w, 1.), 0., p.line);
        }
        c.text(
            Area::new(card.x, y, card.w - 108., 20.),
            &row.title,
            12.5,
            p.text,
            false,
            false,
        );
        c.text(
            Area::new(card.x, y + 20., card.w - 108., 18.),
            &row.detail,
            11.,
            p.muted,
            false,
            false,
        );
        for (j, (label, value)) in fields.iter().enumerate() {
            let y = y + ROW * (j + 1) as f32;
            let column = (card.w * 0.42).clamp(96., 200.);
            c.text(
                Area::new(card.x, y, column - 6., ROW),
                label,
                12.5,
                p.text,
                false,
                false,
            );
            let width = (c.label_width(value, 12.5).ceil() + 2.).min(card.w - column);
            c.text(
                Area::new(card.x + card.w - width, y, width, ROW),
                value,
                12.5,
                p.muted,
                false,
                false,
            );
        }
    }
}
