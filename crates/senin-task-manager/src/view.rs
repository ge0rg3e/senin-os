use super::{App, Hit};
use senin_display::{Configure, Setting};
use senin_task_manager::{bytes, show, Device, Value, COLORS};
use senin_ui::{
    Area as A, Canvas, Fonts, Mark, Pixmap, BG, HOVER, LINE, MUTED, SELECT, SIDE, TEAL, TEXT,
};
use std::io;

fn label(c: &mut Canvas, a: A, s: &str, size: f32, color: u32, bold: bool) {
    c.text(a, s, size, color, bold, false)
}
fn button(c: &mut Canvas, app: &mut App, hit: Hit, a: A, text: &str, active: bool) {
    app.hits.push((a, hit));
    if active || app.hover == Some(hit) {
        c.fill(a, 8., if active { HOVER } else { SIDE });
    }
    c.text(
        a,
        text,
        13.,
        if active { TEXT } else { MUTED },
        active,
        true,
    );
}
pub fn draw(app: &mut App, cfg: Configure, fonts: &Fonts) -> io::Result<Pixmap> {
    let (w, h) = (cfg.width as f32, cfg.height as f32);
    let mut c = Canvas::new(
        Pixmap::new(cfg.width, cfg.height).ok_or(io::ErrorKind::InvalidInput)?,
        1.,
        fonts,
    );
    c.appearance(app.settings);
    app.hits.clear();
    c.fill(A::new(0., 0., w, h), 0., BG);
    if w >= 680. {
        label(
            &mut c,
            A::new(45., 0., 155., senin_ui::HEADER_HEIGHT),
            "Task Manager",
            14.,
            TEXT,
            true,
        )
    }
    let left = if w >= 680. { w / 2. - 131. } else { 46. };
    for (i, (p, s)) in [(false, "Performance"), (true, "Processes")]
        .into_iter()
        .enumerate()
    {
        let tab_width = ((w - left - 168.) / 2.).min(134.);
        let extra = if tab_width < 134. { 8. } else { 0. };
        let a = A::new(
            left + (tab_width + extra) * i as f32,
            8.,
            tab_width - 3. + if p { -extra } else { extra },
            28.,
        );
        button(&mut c, app, Hit::Page(p), a, "", app.processes == p);
        if tab_width < 134. {
            let selected = app.processes == p;
            c.text(
                a,
                s,
                if w < 400. { 11.5 } else { 12.5 },
                if selected { TEXT } else { MUTED },
                selected,
                true,
            );
            continue;
        }
        let color = if app.processes == p { TEAL } else { MUTED };
        if p {
            c.icon(a.x + 21., 22., 15., "list", color)
        } else {
            let x = a.x + 13.;
            c.stroke(
                &[(x, 25.), (x + 5., 20.), (x + 9., 23.), (x + 15., 16.)],
                color,
            );
        }
        label(
            &mut c,
            A::new(a.x + 36., 8., 94., 28.),
            s,
            12.5,
            if app.processes == p { TEXT } else { MUTED },
            app.processes == p,
        );
    }
    let x = w - 146.;
    button(
        &mut c,
        app,
        Hit::Pause,
        A::new(x - 17., 8., 34., 28.),
        "",
        app.paused,
    );
    if app.paused {
        c.stroke(
            &[(x - 4., 16.), (x + 5., 22.), (x - 4., 28.), (x - 4., 16.)],
            TEAL,
        )
    } else {
        for d in [-3., 3.] {
            c.stroke(&[(x + d, 17.), (x + d, 27.)], MUTED)
        }
    }
    c.fill(A::new(w - 123., 14., 1., 16.), 0., LINE);
    if app.processes {
        processes(&mut c, app, w, h)
    } else if !app.snapshots.is_empty() {
        performance(&mut c, app, w, h)
    }
    c.fill(A::new(0., h - 36., w, 1.), 0., LINE);
    c.fill(
        A::new(19., h - 20., 6., 6.),
        3.,
        if app.paused { TEAL } else { 0x79d5b6 },
    );
    let status = if app.paused {
        "Paused".into()
    } else if app.processes {
        if app.order.len() == 1 {
            "1 process".into()
        } else {
            format!("{} processes", app.order.len())
        }
    } else {
        "Live".into()
    };
    label(
        &mut c,
        A::new(33., h - 35., 110., 34.),
        &status,
        12.,
        MUTED,
        false,
    );
    button(
        &mut c,
        app,
        Hit::Interval,
        A::new(w - 165., h - 33., 154., 30.),
        &format!("Update every   {} s", app.interval),
        app.popup,
    );
    c.icon(w - 24., h - 18., 12., "chevdown", MUTED);
    app.chrome.paint(
        c.pixels.data_mut(),
        cfg.width,
        cfg.height,
        Mark::TaskManager,
        app.settings.get(senin_display::Setting::LightTheme) != 0,
    );
    if app.popup {
        let a = A::new(w - 142., h - 150., 123., 110.);
        c.fill(a, 12., SIDE);
        c.outline_alpha(a, 12., MUTED, 60);
        for (i, n) in [1, 2, 5].into_iter().enumerate() {
            button(
                &mut c,
                app,
                Hit::Rate(n),
                A::new(a.x + 5., a.y + 5. + i as f32 * 34., 113., 32.),
                if n == 1 {
                    "1 second"
                } else if n == 2 {
                    "2 seconds"
                } else {
                    "5 seconds"
                },
                app.interval == n,
            );
        }
    }
    if let Some(t) = &app.confirm {
        c.dim(135);
        app.hits.clear();
        let a = A::new(w / 2. - 194., h / 2. - 84., 388., 168.);
        c.fill(a, 15., SIDE);
        c.outline_alpha(a, 15., MUTED, 56);
        label(
            &mut c,
            A::new(a.x + 20., a.y + 12., 348., 34.),
            &format!("End {}?", t.name),
            17.,
            TEXT,
            true,
        );
        label(
            &mut c,
            A::new(a.x + 20., a.y + 46., 348., 27.),
            &format!("PID {} · {}", t.id.pid, t.path),
            12.,
            MUTED,
            false,
        );
        label(
            &mut c,
            A::new(a.x + 20., a.y + 73., 348., 24.),
            "Unsaved changes may be lost.",
            13.,
            TEXT,
            false,
        );
        button(
            &mut c,
            app,
            Hit::Cancel,
            A::new(a.x + 145., a.y + 113., 87., 35.),
            "Cancel",
            true,
        );
        let end = A::new(a.x + 240., a.y + 113., 130., 35.);
        app.hits.push((end, Hit::Confirm));
        c.fill(
            end,
            8.,
            if app.hover == Some(Hit::Confirm) {
                0xff9b90
            } else {
                0xe58277
            },
        );
        c.text(end, "End process", 13., 0x231515, true, true);
    }
    Ok(c.pixels)
}
fn chart(c: &mut Canvas, a: A, values: impl Iterator<Item = Value>, tone: u32, grid: bool) {
    if grid {
        for i in 0..=6 {
            c.fill(
                A::new(a.x + (a.w - 1.) * i as f32 / 6., a.y, 1., a.h),
                0.,
                LINE,
            )
        }
        for i in 0..=4 {
            c.fill(
                A::new(a.x, a.y + (a.h - 1.) * i as f32 / 4., a.w, 1.),
                0.,
                LINE,
            )
        }
    }
    let samples: Vec<_> = values.collect();
    let step = (a.w - 2.) / (samples.len().max(2) - 1) as f32;
    let mut line = vec![];
    for (i, value) in samples.iter().enumerate() {
        if let Some(v) = value {
            let x = a.x + 1. + i as f32 * step;
            let y = a.y + 1. + (a.h - 2.) * (1. - (*v as f32 / 100.).clamp(0., 1.));
            if let Some(&(px, py)) = line.last() {
                let mut p = tiny_skia::PathBuilder::new();
                p.move_to(px, py);
                p.line_to(x, y);
                p.line_to(x, a.y + a.h);
                p.line_to(px, a.y + a.h);
                p.close();
                if let Some(path) = p.finish() {
                    let mut paint = tiny_skia::Paint {
                        anti_alias: false,
                        ..Default::default()
                    };
                    paint.set_color_rgba8((tone >> 16) as u8, (tone >> 8) as u8, tone as u8, 30);
                    c.pixels.fill_path(
                        &path,
                        &paint,
                        tiny_skia::FillRule::Winding,
                        tiny_skia::Transform::identity(),
                        None,
                    );
                }
            }
            line.push((x, y));
        } else {
            if line.len() > 1 {
                c.stroke(&line, tone)
            }
            line.clear();
        }
    }
    if line.len() > 1 {
        c.stroke(&line, tone)
    } else if let Some(&(x, y)) = line.first() {
        c.fill(A::new(x - 1., y - 1., 3., 3.), 1.5, tone)
    }
}
pub(super) fn sidebar_width(w: f32, h: f32) -> f32 {
    if w < 500. || h < 380. {
        w
    } else {
        (w * 0.215).clamp(165., 220.)
    }
}
#[test]
fn overview_fills_narrow_or_short_windows() {
    assert_eq!(sidebar_width(400., 674.), 400.);
    assert_eq!(sidebar_width(900., 285.), 900.);
    assert!(sidebar_width(500., 380.) < 500.);
    assert_eq!(sidebar_width(1024., 674.), 220.);
}

fn performance(c: &mut Canvas, app: &mut App, w: f32, h: f32) {
    let snap = app.snapshots.back().unwrap();
    // Keep the overview dense enough to show the important data at once.
    let side = sidebar_width(w, h);
    let overview = side == w;
    let light = app.settings.get(Setting::LightTheme) != 0;
    let colors = if light {
        [0xaa6100, 0x13816f, 0x7652b3, 0x2669ac, 0x087a9a]
    } else {
        COLORS
    };
    // A virtual link may expose byte counters without a negotiated speed.
    let throughput = snap.network.usage.is_none() && snap.network.throughput.is_some();
    let peak = app
        .snapshots
        .iter()
        .filter_map(|s| s.network.throughput)
        .fold(1000., f64::max);
    let series = |i: Device| {
        app.snapshots.iter().map(move |s| {
            let r = s.resource(i)?;
            if i == Device::Network && throughput {
                r.throughput.map(|n| 100. * n / peak)
            } else {
                r.usage
            }
        })
    };
    let devices = app.devices();
    let available = (h - 88.).max(46.);
    app.device_rows = ((available / 46.) as usize).min(devices.len());
    app.device_scroll = app.device_scroll.min(devices.len() - app.device_rows);
    let step = (available / app.device_rows as f32).min(if overview { 68. } else { 58. });
    c.fill(A::new(0., 44., side, h - 80.), 0., SIDE);
    if app.device_rows < devices.len() {
        let unit = available / devices.len() as f32;
        c.fill(
            A::new(
                side - 4.,
                49. + app.device_scroll as f32 * unit,
                3.,
                app.device_rows as f32 * unit,
            ),
            1.5,
            MUTED,
        );
    }
    let names = ["CPU", "GPU", "Memory", "Storage", "Network"];
    for (row, &i) in devices
        .iter()
        .skip(app.device_scroll)
        .take(app.device_rows)
        .enumerate()
    {
        let r = snap.resource(i).unwrap();
        let disk = matches!(i, Device::Disk(_));
        let a = A::new(8., 49. + step * row as f32, side - 16., step - 5.);
        let target = Hit::Device(i);
        app.hits.push((a, target));
        if app.device == i {
            c.fill(a, 10., HOVER)
        } else if app.hover == Some(target) {
            c.fill_alpha(a, 10., TEXT, 12)
        }
        let chart_w = if overview {
            (side * 0.23).min(122.).floor()
        } else {
            (side * 0.15).floor()
        };
        let x = a.x + chart_w + if overview { 24. } else { 16. };
        let yy = a.y + a.h / 2.;
        let width = side - x - if overview { 78. } else { 11. };
        chart(
            c,
            A::new(a.x + 8., yy - 15., chart_w, 30.),
            series(i),
            colors[i.index()],
            false,
        );
        label(
            c,
            A::new(x, yy - 18., width, 20.),
            if disk { &r.name } else { names[i.index()] },
            if disk && !overview { 11. } else { 13.5 },
            TEXT,
            true,
        );
        let mut value = show(r.usage, "%");
        if overview {
            c.text(
                A::new(side - 78., yy - 15., 62., 30.),
                &value,
                15.,
                colors[i.index()],
                true,
                true,
            );
            value = if disk || r.short.is_empty() {
                r.model.clone()
            } else {
                r.short.clone()
            };
        } else if disk {
            value = format!("{} · {value}", r.short);
        } else if !r.short.is_empty() && (width > 98. || r.usage.is_none()) {
            value = if r.usage.is_some() {
                format!("{value} · {}", r.short)
            } else {
                r.short.clone()
            };
        }
        label(
            c,
            A::new(x, yy + 1., width, 18.),
            &value,
            11.5,
            MUTED,
            false,
        );
    }
    if overview {
        return;
    }
    let k = app.device;
    let r = snap.resource(k).unwrap();
    let x = side + 14.;
    let width = w - x - 14.;
    let tone = colors[k.index()];
    let use_rate = k == Device::Network && throughput;
    let value_width = if use_rate { 145. } else { 88. };
    let disk = matches!(k, Device::Disk(_));
    label(
        c,
        A::new(x, 48., width - value_width - 6., 27.),
        if disk { &r.name } else { names[k.index()] },
        if disk {
            if width < 350. {
                14.
            } else {
                17.
            }
        } else {
            21.
        },
        TEXT,
        true,
    );
    label(
        c,
        A::new(x, 74., width - value_width, 20.),
        &r.model,
        13.,
        MUTED,
        false,
    );
    c.text(
        A::new(w - 14. - value_width, 50., value_width, 36.),
        &if use_rate {
            r.short.clone()
        } else {
            show(r.usage, "%")
        },
        if use_rate { 21. } else { 29. },
        tone,
        false,
        true,
    );
    let bottom = h - 50.;
    let room = bottom - 99.;
    let core_h = if k == Device::Cpu {
        (room * 0.42).clamp(92., 270.)
    } else if r.capacity.is_some() {
        63.
    } else {
        0.
    };
    let stats_y = bottom - core_h - 52.;
    let axis = if use_rate { 81. } else { 37. };
    let a = A::new(x, 104., width - axis, (stats_y - 140.).max(38.));
    chart(c, a, series(k), tone, true);
    for i in 0..3 {
        label(
            c,
            A::new(
                a.x + a.w + 6.,
                a.y + a.h * i as f32 / 2. - 9.,
                axis - 3.,
                18.,
            ),
            &if use_rate {
                bytes(peak * (2 - i) as f64 / 2.) + "/s"
            } else {
                ["100%", "50%", "0%"][i].into()
            },
            10.,
            MUTED,
            false,
        );
    }
    if r.usage.is_none() && !use_rate {
        let msg = if matches!(k, Device::Disk(_)) || (app.snapshots.len() < 2 && k == Device::Cpu) {
            "Collecting usage…"
        } else if k == Device::Network {
            "Waiting for network traffic data"
        } else {
            "Usage unavailable from driver"
        };
        c.text(a, msg, 13., MUTED, false, true);
    }
    let range = snap
        .at
        .zip(app.snapshots.front().and_then(|s| s.at))
        .map_or(0, |(now, start)| {
            now.duration_since(start).as_secs_f64().round() as u64
        });
    label(
        c,
        A::new(x, a.y + a.h + 3., 160., 18.),
        &if range == 1 {
            "1 second".into()
        } else {
            format!("{range} seconds")
        },
        11.,
        MUTED,
        false,
    );
    label(
        c,
        A::new(a.x + a.w - 25., a.y + a.h + 3., 30., 18.),
        "Now",
        11.,
        MUTED,
        false,
    );
    for (i, (s, v)) in r.stats.iter().enumerate() {
        let col = width / 4.;
        let x = x + i as f32 * col;
        label(c, A::new(x, stats_y, col - 3., 19.), s, 11.5, MUTED, false);
        label(
            c,
            A::new(x, stats_y + 20., col - 3., 27.),
            v,
            if col >= 125. { 17. } else { 13. },
            TEXT,
            true,
        );
    }
    if k == Device::Cpu {
        let y = bottom - core_h;
        let count = snap.cores.len().max(1);
        let row_count = count.div_ceil(((width / 119.) as usize).clamp(2, 8));
        let cols = count.div_ceil(row_count);
        let rows = ((core_h - 26.) / 52.).floor().max(1.) as usize;
        let rows = rows.min(row_count);
        app.cols = cols;
        app.visible_cores = rows * cols;
        app.core_scroll = (app.core_scroll / cols).min(row_count - rows) * cols;
        label(c, A::new(x, y, width, 22.), "Core usage", 14., TEXT, true);
        if rows < row_count {
            label(
                c,
                A::new(x + width - 148., y, 148., 22.),
                &format!(
                    "Scroll · {}–{} of {}",
                    app.core_scroll + 1,
                    (app.core_scroll + app.visible_cores).min(snap.cores.len()),
                    snap.cores.len()
                ),
                11.,
                MUTED,
                false,
            );
        }
        let mut ids: Vec<_> = snap.cores.keys().collect();
        ids.sort_by_key(|s| s.parse::<usize>().unwrap_or_default());
        let cw = (width + 10.) / cols as f32;
        let ch = ((core_h - 16.) / rows as f32).min(108.);
        for (i, id) in ids
            .into_iter()
            .skip(app.core_scroll)
            .take(app.visible_cores)
            .enumerate()
        {
            let a = A::new(
                x + (i % cols) as f32 * cw,
                y + 26. + (i / cols) as f32 * ch,
                cw - 10.,
                ch - 10.,
            );
            c.fill(a, 9., SIDE);
            label(
                c,
                A::new(a.x + 9., a.y + 3., a.w - 59., 19.),
                &format!("CPU {id}"),
                11.5,
                MUTED,
                false,
            );
            c.text(
                A::new(a.x + a.w - 49., a.y + 3., 46., 19.),
                &show(snap.cores[id], "%"),
                11.5,
                TEXT,
                true,
                true,
            );
            chart(
                c,
                A::new(a.x + 3., a.y + 23., a.w - 6., a.h - 26.),
                app.snapshots
                    .iter()
                    .map(|s| s.cores.get(id).copied().flatten()),
                tone,
                false,
            );
        }
    } else if let Some((name, used, total)) = r.capacity {
        label(
            c,
            A::new(x, bottom - 53., width - 118., 28.),
            &if width < 390. {
                format!("{} / {}", bytes(used), bytes(total))
            } else {
                format!("{name}    {} of {} used", bytes(used), bytes(total))
            },
            13.,
            TEXT,
            true,
        );
        label(
            c,
            A::new(x + width - 112., bottom - 53., 112., 28.),
            &format!("{} free", bytes(total - used)),
            12.,
            MUTED,
            false,
        );
        let bar = A::new(x, bottom - 16., width, 7.);
        c.fill(bar, 3.5, HOVER);
        c.fill(
            A {
                w: width * (used / total) as f32,
                ..bar
            },
            3.5,
            tone,
        );
    }
}
fn processes(c: &mut Canvas, app: &mut App, w: f32, h: f32) {
    let input = A::new(12., 50., (w - 166.).min(320.), 32.);
    c.fill(input, 9., SIDE);
    c.outline_alpha(
        input,
        9.,
        if app.searching { TEAL } else { MUTED },
        if app.searching { 180 } else { 48 },
    );
    c.icon(30., 66., 16., "search", MUTED);
    app.query_input.paint(
        c,
        A::new(45., input.y, input.w - 68., input.h),
        &app.query,
        "Search by name or PID",
        13.,
        app.searching,
    );
    app.hits.push((input, Hit::Search));
    if !app.query.is_empty() {
        c.icon(input.x + input.w - 17., 66., 13., "close", MUTED);
        app.hits.push((
            A::new(input.x + input.w - 33., input.y, 33., input.h),
            Hit::Clear,
        ));
    }
    let selected = app.tasks.iter().find(|t| Some(t.id) == app.selected);
    let allowed = selected.is_some_and(|t| t.allowed);
    let end = A::new(w - 144., input.y, 132., input.h);
    c.fill(end, 8., if allowed { HOVER } else { SIDE });
    if allowed {
        app.hits.push((end, Hit::End));
        if app.hover == Some(Hit::End) {
            c.fill_alpha(end, 8., 0xff8877, 35)
        }
    }
    c.text(
        end,
        "End process",
        13.,
        if allowed { TEXT } else { MUTED },
        true,
        true,
    );
    let cols = app.process_columns(w);
    let names = ["Name", "PID", "CPU", "Memory", "GPU", "VRAM", "Disk"];
    let first = (w * 0.265).max(130.);
    let cell = (w - 24. - first) / (cols.len() - 1) as f32;
    let column = |i: usize, y: f32, h: f32| {
        if i == 0 {
            A::new(12., y, first, h)
        } else {
            A::new(12. + first + (i - 1) as f32 * cell, y, cell, h)
        }
    };
    c.fill(A::new(12., 92., w - 24., 32.), 8., SIDE);
    for (i, &k) in cols.iter().enumerate() {
        let a = column(i, 92., 32.);
        let selected = app.sort == k;
        let color = if selected { TEAL } else { MUTED };
        app.hits.push((a, Hit::Column(k)));
        if app.hover == Some(Hit::Column(k)) {
            c.fill(a, 8., HOVER)
        }
        if i == 0 {
            label(
                c,
                A::new(26., 92., first - 38., 32.),
                names[k],
                12.,
                color,
                true,
            )
        } else {
            c.text(A { w: a.w - 10., ..a }, names[k], 12., color, true, true);
        }
        if selected {
            c.icon(
                a.x + a.w - 12.,
                108.,
                12.,
                if app.desc { "chevdown" } else { "chevup" },
                color,
            )
        }
    }
    let row_h = if app.settings.get(Setting::Compact) != 0 {
        32.
    } else {
        36.
    };
    app.rows = (((h - 205.) / row_h) as usize).max(1);
    app.scroll = app.scroll.min(app.order.len().saturating_sub(app.rows));
    for (n, &index) in app.order.iter().skip(app.scroll).take(app.rows).enumerate() {
        let t = &app.tasks[index];
        let y = 125. + n as f32 * row_h;
        let cy = y + row_h / 2.;
        let bounds = A::new(12., y, w - 24., row_h);
        app.hits.push((bounds, Hit::Row(t.id)));
        if app.selected == Some(t.id) {
            c.fill(bounds, 7., SELECT);
            c.fill(A::new(12., y + 5., 3., row_h - 10.), 1.5, TEAL)
        } else if app.hover == Some(Hit::Row(t.id)) {
            c.fill(bounds, 7., SIDE)
        }
        c.fill(A::new(19., y + row_h - 1., w - 38., 1.), 0., LINE);
        let mark = match t.name.as_str() {
            "senin-terminal" => Some(Mark::Terminal),
            "senin-editor" => Some(Mark::Editor),
            "senin-files" => Some(Mark::Files),
            "senin-media" => Some(Mark::Media),
            "senin-settings" => Some(Mark::Settings),
            "senin-software" => Some(Mark::Software),
            "senin-calendar" => Some(Mark::Calendar),
            "senin-calculator" => Some(Mark::Calculator),
            "senin-task-manager" => Some(Mark::TaskManager),
            _ => None,
        };
        if let Some(mark) = mark {
            mark.draw(&mut c.pixels.as_mut(), 23., cy - 11., 22.)
        } else {
            c.icon(34., cy, 17., "apps", MUTED)
        }
        label(
            c,
            A::new(52., y, first - 48., row_h),
            &t.name,
            12.5,
            TEXT,
            true,
        );
        for (i, &k) in cols.iter().enumerate().skip(1) {
            let a = column(i, y, row_h);
            let v = if k == 1 {
                t.id.pid.to_string()
            } else if let Some(value) = t.usage[k - 2] {
                match k {
                    2 | 4 => format!("{value:.1}%"),
                    6 => bytes(value) + "/s",
                    _ => bytes(value),
                }
            } else {
                "—".into()
            };
            c.text(
                A { w: a.w - 8., ..a },
                &v,
                12.,
                if k == 1 || v == "—" { MUTED } else { TEXT },
                false,
                true,
            );
            if k == 2 || k == 4 {
                if let Some(value) = t.usage[k - 2] {
                    c.fill(
                        A::new(
                            a.x + 8.,
                            y + row_h - 5.,
                            (a.w - 22.) * value as f32 / 100.,
                            2.,
                        ),
                        1.,
                        COLORS[(k - 2) / 2],
                    );
                }
            }
        }
    }
    if app.order.is_empty() {
        c.text(
            A::new(20., 139., w - 40., 55.),
            if app.tasks.is_empty() {
                "Reading processes…"
            } else {
                "No matching processes"
            },
            14.,
            MUTED,
            false,
            true,
        );
    }
    if app.rows < app.order.len() {
        let scale = (h - 205.) / app.order.len() as f32;
        c.fill(
            A::new(
                w - 8.,
                125. + scale * app.scroll as f32,
                4.,
                (scale * app.rows as f32).max(6.),
            ),
            2.,
            MUTED,
        );
    }
    let msg = if let Some(t) = selected {
        format!(
            "{}{}",
            if t.allowed { "" } else { "Protected  ·  " },
            if t.path.is_empty() { &t.name } else { &t.path }
        )
    } else if !app.notice.is_empty() {
        app.notice.clone()
    } else {
        "Select a process to see its executable path".into()
    };
    label(
        c,
        A::new(20., h - 76., w - 40., 34.),
        &msg,
        12.,
        MUTED,
        false,
    );
}
