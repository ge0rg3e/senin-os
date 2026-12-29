use super::*;
use catalog::Icon;
use senin_display::Setting;

fn package(id: &str, installed: Option<&str>, pending: bool) -> Package {
    Package {
        id: id.into(),
        name: id.into(),
        description: "Application".into(),
        category: 4,
        size: 12345,
        version: "2".into(),
        installed: installed.map(str::to_owned),
        pending,
        desktop: true,
        icon: Icon::Png(include_bytes!("../assets/notes.png")),
        shots: &[],
    }
}
fn example() -> App {
    let mut app = App::new();
    app.reload(Ok(vec![
        package("galculator", None, false),
        package("mousepad", Some("1"), true),
        package("vlc", Some("1"), true),
    ]));
    app
}
#[test]
fn enter_only_opens_an_active_search_result() {
    let mut app = example();
    app.key(Key::Named(K::Enter), Default::default(), &mut Vec::new());
    assert_eq!(app.detail, None);
    app.key(Key::Text('v'), Default::default(), &mut Vec::new());
    app.key(Key::Named(K::Enter), Default::default(), &mut Vec::new());
    assert_eq!(app.detail, Some(2));
}

#[test]
fn filter_before_upgrading_and_never_assume_success() {
    let mut app = example();
    app.activate(Hit::Page(2));
    for ch in "Mouse".chars() {
        app.key(Key::Text(ch), Default::default(), &mut Vec::new());
    }
    app.activate(Hit::All);
    assert_eq!(app.confirm, Some(Task::Upgrade(vec!["mousepad".into()])));
    app.activate(Hit::Cancel);
    assert!(app.request.is_none());
    app.activate(Hit::All);
    app.activate(Hit::Confirm);
    assert!(app.busy);
    assert_eq!(app.packages[1].installed.as_deref(), Some("1"));
    app.reload(Err(io::Error::other("Terminal unavailable")));
    assert!(!app.busy && app.packages[1].pending);
}
#[test]
fn refresh_is_immediate_and_single_flight() {
    let mut app = example();
    app.key(Key::Named(K::F5), Default::default(), &mut Vec::new());
    assert!(app.confirm.is_none() && app.busy && app.refreshing);
    assert_eq!(app.request.take(), Some(Task::Refresh));
    app.activate(Hit::Refresh);
    assert!(app.request.is_none());
    app.reload(Err(io::Error::other("offline")));
    assert!(!app.busy && !app.refreshing);
    assert_eq!(app.packages.len(), 3);
    app.activate(Hit::Refresh);
    assert_eq!(app.request.take(), Some(Task::Refresh));
}
#[test]
fn reload_keeps_detail_by_package_id() {
    let mut app = example();
    app.activate(Hit::Open(0));
    app.activate(Hit::Action(0));
    assert_eq!(app.confirm, Some(Task::Install("galculator".into())));
    app.activate(Hit::Confirm);
    app.reload(Ok(vec![
        package("abc", None, false),
        package("galculator", Some("2"), false),
    ]));
    assert_eq!(app.detail, Some(1));
    app.activate(Hit::Action(1));
    assert_eq!(app.confirm, Some(Task::Remove("galculator".into())));
    app.activate(Hit::Cancel);
    assert_eq!(app.packages[1].installed.as_deref(), Some("2"));
}
#[test]
fn gallery_wraps_and_back_restores_list() {
    let mut app = example();
    app.packages[0].shots = &[
        ("A", include_bytes!("../assets/lake.png")),
        ("B", include_bytes!("../assets/next.png")),
    ];
    app.scroll = 60;
    app.activate(Hit::Open(0));
    app.key(Key::Named(K::Left), Default::default(), &mut Vec::new());
    assert_eq!(app.shot, 1);
    app.activate(Hit::Zoom);
    app.key(Key::Named(K::Right), Default::default(), &mut Vec::new());
    assert_eq!(app.shot, 0);
    app.key(Key::Named(K::Escape), Default::default(), &mut Vec::new());
    assert!(!app.zoom);
    app.activate(Hit::Back);
    assert_eq!(app.scroll, 60);
    assert!(app.photos.is_empty());
}
#[test]
fn layout_matches_files() {
    let fonts = Fonts::load().expect("Senin desktop fonts");
    let mut app = example();
    let mut cfg = Configure {
        serial: 1,
        width: 746,
        height: 556,
    };
    view::draw(&mut app, cfg, &fonts).unwrap();
    let at = |app: &App, pt| {
        app.hits
            .iter()
            .rev()
            .find(|(area, _)| area.contains(pt))
            .map(|(_, hit)| *hit)
    };
    assert_eq!(at(&app, (9., 50.)), Some(Hit::Search));
    assert_eq!(at(&app, (610., 22.)), Some(Hit::Refresh));
    assert_eq!(at(&app, (590., 22.)), None);
    assert_eq!(at(&app, (8., 88.)), Some(Hit::Page(0)));
    assert_eq!(at(&app, (175., 115.)), Some(Hit::Page(0)));
    assert_eq!(at(&app, (176., 115.)), None);
    assert_eq!(at(&app, (24., 118.)), Some(Hit::Page(1)));
    assert_eq!(at(&app, (196., 116.)), Some(Hit::Open(0)));
    assert_eq!(at(&app, (678., 116.)), Some(Hit::Action(0)));
    app.activate(Hit::Open(0));
    app.settings.set(Setting::LightTheme, 1);
    app.settings.set(Setting::LargeText, 1);
    cfg.width = 376;
    cfg.height = 285;
    view::draw(&mut app, cfg, &fonts).unwrap();
    assert_eq!(at(&app, (31., 240.)), Some(Hit::Page(6)));
    assert_eq!(at(&app, (31., 273.)), Some(Hit::Page(7)));
    assert_eq!(at(&app, (70., 22.)), Some(Hit::Back));
}
#[test]
#[ignore = "requires Senin with Debian package lists"]
fn live_catalog() {
    let packages = catalog::load().unwrap();
    println!("{} packages", packages.len());
    let calc = packages.iter().find(|p| p.id == "galculator").unwrap();
    println!(
        "Galculator {:?} -> {} pending={}",
        calc.installed, calc.version, calc.pending
    );
    assert!(packages.len() > 100);
    assert!(packages
        .iter()
        .any(|p| p.id == "senin-media" && p.shots.len() == 3 && !p.removable()));
    assert!(packages
        .iter()
        .any(|p| p.id == "openbox" && p.installed.is_some() && !p.removable()));
}

#[test]
fn update_all_only_includes_applications() {
    let mut app = example();
    let mut system = package("libc6", Some("1"), true);
    system.desktop = false;
    app.packages.push(system);
    app.activate(Hit::Page(2));
    app.activate(Hit::All);
    assert_eq!(
        app.confirm,
        Some(Task::Upgrade(vec!["mousepad".into(), "vlc".into()]))
    );
}

#[test]
fn back_and_forward_restore_the_package_after_reordering() {
    let mut app = example();
    let mods = senin_display::Modifiers {
        alt: true,
        ..Default::default()
    };
    app.query = "vlc".into();
    app.activate(Hit::Open(2));
    app.key(Key::Named(K::Left), mods, &mut Vec::new());
    assert_eq!(app.detail, None);
    assert_eq!(app.query, "vlc");
    app.packages.swap(0, 2);
    app.key(Key::Named(K::Right), mods, &mut Vec::new());
    assert_eq!(app.detail, Some(0));
}
