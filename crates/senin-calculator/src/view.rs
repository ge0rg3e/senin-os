use super::{model::KEYS, App, Hit};
use senin_display::{Configure, Setting};
use senin_ui::{Area as A, Canvas, Fonts, Mark, Pixmap, BG, HOVER, MUTED, TEAL, TEXT};
use std::io;

fn right(c: &mut Canvas, a: A, text: &str, size: f32, color: u32) {
    let size = size * (a.w / c.label_width(text, size).max(1.)).min(1.);
    let width = (c.label_width(text, size).ceil() + 1.).min(a.w);
    c.text(
        A::new(a.x + a.w - width, a.y, width, a.h),
        text,
        size,
        color,
        false,
        false,
    )
}

fn tool(app: &mut App, c: &mut Canvas, a: A, hit: Hit) {
    app.hits.push((a, hit));
    if app.hover == Some(hit) {
        c.fill(a, 8., HOVER)
    }
    let (x, y) = (a.x + a.w / 2., a.y + a.h / 2.);
    match hit {
        Hit::History => {
            let arc: [_; 29] = std::array::from_fn(|i| {
                let angle = 3.46 + i as f32 * 0.19;
                (x + 6.3 * angle.cos(), y + 6.3 * angle.sin())
            });
            c.stroke(&arc, MUTED);
            c.stroke(&[(x, y - 3.5), (x, y), (x + 2.5, y + 1.5)], MUTED);
            c.stroke(
                &[(x - 6., y - 6.), (x - 6., y - 2.), (x - 2., y - 2.)],
                MUTED,
            )
        }
        Hit::Copy if app.copied.is_some() => {
            c.stroke(&[(x - 6., y), (x - 2., y + 4.), (x + 6., y - 5.)], TEAL)
        }
        Hit::Copy => c.icon(x, y, 17., "copy", MUTED),
        Hit::Back => c.icon(x, y, 17., "left", TEXT),
        Hit::Clear => c.text(a, "Clear all", 13., TEAL, false, true),
        _ => {}
    }
}

fn history(app: &mut App, c: &mut Canvas, a: A) {
    let top = a.y
        + app.opening.map_or(0., |t| {
            8. * (1. - t.elapsed().as_secs_f32() / 0.18).max(0.).powi(3)
        });
    for y in [top, top + 45.] {
        c.fill_alpha(A::new(a.x, y, a.w, 1.), 0., TEXT, 18)
    }
    tool(app, c, A::new(a.x, top + 8., 34., 30.), Hit::Back);
    c.text(
        A::new(a.x + 42., top, a.w - 126., 46.),
        "History",
        13.,
        TEXT,
        true,
        false,
    );
    let list = A::new(a.x, top + 46., a.w, (a.h - 46.).max(1.));
    if app.calc.history.is_empty() {
        c.text(list, "No calculations yet", 13., MUTED, false, true);
        return;
    }
    tool(
        app,
        c,
        A::new(a.x + a.w - 77., top + 8., 77., 30.),
        Hit::Clear,
    );
    let count = (list.h / 67.).floor().max(1.) as usize;
    app.limit = app.calc.history.len().saturating_sub(count);
    app.offset = app.offset.min(app.limit);
    for (row, (expr, value)) in app
        .calc
        .history
        .iter()
        .skip(app.offset)
        .take(count)
        .enumerate()
    {
        let area = A::new(list.x, list.y + row as f32 * 67., list.w, 67.);
        let hit = Hit::Recall(row + app.offset);
        app.hits.push((area, hit));
        if app.hover == Some(hit) {
            c.fill(area, 8., HOVER)
        }
        right(
            c,
            A::new(area.x + 12., area.y + 9., area.w - 24., 18.),
            expr,
            13.,
            MUTED,
        );
        right(
            c,
            A::new(area.x + 12., area.y + 30., area.w - 24., 26.),
            value,
            20.,
            TEXT,
        );
    }
    if app.limit > 0 {
        let h = list.h * count as f32 / app.calc.history.len() as f32;
        c.fill_alpha(
            A::new(
                list.x + list.w - 3.,
                list.y + (list.h - h) * app.offset as f32 / app.limit as f32,
                3.,
                h,
            ),
            1.5,
            MUTED,
            150,
        )
    }
}

fn keypad(app: &mut App, c: &mut Canvas, a: A, light: bool) {
    let height = (a.h * 0.72).min(480.).min((a.h - 69.).max(1.));
    let top = a.y + a.h - height;
    let display = (top - a.y - 30.).clamp(28., 69.);
    let base = top - (top - a.y - display - 30.).clamp(0., 13.);
    let tools = base - display - 30.;
    tool(app, c, A::new(a.x + 5., tools, 30., 30.), Hit::History);
    tool(app, c, A::new(a.x + 38., tools, 30., 30.), Hit::Copy);
    right(
        c,
        A::new(a.x + 74., tools, a.w - 79., 30.),
        &app.calc.expression,
        15.,
        MUTED,
    );
    let value = app.calc.value.replacen('-', "−", 1);
    // Match the prototype's -0.045em tracking, including the final digit.
    let size = (display * 0.82).min(56.);
    let width = c.label_width(&value, size) - size * 0.045 * value.chars().count() as f32;
    let size = size * ((a.w - 12.) / width.max(1.)).min(1.);
    let mut x = a.x + a.w - 5.;
    for ch in value.chars().rev() {
        let mut buf = [0; 4];
        let digit = ch.encode_utf8(&mut buf);
        let width = c.label_width(digit, size);
        x -= width - size * 0.045;
        c.text(
            A::new(x, base - display - 1., width + 1., display),
            digit,
            size,
            TEXT,
            false,
            false,
        );
    }
    let kw = (a.w - 21.) / 4.;
    let kh = (height - 28.) / 5.;
    for (i, key) in KEYS.iter().copied().enumerate() {
        let area = A::new(
            a.x + (i % 4) as f32 * (kw + 7.),
            top + (i / 4) as f32 * (kh + 7.),
            kw,
            kh,
        );
        let hit = Hit::Key(key);
        app.hits.push((area, hit));
        let pressed = app.pressed == Some(hit) || app.flash.is_some_and(|(k, _)| k == hit);
        let area = if pressed && app.settings.get(Setting::ReducedMotion) == 0 {
            area.inset(1.5)
        } else {
            area
        };
        let operator = i % 4 == 3 && key != '=';
        let (bg, ink, size) = match key {
            '=' => (TEAL, if light { 0xfafafa } else { 0x281c0e }, 25.),
            _ if operator => (BG, TEAL, 25.),
            'C' | '±' | '%' | '⌫' => (if light { 0xe6e7ea } else { 0x2c2d2f }, TEXT, 18.),
            _ => (if light { 0xfefefe } else { 0x37383a }, TEXT, 22.),
        };
        c.fill(area, 11., bg);
        if operator {
            c.fill_alpha(area, 11., TEAL, 26)
        }
        if pressed || app.hover == Some(hit) {
            c.fill_alpha(area, 11., TEXT, if pressed { 44 } else { 16 })
        }
        let selected =
            app.calc.waiting && app.calc.pending.as_ref().is_some_and(|(_, op)| *op == key);
        c.outline_alpha(
            area,
            11.,
            if operator { TEAL } else { TEXT },
            if selected {
                255
            } else if operator {
                26
            } else {
                16
            },
        );
        if key == '⌫' {
            let (x, y) = (area.x + area.w / 2., area.y + area.h / 2.);
            c.stroke(
                &[
                    (x - 9., y),
                    (x - 3., y - 6.5),
                    (x + 9., y - 6.5),
                    (x + 9., y + 6.5),
                    (x - 3., y + 6.5),
                    (x - 9., y),
                ],
                TEXT,
            );
            for s in [-2.5, 2.5] {
                c.stroke(&[(x - 0.5, y + s), (x + 4.5, y - s)], TEXT)
            }
        } else {
            let mut buf = [0; 4];
            let label = if key == 'C' {
                "AC"
            } else {
                key.encode_utf8(&mut buf)
            };
            c.text(
                A {
                    y: area.y - 1.,
                    ..area
                },
                label,
                size,
                ink,
                false,
                true,
            )
        }
    }
}

pub fn draw(app: &mut App, cfg: Configure, fonts: &Fonts) -> io::Result<Pixmap> {
    let (w, h) = (cfg.width as f32, cfg.height as f32);
    let mut c = Canvas::new(
        Pixmap::new(cfg.width, cfg.height).ok_or(io::ErrorKind::InvalidInput)?,
        1.,
        fonts,
    );
    c.appearance(app.settings);
    let light = app.settings.get(Setting::LightTheme) != 0;
    c.fill(A::new(0., 0., w, h), 0., BG);
    Mark::Calculator.draw(&mut c.pixels.as_mut(), 13., 11., 22.);
    c.text(
        A::new(45., 0., w - 160., 44.),
        "Calculator",
        14.,
        TEXT,
        true,
        false,
    );
    app.chrome.paint_controls(&mut c.pixels, light);
    app.hits.clear();
    let width = (w - 30.).clamp(1., 612.);
    let body = A::new((w - width) / 2., 45., width, (h - 60.).max(1.));
    if app.history {
        history(app, &mut c, body)
    } else {
        keypad(app, &mut c, body, light)
    }
    Ok(c.pixels)
}
