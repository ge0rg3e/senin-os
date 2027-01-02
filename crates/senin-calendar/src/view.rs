use super::*;
use chrono::{Days, Months};
use display::Setting;
use senin_ui::{Area as A, Canvas, Pixmap, BG, HOVER, MUTED, SELECT, SIDE, TEAL, TEXT, WELL};
use tiny_skia::{FilterQuality, PixmapPaint, Transform};
const RULE: u32 = 0x404143;
const RED: u32 = 0xf38695;

fn color(app: &App, cat: Category) -> u32 {
    cat.color(app.settings.get(Setting::LightTheme) != 0)
}
fn label(c: &mut Canvas, a: A, s: &str, size: f32, ink: u32, bold: bool) {
    c.text(a, s, size, ink, bold, false)
}
fn target(app: &mut App, c: &mut Canvas, a: A, h: Hit) {
    app.hits.push((a, h));
    if (app.hover == Some(h) || app.pressed == Some(h)) && a.contains(app.pointer) {
        c.fill(a, 7., HOVER)
    }
}
fn button(app: &mut App, c: &mut Canvas, a: A, h: Hit, s: &str) {
    c.fill(a, 8., WELL);
    target(app, c, a, h);
    c.outline_alpha(a, 8., MUTED, 45);
    c.text(a, s, 12., TEXT, true, true);
}
// x is the visible left edge of the plus, aligned with the date above it.
fn add(app: &mut App, c: &mut Canvas, x: f32, y: f32, d: Date) {
    let width = c.label_width("Add event", 12.).ceil();
    let a = A::new(x - 9., y, width + 36., 28.);
    target(app, c, a, Hit::Add(d));
    c.icon(x + 5., y + 14., 16., "plus", TEAL);
    label(
        c,
        A::new(x + 18., y - 1., width, 28.),
        "Add event",
        12.,
        TEAL,
        false,
    );
}
fn events(app: &App, date: Date) -> Vec<usize> {
    let first = app.entries.partition_point(|e| e.date < date);
    (first..app.entries.len())
        .take_while(|&i| app.entries[i].date == date)
        .filter(|&i| app.visible[app.entries[i].category as usize])
        .collect()
}
fn duration(app: &App, i: usize) -> String {
    app.entries[i].duration(app.settings.get(Setting::Clock24Hour) != 0)
}
fn detail(app: &mut App, c: &mut Canvas, a: A, i: usize) {
    target(app, c, a, Hit::Edit(i));
    let e = &app.entries[i];
    c.fill(
        A::new(a.x, a.y + 3., 3., a.h - 6.),
        1.,
        color(app, e.category),
    );
    let mut text = A::new(a.x + 12., a.y, a.w - 16., a.h);
    let duration = duration(app, i);
    let mut time = text;
    if a.w < 350. {
        text.h = a.h / 2.;
        time.y += text.h;
        time.h = text.h;
    } else {
        time.w = c.label_width(&duration, 11.).ceil();
        time.x = a.x + a.w - time.w - 8.;
        text.w = time.x - text.x - 16.;
    }
    label(c, text, &e.title, 13., TEXT, false);
    label(c, time, &duration, 11., MUTED, false)
}
fn sidebar(app: &mut App, c: &mut Canvas, h: f32) {
    let w = app.sidebar;
    c.fill(A::new(0., 0., w, h), 0., SIDE);
    c.fill(A::new(w - 1., 0., 1., h), 0., RULE);
    senin_ui::Mark::Calendar.draw(&mut c.pixels.as_mut(), 12., 10., 24.);
    label(c, A::new(45., 0., 140., 44.), "Calendar", 14., TEXT, true);
    let search = A::new(12., 47., w - 24., 30.);
    app.hits.push((search, Hit::Search));
    c.fill(search, 10., WELL);
    c.outline_alpha(
        search,
        10.,
        if app.searching { TEAL } else { MUTED },
        if app.searching { 180 } else { 35 },
    );
    c.icon(30., 62., 16., "search", MUTED);
    app.search.paint(
        c,
        A::new(45., 47., w - 80., 30.),
        &app.query,
        "Search events",
        12.,
        app.searching,
    );
    let query = app.query.trim().to_lowercase();
    let (mut y, indices) = if !query.is_empty() {
        target(app, c, A::new(w - 39., 49., 25., 26.), Hit::Clear);
        c.icon(w - 26., 62., 14., "close", MUTED);
        (
            86.,
            app.entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.title.to_lowercase().contains(&query))
                .map(|(i, _)| i)
                .collect(),
        )
    } else {
        c.fill(
            A::new(8., 85. + app.motion.indicator * 29., w - 16., 27.),
            8.,
            SELECT,
        );
        for (i, v) in VIEWS.iter().enumerate() {
            let a = A::new(8., 85. + i as f32 * 29., w - 16., 27.);
            let active = *v == app.view;
            if active {
                app.hits.push((a, Hit::View(*v)))
            } else {
                target(app, c, a, Hit::View(*v))
            }
            let ink = if active { TEAL } else { MUTED };
            let y = a.y + 13.;
            if *v == View::Agenda {
                c.icon(24., y, 16., "list", ink)
            } else {
                c.outline_alpha(A::new(17., y - 5., 14., 11.), 1., ink, 255);
                if *v == View::Month {
                    c.stroke(&[(17., y - 2.), (30., y - 2.)], ink);
                    for x in [21., 26.] {
                        c.stroke(&[(x, y - 6.), (x, y - 4.)], ink);
                        c.fill(A::new(x, y + 1., 2., 2.), 0., ink)
                    }
                } else {
                    for x in [21., 26.] {
                        c.stroke(&[(x, y - 4.), (x, y + 5.)], ink)
                    }
                }
            }
            label(
                c,
                A::new(41., a.y, w - 50., 27.),
                &format!("{v:?}"),
                13.,
                if active { TEAL } else { TEXT },
                active,
            );
        }
        for y in [184., 345.] {
            c.fill(A::new(18., y, w - 36., 1.), 0., RULE)
        }
        label(
            c,
            A::new(18., 192., 150., 23.),
            "Calendars",
            12.,
            MUTED,
            false,
        );
        for (i, cat) in CATEGORIES.iter().enumerate() {
            let y = 218. + 29. * i as f32;
            target(app, c, A::new(10., y, w - 20., 27.), Hit::Filter(*cat));
            let a = A::new(20., y + 7., 12., 12.);
            let ink = color(app, *cat);
            c.outline_alpha(a, 6., ink, 255);
            c.fill_alpha(a, 6., ink, (app.motion.fill[i] * 255.).round() as u8);
            label(
                c,
                A::new(41., y, w - 50., 27.),
                &format!("{cat:?}"),
                13.,
                TEXT,
                false,
            );
        }
        label(
            c,
            A::new(18., 354., w - 28., 23.),
            &app.selected.format("%A, %b %-d").to_string(),
            13.,
            TEXT,
            true,
        );
        (382., events(app, app.selected))
    };
    let row = if query.is_empty() { 49. } else { 70. };
    let capacity = ((h - y - 30.) / row).floor().max(1.) as usize;
    app.limits[0] = indices.len().saturating_sub(capacity);
    app.scroll[0] = app.scroll[0].min(app.limits[0]);
    if indices.is_empty() {
        label(
            c,
            A::new(18., y, w - 28., 24.),
            if query.is_empty() {
                "No events"
            } else {
                "No events found"
            },
            13.,
            MUTED,
            false,
        );
        y += 25.
    }
    for i in indices.into_iter().skip(app.scroll[0]).take(capacity) {
        if !query.is_empty() {
            label(
                c,
                A::new(18., y, 150., 21.),
                &app.entries[i].date.format("%b %-d, %Y").to_string(),
                12.,
                MUTED,
                false,
            );
            y += 21.
        }
        detail(app, c, A::new(18., y, w - 30., 42.), i);
        y += 49.;
    }
    if query.is_empty() {
        add(app, c, 18., y, app.selected)
    }
}
fn toolbar(app: &mut App, c: &mut Canvas, w: f32) {
    let x = app.sidebar + 18.;
    let start = if app.view == View::Week {
        monday(app.selected)
    } else {
        app.selected
    };
    let end = start + Days::new(if app.view == View::Week { 6 } else { 30 });
    let heading = if app.view == View::Month {
        start.format("%B %Y").to_string()
    } else {
        format!(
            "{} – {}",
            start.format(if start.year() == end.year() {
                "%b %-d"
            } else {
                "%b %-d %Y"
            }),
            end.format("%b %-d %Y")
        )
    };
    label(
        c,
        A::new(x, 0., w - x - 115., 44.),
        &heading,
        16.,
        TEXT,
        true,
    );
    for (dx, next, name) in [(0., false, "left"), (100., true, "right")] {
        target(app, c, A::new(x + dx, 47., 30., 30.), Hit::Step(next));
        c.icon(x + dx + 15., 62., 16., name, MUTED)
    }
    button(app, c, A::new(x + 34., 47., 62., 30.), Hit::Today, "Today");
    c.fill(A::new(x + 144., 62., w - 292. - x, 1.), 0., RULE);
    let a = A::new(w - 134., 47., 116., 30.);
    button(app, c, a, Hit::Add(app.selected), "    New event");
    c.icon(a.x + 18., 62., 16., "plus", TEAL);
    if app.sidebar == 0. {
        c.fill(
            A::new(12. + 80. * app.motion.indicator, 81., 78., 25.),
            7.,
            SELECT,
        );
        for (i, v) in VIEWS.iter().enumerate() {
            let a = A::new(12. + i as f32 * 80., 81., 78., 25.);
            if app.view == *v {
                app.hits.push((a, Hit::View(*v)))
            } else {
                target(app, c, a, Hit::View(*v))
            }
            c.text(
                a,
                &format!("{v:?}"),
                12.,
                if app.view == *v { TEAL } else { TEXT },
                true,
                true,
            )
        }
    }
}
fn number(c: &mut Canvas, a: A, d: Date, today: Date, muted: bool) {
    if today == d {
        c.fill(a, a.w / 2., TEAL)
    }
    c.text(
        a,
        &d.day().to_string(),
        13.,
        if today == d {
            BG
        } else if muted {
            MUTED
        } else {
            TEXT
        },
        today == d,
        true,
    )
}
const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
fn month(app: &mut App, c: &mut Canvas, a: A, today: Date) {
    let first = app.selected.with_day(1).unwrap();
    let start = monday(first);
    let rows = ((first + Months::new(1) - start).num_days() + 6) / 7;
    let cw = a.w / 7.;
    let rh = (a.h - 34.) / rows as f32;
    for (i, name) in WEEK.iter().enumerate() {
        c.text(
            A::new(a.x + cw * (i + 1) as f32 - 48., a.y, 45., 34.),
            name,
            11.,
            MUTED,
            false,
            true,
        )
    }
    for i in 0..rows * 7 {
        let d = start + Days::new(i as u64);
        let x = (a.x + (i % 7) as f32 * cw).round();
        let y = (a.y + 34. + (i / 7) as f32 * rh).round();
        let cell = A::new(x, y, cw, rh);
        target(app, c, cell, Hit::Day(d));
        c.fill(A::new(x, y, cw, 1.), 0., RULE);
        if i % 7 != 0 {
            c.fill(A::new(x, y, 1., rh), 0., RULE)
        }
        if d == app.selected {
            c.fill_alpha(cell, 0., TEAL, 10);
            c.outline_alpha(cell, 0., TEAL, 145)
        }
        number(
            c,
            A::new(x + cw - 29., y + 6., 23., 23.),
            d,
            today,
            d.month() != first.month(),
        );
        let list = events(app, d);
        let dots = cw < 91. || rh < 58.;
        let capacity = if dots {
            ((cw - 4.) / 15.) as usize
        } else {
            ((rh - 34.) / 24.) as usize
        };
        for (j, &idx) in list.iter().take(capacity).enumerate() {
            let chip = if dots {
                A::new(
                    x + cw / 2. - list.len().min(capacity) as f32 * 7.5 + 2. + j as f32 * 15.,
                    y + (rh - 13.).min(35.),
                    10.,
                    10.,
                )
            } else {
                A::new(x + 5., y + 35. + 24. * j as f32, cw - 9., 21.)
            };
            target(app, c, chip, Hit::Edit(idx));
            let e = &app.entries[idx];
            let ink = color(app, e.category);
            if dots {
                c.fill(chip, 5., ink)
            } else {
                c.fill_alpha(chip, 5., ink, 36);
                c.fill(A::new(chip.x, chip.y, 2., chip.h), 1., ink);
                label(
                    c,
                    A::new(chip.x + 7., chip.y, chip.w - 10., 21.),
                    &e.title,
                    11.,
                    ink,
                    false,
                );
            }
        }
        if list.len() > capacity {
            label(
                c,
                A::new(x + 5., y + 5., cw - 36., 22.),
                &format!("+{}", list.len() - capacity),
                11.,
                MUTED,
                false,
            )
        }
    }
}
fn week(app: &mut App, c: &mut Canvas, a: A, today: Date) {
    let start = monday(app.selected);
    let cw = a.w / 7.;
    let capacity = ((a.h - 85.) / 75.).max(1.) as usize;
    let days: Vec<_> = (0..7).map(|i| start + Days::new(i)).collect();
    let lists: Vec<_> = days.iter().map(|d| events(app, *d)).collect();
    app.limits[1] = lists
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .saturating_sub(capacity);
    app.scroll[1] = app.scroll[1].min(app.limits[1]);
    for (i, &d) in days.iter().enumerate() {
        let x = a.x + i as f32 * cw;
        if app.selected == d {
            c.fill_alpha(A::new(x, a.y, cw, a.h), 0., TEAL, 8)
        }
        c.fill(A::new(x + cw - 1., a.y, 1., a.h), 0., RULE);
        target(app, c, A::new(x, a.y, cw, 42.), Hit::Day(d));
        label(
            c,
            A::new(x + 6., a.y, cw - 30., 42.),
            WEEK[i],
            12.,
            TEXT,
            false,
        );
        number(c, A::new(x + cw - 28., a.y + 9., 23., 23.), d, today, false);
        let mut y = a.y + 48.;
        for &idx in lists[i].iter().skip(app.scroll[1]).take(capacity) {
            let chip = A::new(x + 5., y, cw - 10., 67.);
            target(app, c, chip, Hit::Edit(idx));
            let e = &app.entries[idx];
            let ink = color(app, e.category);
            c.fill_alpha(chip, 5., ink, 36);
            c.fill(A::new(x + 5., y, 3., 67.), 1., ink);
            label(
                c,
                A::new(x + 12., y + 6., cw - 18., 20.),
                &e.title,
                12.,
                ink,
                false,
            );
            for (j, time) in duration(app, idx).split(" – ").enumerate() {
                label(
                    c,
                    A::new(x + 12., y + 28. + 15. * j as f32, cw - 18., 15.),
                    time,
                    11.,
                    MUTED,
                    false,
                )
            }
            y += 75.;
        }
        if cw >= c.label_width("Add event", 12.).ceil() + 38. {
            add(app, c, x.round() + 10., y, d)
        } else {
            target(app, c, A::new(x, y, cw, 28.), Hit::Add(d));
            c.icon(x + cw / 2., y + 14., 16., "plus", TEAL)
        }
    }
}
fn agenda(app: &mut App, c: &mut Canvas, a: A) {
    let mut rows = vec![];
    for i in 0..31 {
        let d = app.selected + Days::new(i);
        let list = events(app, d);
        if i == 0 && list.is_empty() {
            rows.push((d, None))
        }
        rows.extend(list.into_iter().map(|idx| (d, Some(idx))));
    }
    let capacity = (a.h / 78.).max(1.) as usize;
    app.limits[1] = rows.len().saturating_sub(capacity);
    app.scroll[1] = app.scroll[1].min(app.limits[1]);
    let left = (a.w * 0.28).clamp(115., 215.).round();
    for (j, &(d, index)) in rows.iter().skip(app.scroll[1]).take(capacity).enumerate() {
        let y = a.y + 78. * j as f32;
        c.fill(A::new(a.x, y, a.w, 1.), 0., RULE);
        label(
            c,
            A::new(a.x, y + 11., left - 5., 28.),
            &d.format("%a, %b %-d").to_string(),
            14.,
            TEXT,
            true,
        );
        add(app, c, a.x, y + 39., d);
        let area = A::new(a.x + left, y + 16., a.w - left, 46.);
        if let Some(idx) = index {
            detail(app, c, area, idx)
        } else {
            label(c, area, "No events", 13., MUTED, false)
        }
    }
}
fn editor(app: &mut App, c: &mut Canvas, w: f32, h: f32) {
    app.hits.clear();
    let d = app.draft.as_ref().unwrap();
    let editing = d.index.is_some();
    let confirm = d.confirming;
    let height = if confirm {
        142.
    } else if d.all_day {
        335.
    } else {
        404.
    };
    let width = (w - 12.).min(390.);
    let panel = A::new((w - width) / 2., ((h - height) / 2.).max(0.), width, height);
    c.fill(panel, 18., SIDE);
    c.outline_alpha(panel, 18., MUTED, 65);
    let x = panel.x + 20.;
    let y = panel.y + 16.;
    let inner = width - 40.;
    label(
        c,
        A::new(x, y, inner, 24.),
        if confirm {
            "Delete event?"
        } else if editing {
            "Edit Event"
        } else {
            "New Event"
        },
        16.,
        TEXT,
        true,
    );
    if confirm {
        label(
            c,
            A::new(x, y + 30., inner, 28.),
            &d.fields[0],
            13.,
            TEXT,
            false,
        );
    } else {
        let half = (inner - 10.) / 2.;
        for (i, (name, hint)) in [
            ("Event title", "Add a title"),
            ("Date", "YYYY-MM-DD"),
            ("Starts", "HH:MM"),
            ("Ends", "HH:MM"),
        ]
        .iter()
        .enumerate()
        {
            if d.all_day && i >= 2 {
                break;
            }
            let top = y + [36., 104., 205., 205.][i];
            let left = if i == 3 { x + half + 10. } else { x };
            let width = if i >= 2 { half } else { inner };
            let a = A::new(left, top + 21., width, 34.);
            label(c, A::new(left, top, width, 16.), name, 12., TEXT, false);
            app.hits.push((a, Hit::Field(i)));
            c.fill(a, 8., BG);
            c.outline_alpha(
                a,
                8.,
                if app.field == i { TEAL } else { MUTED },
                if app.field == i { 205 } else { 55 },
            );
            if i > 0 {
                let icon = A::new(a.x + a.w - 32., a.y, 32., a.h);
                app.hits.push((
                    icon,
                    if i == 1 {
                        Hit::ChooseDate
                    } else {
                        Hit::ChooseTime(i)
                    },
                ));
                let (cx, cy) = (icon.x + 16., icon.y + 17.);
                if i == 1 {
                    c.outline_alpha(A::new(cx - 6., cy - 5., 13., 12.), 2., MUTED, 255);
                    c.stroke(&[(cx - 6., cy - 1.), (cx + 6., cy - 1.)], MUTED);
                    for dx in [-3., 3.] {
                        c.stroke(&[(cx + dx, cy - 7.), (cx + dx, cy - 4.)], MUTED)
                    }
                } else {
                    c.outline_alpha(A::new(cx - 7., cy - 7., 14., 14.), 7., MUTED, 255);
                    c.stroke(&[(cx, cy - 4.), (cx, cy), (cx + 3., cy + 2.)], MUTED);
                }
            }
            app.inputs[i].paint(
                c,
                A::new(left + 9., a.y, width - if i == 0 { 18. } else { 42. }, 34.),
                &d.fields[i],
                hint,
                13.,
                app.field == i,
            );
        }
        let all = A::new(x, y + 168., inner, 26.);
        app.hits.push((all, Hit::AllDay));
        label(c, all, "All day", 12., TEXT, false);
        let check = A::new(x + inner - 18., all.y + 5., 16., 16.);
        c.outline_alpha(check, 4., MUTED, 150);
        if d.all_day {
            c.fill(check, 4., TEAL);
            c.text(check, "✓", 12., BG, true, true)
        }
        let top = y + if d.all_day { 202. } else { 271. };
        label(c, A::new(x, top, inner, 16.), "Calendar", 12., TEXT, false);
        let select = A::new(x, top + 19., inner, 32.);
        app.hits.push((select, Hit::ChooseCategory));
        c.fill(select, 8., BG);
        c.outline_alpha(select, 8., MUTED, 55);
        label(
            c,
            A::new(x + 9., select.y, inner - 40., 32.),
            &format!("{:?}", d.category),
            13.,
            TEXT,
            false,
        );
        c.icon(x + inner - 16., select.y + 16., 15., "chevdown", MUTED);
        label(
            c,
            A::new(x, top + 49., inner, 22.),
            d.error,
            11.,
            RED,
            false,
        );
    }
    let bottom = panel.y + height - 46.;
    if editing && !confirm {
        let a = A::new(x, bottom, 57., 30.);
        target(app, c, a, Hit::Delete);
        label(c, a, "Delete", 12., RED, false);
    }
    button(
        app,
        c,
        A::new(x + inner - 186., bottom, 74., 30.),
        Hit::Cancel,
        "Cancel",
    );
    button(
        app,
        c,
        A::new(x + inner - 106., bottom, 106., 30.),
        if confirm { Hit::Delete } else { Hit::Save },
        if confirm {
            "Delete"
        } else if editing {
            "Save changes"
        } else {
            "Add event"
        },
    );
}
fn date_popup(app: &mut App, c: &mut Canvas, date: Date) {
    let frame = app.viewport;
    app.hits.clear();
    app.hits.push((frame, Hit::Dismiss));
    let x = (frame.w - 264.) / 2.;
    let y = (frame.h - 240.) / 2.;
    let a = A::new(x, y, 264., 240.);
    c.fill(a, 12., SIDE);
    c.outline_alpha(a, 12., MUTED, 95);
    c.text(
        A::new(x + 36., y + 6., 192., 30.),
        &date.format("%B %Y").to_string(),
        14.,
        TEXT,
        true,
        true,
    );
    for (dx, next, name) in [(6., false, "left"), (228., true, "right")] {
        target(
            app,
            c,
            A::new(x + dx, y + 6., 30., 30.),
            Hit::BrowseMonth(next),
        );
        c.icon(x + dx + 15., y + 21., 16., name, MUTED)
    }
    let start = monday(date.with_day(1).unwrap());
    for (i, name) in WEEK.iter().enumerate() {
        c.text(
            A::new(x + 6. + 36. * i as f32, y + 40., 36., 20.),
            name,
            11.,
            MUTED,
            false,
            true,
        );
    }
    for i in 0..42 {
        let d = start + Days::new(i);
        if !(1..=9999).contains(&d.year()) {
            continue;
        }
        let a = A::new(
            x + 10. + 36. * (i % 7) as f32,
            y + 62. + 28. * (i / 7) as f32,
            28.,
            28.,
        );
        target(app, c, a, Hit::PickDate(d));
        number(c, a, d, date, d.month() != date.month())
    }
}

// The editor is a small, independent surface. Keep its final pixels for the
// closing transition while the calendar immediately resumes handling input.
#[derive(Clone, Copy, Default)]
pub(super) struct EditorTransform {
    x: f32,
    y: f32,
    scale: f32,
}
impl EditorTransform {
    pub fn local_x(self, x: f32) -> f32 {
        (x - self.x) / self.scale
    }
    fn screen(self, a: A) -> A {
        A::new(
            self.x + self.scale * a.x,
            self.y + self.scale * a.y,
            self.scale * a.w,
            self.scale * a.h,
        )
    }
}
fn composite_editor(app: &mut App, c: &mut Canvas, fonts: &Fonts) -> io::Result<()> {
    let amount = app.motion.openness;
    if app.draft.is_none() && amount == 0. {
        app.editor_layer = None;
        return Ok(());
    }
    let frame = app.viewport;
    let scale = (frame.h / 410.).min(1.) * (0.96 + 0.04 * amount);
    let width = (frame.w.min(402.)) as u32;
    let mut transform = EditorTransform {
        x: (frame.w - width as f32 * scale) / 2.,
        y: (frame.h - 410. * scale) / 2.,
        scale,
    };
    // Avoid half-pixel filtering of text in odd-sized windows at rest.
    if scale == 1. {
        transform.x = transform.x.round();
        transform.y = transform.y.round();
    }
    if app.draft.is_some() {
        app.editor_transform = transform;
        let pixels = match app.editor_layer.take() {
            Some(mut layer) if layer.width() == width => {
                layer.data_mut().fill(0);
                layer
            }
            _ => Pixmap::new(width, 410).ok_or(io::ErrorKind::InvalidInput)?,
        };
        let mut overlay = Canvas::new(pixels, 1., fonts);
        overlay.appearance(app.settings);
        let point = app.pointer;
        app.pointer = (transform.local_x(point.0), (point.1 - transform.y) / scale);
        editor(app, &mut overlay, width as f32, 410.);
        app.pointer = point;
        for (area, _) in &mut app.hits {
            *area = transform.screen(*area)
        }
        app.editor_layer = Some(overlay.pixels);
    }
    if let Some(layer) = &app.editor_layer {
        c.fill_alpha(frame, 0., 0x090810, (105. * amount).round() as u8);
        let paint = PixmapPaint {
            opacity: amount,
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        c.pixels.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &paint,
            Transform::from_row(scale, 0., 0., scale, transform.x, transform.y),
            None,
        );
    }
    Ok(())
}
pub fn draw(app: &mut App, cfg: Configure, fonts: &Fonts) -> io::Result<Pixmap> {
    let (w, h) = (cfg.width as f32, cfg.height as f32);
    let mut c = Canvas::new(
        Pixmap::new(cfg.width, cfg.height).ok_or(io::ErrorKind::InvalidInput)?,
        1.,
        fonts,
    );
    c.appearance(app.settings);
    c.fill(A::new(0., 0., w, h), 0., BG);
    app.hits.clear();
    let today = Local::now().date_naive();
    app.viewport = A::new(0., 0., w, h);
    app.sidebar = if w >= 680. { 194. } else { 0. };
    if app.sidebar > 0. {
        sidebar(app, &mut c, h)
    }
    toolbar(app, &mut c, w);
    let top = if app.sidebar == 0. { 110. } else { 85. };
    let area = A::new(app.sidebar + 18., top, w - app.sidebar - 36., h - top - 16.);
    match app.view {
        View::Month => month(app, &mut c, area, today),
        View::Week => week(app, &mut c, area, today),
        View::Agenda => agenda(app, &mut c, area),
    }
    app.chrome
        .paint_controls(&mut c.pixels, app.settings.get(Setting::LightTheme) != 0);
    composite_editor(app, &mut c, fonts)?;
    if app.draft.is_some() {
        if let Some(date) = app.date_picker {
            date_popup(app, &mut c, date)
        }
        if let Some(menu) = &app.menu {
            menu.paint(&mut c, menu.bounds(app.viewport))
        }
    }
    Ok(c.pixels)
}
