use super::*;
use display::Modifiers;
use std::fs;

fn date(s: &str) -> Date {
    s.parse().unwrap()
}
#[test]
fn ranges_and_month_ends() {
    let d = date("2024-01-31");
    assert_eq!(step(d, View::Month, true), date("2024-02-29"));
    assert_eq!(step(d, View::Week, false), date("2024-01-24"));
    assert_eq!(step(d, View::Agenda, true), date("2024-03-02"));
    assert_eq!(monday(date("2027-01-02")), date("2026-12-28"));
}
#[test]
fn invalid_events_and_all_day() {
    let mut d = Draft::new(date("2027-01-02"), None);
    assert!(d.entry().is_err());
    d.fields[0] = "  Run ".into();
    d.fields[3] = "08:00".into();
    assert!(d.entry().is_err());
    d.all_day = true;
    let e = d.entry().unwrap();
    assert_eq!(e.title, "Run");
    assert_eq!(e.hours, None);
    d.fields[1] = "2027-02-29".into();
    assert!(d.entry().is_err());
}
fn click(app: &mut App, hit: Hit) {
    let (a, _) = app
        .hits
        .iter()
        .find(|(_, h)| *h == hit)
        .unwrap_or_else(|| panic!("missing {hit:?}"));
    let (x, y) = ((a.x + a.w / 2.) as i32, (a.y + a.h / 2.) as i32);
    for pressed in [true, false] {
        app.input(
            &mut vec![],
            Event::Button {
                x,
                y,
                pressed,
                modifiers: Modifiers::default(),
            },
            986.,
        )
        .unwrap();
    }
}
fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        app.input(
            &mut vec![],
            Event::Key {
                key: Key::Text(ch),
                modifiers: Modifiers::default(),
            },
            986.,
        )
        .unwrap();
    }
}
#[test]
fn native_controls_and_storage() {
    let root = std::env::temp_dir().join(format!("senin-cal-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("events.json");
    let mut app = App::new(path.clone()).unwrap();
    let fonts = Fonts::load().unwrap();
    let render = |app: &mut App, name: &str, width, height| {
        app.motion.update(
            Instant::now(),
            app.view,
            app.draft.is_some(),
            app.visible,
            true,
        );
        let img = view::draw(
            app,
            Configure {
                serial: 1,
                width,
                height,
            },
            &fonts,
        )
        .unwrap();
        if let Some(dir) = std::env::var_os("SENIN_CALENDAR_TEST_FRAMES") {
            img.save_png(PathBuf::from(dir).join(format!("{name}.png")))
                .unwrap()
        }
    };
    let day = app.selected;
    render(&mut app, "empty", 986, 650);
    click(&mut app, Hit::Add(day));
    type_text(&mut app, "Morning run");
    render(&mut app, "editor", 986, 650);
    click(&mut app, Hit::ChooseDate);
    render(&mut app, "date-picker", 986, 650);
    click(&mut app, Hit::PickDate(day));
    render(&mut app, "chosen", 986, 650);
    click(&mut app, Hit::ChooseTime(2));
    for key in [K::Down, K::Enter] {
        app.input(
            &mut vec![],
            Event::Key {
                key: Key::Named(key),
                modifiers: Modifiers::default(),
            },
            986.,
        )
        .unwrap();
    }
    assert_eq!(app.draft.as_ref().unwrap().fields[2], "09:15");
    render(&mut app, "time", 986, 650);
    click(&mut app, Hit::ChooseCategory);
    for key in [K::Down, K::Down, K::Down, K::Enter] {
        app.input(
            &mut vec![],
            Event::Key {
                key: Key::Named(key),
                modifiers: Modifiers::default(),
            },
            986.,
        )
        .unwrap();
    }
    render(&mut app, "fitness", 986, 650);
    click(&mut app, Hit::Save);
    assert_eq!(app.entries[0].category, Category::Fitness);
    assert!(save(&path, &[], &[]).is_err());
    let mut app = App::new(path.clone()).unwrap();
    assert_eq!(app.entries[0].title, "Morning run");
    render(&mut app, "month", 986, 650);
    click(&mut app, Hit::Search);
    type_text(&mut app, "MORN");
    render(&mut app, "search", 986, 650);
    click(&mut app, Hit::Edit(0));
    type_text(&mut app, "Lunch with Alex");
    render(&mut app, "edit", 986, 650);
    click(&mut app, Hit::AllDay);
    render(&mut app, "all-day", 986, 650);
    click(&mut app, Hit::Save);
    assert_eq!(app.entries[0].hours, None);
    assert_eq!(app.entries[0].title, "Lunch with Alex");
    render(&mut app, "compact", 764, 545);
    click(&mut app, Hit::Filter(Category::Fitness));
    render(&mut app, "filtered", 986, 650);
    assert!(!app.hits.iter().any(|(_, h)| *h == Hit::Edit(0)));
    click(&mut app, Hit::Filter(Category::Fitness));
    click(&mut app, Hit::View(View::Week));
    render(&mut app, "week", 986, 650);
    click(&mut app, Hit::View(View::Agenda));
    render(&mut app, "agenda", 986, 650);
    click(&mut app, Hit::Edit(0));
    render(&mut app, "before-delete", 986, 650);
    click(&mut app, Hit::Delete);
    render(&mut app, "confirm", 986, 650);
    click(&mut app, Hit::Delete);
    assert!(load(&path).unwrap().is_empty());
    for (name, category) in [
        ("Morning run", Category::Fitness),
        ("Lunch with Alex", Category::Personal),
    ] {
        let mut d = Draft::new(day, None);
        d.fields[0] = name.into();
        d.category = category;
        app.entries.push(d.entry().unwrap());
    }
    app.activate(Hit::View(View::Month));
    render(&mut app, "dots", 764, 545);
    let dots: Vec<_> = app
        .hits
        .iter()
        .filter(|(a, h)| matches!(h, Hit::Edit(_)) && a.x > app.sidebar)
        .collect();
    assert_eq!(dots.len(), 2);
    assert!(dots[0].0.x + dots[0].0.w <= dots[1].0.x);
    app.activate(Hit::View(View::Agenda));
    app.hover = Some(Hit::Add(day));
    app.pointer = (35., 500.);
    render(&mut app, "agenda-hover", 986, 650);
    app.pointer = (230., 133.);
    render(&mut app, "agenda-row", 986, 650);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn keyboard_and_live_reduced_motion_finish_transitions() {
    let path = std::env::temp_dir().join(format!("senin-motion-{}.json", std::process::id()));
    let mut app = App::new(path).unwrap();
    let input = |app: &mut App, event| app.input(&mut vec![], event, 986.).unwrap();
    let day = app.selected;
    app.hits
        .push((Area::new(870., 47., 100., 30.), Hit::Add(day)));
    click(&mut app, Hit::Add(day));
    assert!(app.motion.running());
    let mut settings = Settings::default();
    settings.set(display::Setting::ReducedMotion, 1);
    assert!(input(&mut app, Event::Settings(settings)));
    assert_eq!(app.motion.openness, 1.);
    assert!(!app.motion.running());
    app.hits = vec![(Area::new(500., 480., 74., 30.), Hit::Cancel)];
    click(&mut app, Hit::Cancel);
    assert_eq!(app.motion.openness, 0.);
    assert!(!app.motion.running());
    input(&mut app, Event::Settings(Settings::default()));
    type_text(&mut app, "3");
    assert_eq!(app.motion.indicator, 2.);
    assert!(!app.motion.running());
}

#[test]
fn taskbar_targets_reload_data_and_preserve_unfinished_edits() {
    let root = std::env::temp_dir().join(format!("senin-cal-target-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("events.json");
    let mut app = App::new(path.clone()).unwrap();
    let mut entry = Draft::new(date("2028-02-29"), None);
    entry.fields[0] = "Appointments".into();
    let entry = entry.entry().unwrap();
    save(&path, &[], std::slice::from_ref(&entry)).unwrap();
    let request = |app: &mut App, day: &str, event| {
        app.input(
            &mut vec![],
            Event::CalendarDate {
                date: day.into(),
                event,
            },
            986.,
        )
        .unwrap()
    };
    request(&mut app, "2028-02-29", Some(entry.preview_id()));
    assert_eq!(app.draft.as_ref().unwrap().index, Some(0));
    request(&mut app, "2028-03-01", None);
    assert_eq!(app.draft.as_ref().unwrap().fields[1], "2028-03-01");
    type_text(&mut app, "Unsaved");
    request(&mut app, "2028-03-02", None);
    assert_eq!(app.draft.as_ref().unwrap().fields[0], "Unsaved");
    app.activate(Hit::Cancel);
    assert_eq!(app.draft.as_ref().unwrap().fields[1], "2028-03-02");
    request(
        &mut app,
        "2028-02-29",
        Some(entry.preview_id().wrapping_add(1)),
    );
    assert!(app.draft.is_none());
    assert_eq!(app.selected, entry.date);
    fs::remove_dir_all(root).unwrap();
}
