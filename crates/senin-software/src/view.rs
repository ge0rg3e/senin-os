use super::catalog::bytes;
use super::desktop::Status;
use super::{catalog::Icon, App, Hit, Package, PAGES};
use senin_display::{Configure, Setting};
use senin_ui::{
    Area as A, Canvas, Fonts, Mark, Pixmap, BG, HEADER_HEIGHT, HOVER, MUTED, SIDE, TEAL, TEXT,
    WELL, WINDOW_GUTTER,
};
use std::io;

fn light(app: &App) -> bool {
    app.settings.get(Setting::LightTheme) != 0
}
fn field_color(app: &App) -> u32 {
    if light(app) {
        WELL
    } else {
        0x242527
    }
}
fn icon(c: &mut Canvas, app: &App, p: &Package, a: A) {
    match p.icon {
        Icon::Native(mark) => c.photo(a, mark.image()),
        Icon::Png(data) => {
            if let Some(img) = app
                .icons
                .get(&p.id)
                .and_then(|b| Pixmap::decode_png(b).ok())
                .or_else(|| Pixmap::decode_png(data).ok())
            {
                c.photo(a, &img)
            }
        }
    }
}
fn screenshot(c: &mut Canvas, a: A, img: &Pixmap, r: f32) {
    let scale = (a.w / img.width() as f32).min(a.h / img.height() as f32);
    let (w, h) = (scale * img.width() as f32, scale * img.height() as f32);
    c.photo_rounded(
        A::new(a.x + (a.w - w) / 2., a.y + (a.h - h) / 2., w, h),
        img,
        r,
    )
}
fn heading(c: &mut Canvas, x: f32, y: f32, w: f32, title: &str) {
    c.text(A::new(x, y - 10., w, 16.), title, 13., TEXT, true, false);
    let len = (c.label_width(title, 13.) + 14.).round();
    if len < w {
        c.fill_alpha(A::new(x + len, y.round(), w - len, 1.), 0., TEXT, 18)
    }
}
fn button(c: &mut Canvas, app: &mut App, hit: Hit, a: A, label: &str, primary: bool) {
    app.hits.push((a, hit));
    c.fill(
        a,
        11.,
        if app.hover == Some(hit) {
            HOVER
        } else {
            field_color(app)
        },
    );
    c.outline_alpha(a, 11., TEXT, 19);
    c.text(
        A::new(a.x, a.y - 0.5, a.w, a.h),
        label,
        12.5,
        if primary { TEAL } else { TEXT },
        false,
        true,
    );
}
fn action(c: &mut Canvas, app: &mut App, i: usize, right: f32, y: f32) {
    let p = &app.packages[i];
    let label = if p.pending {
        "Update"
    } else if p.installed.is_none() {
        "Install"
    } else if app.detail.is_some() && p.removable() {
        "Remove"
    } else {
        "Installed"
    };
    if app.detail.is_some() && label == "Installed" {
        c.text(
            A::new(right - 94., y - 17., 94., 34.),
            label,
            12.5,
            MUTED,
            false,
            true,
        );
        return;
    }
    let w = (c.label_width(label, 12.5) + 24.).max(84.);
    button(
        c,
        app,
        Hit::Action(i),
        A::new(right - w, y - 17., w, 34.),
        label,
        app.detail.is_some(),
    );
}
fn sidebar(c: &mut Canvas, app: &mut App, side: f32, h: f32) {
    c.fill(A::new(0., 0., side, h), 0., SIDE);
    c.fill(A::new(side, 0., 1., h), 0., 0x343537);
    let compact = side < 100.;
    if !compact {
        c.text(
            A::new(45., 0., side - 48., HEADER_HEIGHT),
            "Software",
            14.,
            TEXT,
            true,
            false,
        );
    }
    let field = A::new(8., HEADER_HEIGHT + 5., side - 16., 30.);
    app.hits.push((field, Hit::Search));
    c.fill(field, 10., WELL);
    c.outline_alpha(
        field,
        10.,
        if app.search { TEAL } else { 0xffffff },
        if app.search { 200 } else { 20 },
    );
    c.icon(
        if compact { 24. } else { field.x + 18. },
        HEADER_HEIGHT + 20.,
        16.,
        "search",
        MUTED,
    );
    if !compact {
        let empty = app.query.is_empty();
        let value = if app.search {
            format!("{}|", app.query)
        } else if empty {
            "Search apps".into()
        } else {
            app.query.clone()
        };
        c.text(
            A::new(
                field.x + 35.,
                field.y,
                field.w - if empty { 42. } else { 63. },
                field.h,
            ),
            &value,
            12.5,
            if empty && !app.search { MUTED } else { TEXT },
            false,
            false,
        );
        if !empty {
            let a = A::new(field.x + field.w - 28., field.y, 26., field.h);
            app.hits.push((a, Hit::Clear));
            c.symbol(a, "close", MUTED)
        }
    }
    let first = HEADER_HEIGHT + 44.;
    let step = ((h - first - 4.) / PAGES.len() as f32).clamp(18., 30.);
    for (i, name) in PAGES.iter().enumerate() {
        let a = A::new(8., first + i as f32 * step, side - 16., step - 2.);
        let cy = a.y + a.h / 2.;
        let hit = Hit::Page(i);
        app.hits.push((a, hit));
        let on = i == app.page;
        if on {
            if app.settings.get(Setting::Accent) == 0 {
                c.fill(a, 9., senin_ui::SELECT)
            } else {
                c.fill_alpha(a, 9., TEAL, 29)
            }
        } else if app.hover == Some(hit) {
            c.fill(a, 9., HOVER)
        }
        let color = if on { TEAL } else { MUTED };
        c.icon(
            24.,
            cy,
            16.,
            [
                "apps", "package", "updates", "globe", "notebook", "photo", "code", "case",
                "sliders",
            ][i],
            color,
        );
        if compact {
            continue;
        }
        c.text(
            A::new(41., a.y, side - 50., a.h),
            name,
            12.5,
            if on { TEAL } else { TEXT },
            on,
            false,
        );
        if i == 2 {
            let count = app.packages.iter().filter(|p| p.pending).count()
                + usize::from(matches!(app.desktop.status, Status::Available(_)));
            if count > 0 {
                c.text(
                    A::new(side - 48., a.y, 36., a.h),
                    &count.to_string(),
                    11.,
                    TEAL,
                    true,
                    true,
                )
            }
        }
    }
}
fn desktop_update(c: &mut Canvas, app: &mut App, x: f32, y: f32, w: f32) -> f32 {
    let available = matches!(app.desktop.status, Status::Available(_));
    let rollback = app.desktop.previous.is_some() && app.desktop.can_check();
    let check = app.desktop.can_check()
        && !matches!(app.desktop.status, Status::Unavailable | Status::Live);
    let controls = !app.busy && (check || rollback);
    let stacked = w < if rollback { 492. } else { 392. };
    let h = if stacked && controls { 112. } else { 74. };
    let card = A::new(x, y, w, h);
    c.fill(card, 14., SIDE);
    c.outline_alpha(
        card,
        14.,
        if available { TEAL } else { TEXT },
        if available { 95 } else { 22 },
    );
    c.fill_alpha(A::new(x + 13., y + 18., 38., 38.), 11., TEAL, 24);
    c.icon(x + 32., y + 37., 20., "updates", TEAL);
    let mut right = x + w - 12.;
    let by = y + h - if stacked { 44. } else { 54. };
    if controls {
        if check {
            let (hit, label) = if available {
                (Hit::UpdateDesktop, "Update")
            } else if matches!(app.desktop.status, Status::Failed | Status::MissingKey) {
                (Hit::CheckDesktop, "Retry")
            } else {
                (Hit::CheckDesktop, "Check")
            };
            right -= 84.;
            button(c, app, hit, A::new(right, by, 84., 34.), label, true);
            right -= 8.;
        }
        if rollback {
            right -= 88.;
            button(
                c,
                app,
                Hit::RollbackDesktop,
                A::new(right, by, 88., 34.),
                "Roll back",
                false,
            );
            right -= 8.;
        }
    }
    let label_width = if stacked { w - 74. } else { right - x - 62. };
    let title = match &app.desktop.version {
        Some(version) => format!("Senin Desktop · {version}"),
        None => "Senin Desktop".into(),
    };
    c.text(
        A::new(x + 62., y + 14., label_width, 21.),
        &title,
        13.5,
        TEXT,
        true,
        false,
    );
    c.text(
        A::new(x + 62., y + 37., label_width, 21.),
        &app.desktop.description(),
        12.,
        if available { TEAL } else { MUTED },
        false,
        false,
    );
    y + h + 26.
}

fn driver_list(c: &mut Canvas, app: &mut App, x: f32, w: f32, offset: f32) -> f32 {
    let mut y = HEADER_HEIGHT + offset + 12. - app.scroll as f32;
    let available = !app.busy && !app.scanning;
    heading(c, x, y + 17., w - 98., "Graphics cards");
    if available {
        button(
            c,
            app,
            Hit::ScanDrivers,
            A::new(x + w - 86., y, 86., 32.),
            "Rescan",
            false,
        );
    }
    y += 46.;
    let cards = match &app.drivers {
        Some(Ok(cards)) if !cards.is_empty() => cards,
        other => {
            let text = match other {
                None => "Checking graphics hardware…",
                Some(Ok(_)) => "No PCI graphics cards detected.",
                Some(Err(_)) => "Could not read PCI devices. Try scanning again.",
            };
            c.text(A::new(x, y, w, 26.), text, 13., MUTED, false, false);
            return y + 36.;
        }
    };
    let mut actions = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        let mut lines = vec![String::new()];
        for word in card.status.split_whitespace() {
            let line = lines.last_mut().unwrap();
            if !line.is_empty() && c.label_width(&format!("{line} {word}"), 12.5) > w - 34. {
                lines.push(word.to_owned());
            } else {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
            }
        }
        let height = 88. + lines.len() as f32 * 20. + if card.install.is_some() { 48. } else { 0. };
        let area = A::new(x, y, w, height);
        c.fill(area, 14., SIDE);
        c.outline_alpha(area, 14., TEXT, 22);
        c.fill_alpha(A::new(x + 15., y + 15., 40., 40.), 11., TEAL, 24);
        c.icon(x + 35., y + 35., 21., "activity", TEAL);
        c.text(
            A::new(x + 66., y + 12., w - 80., 22.),
            &card.name,
            14.,
            TEXT,
            true,
            false,
        );
        c.text(
            A::new(x + 66., y + 35., w - 80., 20.),
            &card.detail,
            12.,
            MUTED,
            false,
            false,
        );
        c.fill_alpha(A::new(x + 16., y + 66., w - 32., 1.), 0., TEXT, 18);
        for (n, line) in lines.iter().enumerate() {
            c.text(
                A::new(x + 16., y + 76. + n as f32 * 20., w - 32., 20.),
                line,
                12.5,
                TEXT,
                false,
                false,
            );
        }
        if available {
            if let Some(driver) = card.install {
                let label = match driver {
                    crate::drivers::Driver::Detector => "Set up detection",
                    crate::drivers::Driver::NvidiaVulkan => "Install Vulkan",
                    _ => "Install driver",
                };
                let width = (c.label_width(label, 12.5) + 32.).ceil();
                actions.push((
                    i,
                    A::new(x + w - width - 14., y + height - 48., width, 34.),
                    label,
                ));
            }
        }
        y += height + 12.;
    }
    for (i, area, label) in actions {
        button(c, app, Hit::InstallDriver(i), area, label, true);
    }
    y
}

fn list(c: &mut Canvas, app: &mut App, x: f32, w: f32, offset: f32) -> f32 {
    let ids = app.filtered();
    let mut y = HEADER_HEIGHT + offset + 20. - app.scroll as f32;
    if app.page == 2 && app.query.is_empty() {
        y = desktop_update(c, app, x, y - 8., w);
    }
    if app.packages.is_empty() && app.busy {
        // Match the catalogue geometry without presenting fake interactive rows.
        c.fill_alpha(A::new(x, y - 6., w.min(108.), 12.), 5., TEXT, 24);
        y += 52.;
        while y < c.pixels.height() as f32 {
            c.fill_alpha(A::new(x, y - 15., 30., 30.), 7., TEXT, 18);
            c.fill_alpha(
                A::new(x + 43., y - 12., (w - 56.).min(90.), 10.),
                5.,
                TEXT,
                22,
            );
            c.fill_alpha(
                A::new(x + 43., y + 5., (w - 56.).min(155.), 8.),
                4.,
                TEXT,
                13,
            );
            y += 58.;
        }
        return HEADER_HEIGHT;
    }
    if app.error.is_some() && ids.is_empty() {
        return y;
    }
    if ids.is_empty() {
        heading(
            c,
            x,
            y,
            w,
            if !app.query.is_empty() {
                "No matching apps"
            } else if app.page == 2 {
                "No updates in the local index"
            } else {
                "No applications found"
            },
        );
        return y + 32.;
    }
    if app.page == 2 {
        let total: u64 = ids.iter().map(|&i| app.packages[i].size).sum();
        c.text(
            A::new(x, y - 10., w - 96., 22.),
            &format!("{} available · {}", ids.len(), bytes(total)),
            13.,
            MUTED,
            false,
            false,
        );
        button(
            c,
            app,
            Hit::All,
            A::new(x + w - 106., y - 15., 106., 34.),
            "Update listed",
            true,
        );
        y += 41.;
    }
    let groups = if app.page == 0 && app.query.is_empty() {
        let mut remaining = ids;
        let mut groups = Vec::new();
        for (title, picks) in [
            ("Work & creativity", ["galculator", "mousepad", "inkscape"]),
            ("Internet & media", ["firefox-esr", "senin-media", "vlc"]),
        ] {
            let mut rows = Vec::new();
            for id in picks {
                if let Some(pos) = remaining.iter().position(|&i| app.packages[i].id == id) {
                    rows.push(remaining.remove(pos));
                }
            }
            if !rows.is_empty() {
                groups.push((title, rows));
            }
        }
        groups.push(("All applications", remaining));
        groups
    } else {
        vec![(
            if app.page == 2 {
                "Application updates"
            } else if !app.query.is_empty() {
                "Search results"
            } else if app.page == 1 {
                "On this device"
            } else {
                "Applications"
            },
            ids,
        )]
    };
    for (title, items) in groups {
        heading(c, x, y, w, title);
        y += 52.;
        for i in items {
            if y + 24. < HEADER_HEIGHT || y - 24. > c.pixels.height() as f32 {
                y += 58.;
                continue;
            }
            let p = &app.packages[i];
            let a = A::new(x, y - 24., w - 98., 48.);
            app.hits.push((a, Hit::Open(i)));
            if app.hover == Some(Hit::Open(i)) {
                c.fill(a, 7., HOVER)
            }
            icon(c, app, p, A::new(x, y - 15., 30., 30.));
            c.text(
                A::new(x + 43., y - 17., a.w - 44., 17.),
                &p.name,
                13.,
                TEXT,
                false,
                false,
            );
            let version;
            let sub = if app.page == 2 {
                version = format!(
                    "{} → {} · {}",
                    p.installed.as_deref().unwrap_or_default(),
                    p.version,
                    bytes(p.size)
                );
                &version
            } else {
                p.description.as_str()
            };
            c.text(
                A::new(x + 43., y, w - 145., 16.),
                sub,
                11.7,
                MUTED,
                false,
                false,
            );
            action(c, app, i, x + w, y);
            y += 58.;
        }
        y += 3.;
    }
    y - 12.
}
fn details(c: &mut Canvas, app: &mut App, i: usize, x: f32, w: f32, offset: f32) -> f32 {
    let p = &app.packages[i];
    let top = HEADER_HEIGHT + offset + 28. - app.scroll as f32;
    icon(c, app, p, A::new(x, top - 21., 42., 42.));
    c.text(
        A::new(x + 54., top - 18., w - 158., 18.),
        &p.name,
        14.,
        TEXT,
        true,
        false,
    );
    c.text(
        A::new(x + 54., top, w - 158., 17.),
        &p.description,
        11.7,
        MUTED,
        false,
        false,
    );
    action(c, app, i, x + w, top);
    let mut y = top + 51.;
    if app.packages[i].pending && app.packages[i].removable() {
        button(
            c,
            app,
            Hit::Remove(i),
            A::new(x + w - 84., top + 24., 84., 34.),
            "Remove",
            false,
        );
        y += 42.;
    }
    let p = &app.packages[i];
    if !app.photos.is_empty() {
        heading(c, x, y, w, "Screenshots");
        y += 20.;
        let gallery = w.min(680.);
        let multi = app.photos.len() > 1;
        let pw = if multi {
            (gallery * 0.79 - 12.).round()
        } else {
            gallery
        };
        let ph = (pw * 9. / 16.).round();
        let a = A::new(x, y, pw, ph);
        screenshot(c, a, app.photos[app.shot].at(pw), 10.);
        app.hits.push((a, Hit::Zoom));
        if multi {
            let tw = gallery - pw - 12.;
            let th = (tw - 8.) * 9. / 16. + 8.;
            let mut ty = y + (ph - (th + 9.) * app.photos.len() as f32 + 9.) / 2.;
            for (n, img) in app.photos.iter().enumerate() {
                let a = A::new(x + pw + 12., ty.round(), tw, th.round());
                app.hits.push((a, Hit::Photo(n)));
                if n == app.shot {
                    c.outline_alpha(a, 10., TEAL, 255);
                    c.outline_alpha(a.inset(1.), 9., TEAL, 255)
                } else if app.hover == Some(Hit::Photo(n)) {
                    c.fill(a, 10., HOVER)
                }
                screenshot(c, a.inset(4.), img.at(tw - 8.), 6.);
                ty += th + 9.;
            }
        }
        y += ph + 28.;
    }
    heading(c, x, y, w, "About");
    y += 20.;
    let mut line = String::new();
    let about = if p.native() {
        format!(
            "{}. Included with Senin OS and updated with the desktop.",
            p.description
        )
    } else {
        format!("{} · {}", p.id, p.description)
    };
    for word in about.split_whitespace() {
        if !line.is_empty() && c.label_width(&line, 13.) + c.label_width(word, 13.) + 5. > w {
            c.text(A::new(x, y, w, 20.), &line, 13., TEXT, false, false);
            line.clear();
            y += 20.;
        }
        if !line.is_empty() {
            line.push(' ')
        }
        line.push_str(word);
    }
    c.text(A::new(x, y, w, 20.), &line, 13., TEXT, false, false);
    let source = if p.native() {
        "Senin OS".to_string()
    } else if p.size == 0 {
        "Local package".into()
    } else {
        format!("APT · {}", bytes(p.size))
    };
    c.text(
        A::new(x, y + 29., w, 18.),
        &format!(
            "{}     ·     Version {}     ·     {}",
            PAGES[p.category], p.version, source
        ),
        11.5,
        MUTED,
        false,
        false,
    );
    y + 65.
}
fn overlay(c: &mut Canvas, app: &mut App, w: f32, h: f32) {
    app.hits.clear();
    c.dim(185);
    if app.zoom {
        let width = (w - 32.).min((h - 80.) * 16. / 9.).max(1.);
        let height = width * 9. / 16.;
        let a = A::new((w - width) / 2., (h - height - 48.) / 2., width, height);
        screenshot(c, a, app.photos[app.shot].at(width), 9.);
        app.hits.push((a, Hit::Zoom));
        let y = a.y + height + 6.;
        c.fill(A::new(a.x, y - 3., width, 40.), 9., BG);
        let p = &app.packages[app.detail.unwrap()];
        let title = p.shots.get(app.shot).map_or(p.name.as_str(), |s| s.0);
        c.text(
            A::new(a.x + 5., y, width - 130., 34.),
            &format!("{}   {} / {}", title, app.shot + 1, app.photos.len()),
            13.,
            TEXT,
            false,
            false,
        );
        for (n, (hit, name)) in [
            (Hit::Zoom, "close"),
            (Hit::Step(1), "right"),
            (Hit::Step(-1), "left"),
        ]
        .into_iter()
        .enumerate()
        {
            if n > 0 && app.photos.len() == 1 {
                break;
            }
            let a = A::new(a.x + width - 39. * (n + 1) as f32, y, 36., 34.);
            app.hits.push((a, hit));
            if app.hover == Some(hit) {
                c.fill(a, 8., HOVER)
            }
            c.symbol(a, name, TEXT);
        }
    } else {
        let task = app.confirm.as_ref().unwrap();
        let title = task.title();
        let label = task.label();
        let width = (w - 32.).clamp(280., 430.);
        let a = A::new((w - width) / 2., (h - 148.) / 2., width, 148.);
        c.fill(a, 16., SIDE);
        c.text(
            A::new(a.x + 18., a.y + 13., width - 36., 32.),
            &title,
            14.,
            TEXT,
            true,
            false,
        );
        c.text(
            A::new(a.x + 18., a.y + 45., width - 36., 28.),
            if task.is_desktop() {
                "Authorize in Terminal, then sign out and back in."
            } else {
                "Review and authorize in Terminal."
            },
            12.5,
            MUTED,
            false,
            false,
        );
        button(
            c,
            app,
            Hit::Cancel,
            A::new(a.x + width - 204., a.y + 94., 84., 34.),
            "Cancel",
            false,
        );
        button(
            c,
            app,
            Hit::Confirm,
            A::new(a.x + width - 108., a.y + 94., 90., 34.),
            label,
            true,
        );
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
    let side = if w < 540. { 48. } else { 184. };
    let x = side + 12.;
    let width = (w - x - 12.).max(100.);
    loop {
        app.hits.clear();
        c.fill(A::new(0., 0., w, h), 0., BG);
        let offset = if let Some(err) = &app.error {
            c.text(
                A::new(x, HEADER_HEIGHT + 6. - app.scroll as f32, width, 24.),
                err,
                12.5,
                TEAL,
                false,
                false,
            );
            34.
        } else {
            0.
        };
        let end = if let Some(i) = app.detail {
            details(&mut c, app, i, x, width, offset)
        } else if app.page == super::DRIVERS {
            driver_list(&mut c, app, x, width, offset)
        } else {
            list(&mut c, app, x, width, offset)
        };
        app.limit = (end + app.scroll as f32 - h).ceil().max(0.) as i32;
        if app.scroll <= app.limit {
            break;
        }
        app.scroll = app.limit;
    }
    for (a, _) in &mut app.hits {
        if a.y < HEADER_HEIGHT {
            a.h -= HEADER_HEIGHT - a.y;
            a.y = HEADER_HEIGHT;
        }
    }
    c.fill(A::new(0., 0., w, HEADER_HEIGHT), 0., BG);
    sidebar(&mut c, app, side, h);
    let (name, left) = if side <= 100. && app.search {
        (
            if app.query.is_empty() {
                "Search apps"
            } else {
                app.query.as_str()
            },
            x,
        )
    } else if let Some(i) = app.detail {
        let a = A::new(x - 5., 7., 30., 30.);
        app.hits.push((a, Hit::Back));
        if app.hover == Some(Hit::Back) {
            c.fill(a, 7., HOVER)
        }
        c.icon(x + 10., HEADER_HEIGHT / 2., 16., "left", TEXT);
        (app.packages[i].name.as_str(), x + 32.)
    } else {
        (PAGES[app.page], x)
    };
    let terminal = w >= 560. && app.busy && !app.refreshing && !app.packages.is_empty();
    let width = if terminal {
        c.label_width("Check Terminal…", 12.5).ceil() + 40.
    } else {
        34.
    };
    let status = A::new(w - WINDOW_GUTTER - 4. - width, 5., width, 34.);
    c.text(
        A::new(left, 0., status.x - left - 6., HEADER_HEIGHT),
        name,
        16.,
        TEXT,
        true,
        false,
    );
    if !app.busy {
        app.hits.push((status, Hit::Refresh));
        if app.hover == Some(Hit::Refresh) {
            c.fill(status, 8., HOVER)
        }
    }
    let tint = if app.refreshing { TEAL } else { MUTED };
    c.icon(status.x + 17., 22., 16., "updates", tint);
    if terminal {
        c.text(
            A::new(status.x + 31., 5., width - 40., 34.),
            "Check Terminal…",
            12.5,
            MUTED,
            false,
            false,
        )
    }
    app.chrome.paint(
        c.pixels.data_mut(),
        cfg.width,
        cfg.height,
        Mark::Software,
        app.settings.get(Setting::LightTheme) != 0,
    );
    if app.zoom || app.confirm.is_some() {
        overlay(&mut c, app, w, h)
    }
    Ok(c.pixels)
}
