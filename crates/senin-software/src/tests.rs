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
    app.key(Key::Named(K::Enter), false);
    assert_eq!(app.detail, None);
    app.key(Key::Text('v'), false);
    app.key(Key::Named(K::Enter), false);
    assert_eq!(app.detail, Some(2));
}

#[test]
fn filter_before_upgrading_and_never_assume_success() {
    let mut app = example();
    app.activate(Hit::Page(2));
    for ch in "Mouse".chars() {
        app.key(Key::Text(ch), false);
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
    app.key(Key::Named(K::F5), false);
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
    app.key(Key::Named(K::Left), false);
    assert_eq!(app.shot, 1);
    app.activate(Hit::Zoom);
    app.key(Key::Named(K::Right), false);
    assert_eq!(app.shot, 0);
    app.key(Key::Named(K::Escape), false);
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
    assert_eq!(at(&app, (31., 250.)), Some(Hit::Page(7)));
    assert_eq!(at(&app, (31., 273.)), Some(Hit::Page(DRIVERS)));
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
fn desktop_actions_are_separate_and_require_confirmation() {
    let mut app = example();
    app.activate(Hit::Page(2));
    app.desktop.version = Some("1.0.0".into());
    app.desktop.status = Status::MissingKey;
    app.activate(Hit::UpdateDesktop);
    app.activate(Hit::RollbackDesktop);
    assert!(app.confirm.is_none());
    app.desktop.status = Status::Available("1.1.0".into());
    app.activate(Hit::All);
    assert!(matches!(app.confirm, Some(Task::Upgrade(_))));
    app.activate(Hit::Cancel);
    app.activate(Hit::UpdateDesktop);
    assert_eq!(app.confirm, Some(Task::UpdateDesktop));
    assert!(app.request.is_none());
    app.activate(Hit::Confirm);
    assert_eq!(app.request.take(), Some(Task::UpdateDesktop));
    assert_eq!(app.desktop.status, Status::Applying);
    app.desktop.finish(Some("1.0.0".into()));
    assert_eq!(app.desktop.status, Status::Idle);
    app.reload(Ok(vec![]));
    app.desktop.previous = Some("0.9.0".into());
    app.desktop.status = Status::Failed;
    app.activate(Hit::RollbackDesktop);
    assert_eq!(app.confirm, Some(Task::RollbackDesktop));
    app.activate(Hit::Confirm);
    app.desktop.finish(Some("0.9.0".into()));
    assert_eq!(app.desktop.status, Status::SignOut);
}

#[test]
fn desktop_card_is_available_without_apt_results() {
    let mut app = example();
    app.activate(Hit::Page(2));
    app.packages.clear();
    app.desktop.version = Some("1.0.0".into());
    app.desktop.previous = Some("0.9.0".into());
    app.desktop.status = Status::Available("1.1.0".into());
    let fonts = Fonts::load().unwrap();
    for width in [376, 746] {
        let cfg = Configure {
            serial: 1,
            width,
            height: 440,
        };
        view::draw(&mut app, cfg, &fonts).unwrap();
        for hit in [Hit::UpdateDesktop, Hit::RollbackDesktop] {
            let (area, _) = app.hits.iter().find(|(_, h)| *h == hit).unwrap();
            assert!(area.x >= 0. && area.x + area.w <= width as f32);
        }
    }
    app.activate(Hit::CheckDesktop);
    assert_eq!(app.desktop.status, Status::Idle);
    app.desktop.status = Status::Checking;
    app.activate(Hit::CheckDesktop);
    assert_eq!(app.desktop.status, Status::Checking);
}

#[test]
fn drivers_rescan_and_confirm_only_available_actions() {
    let mut app = example();
    let fonts = Fonts::load().unwrap();
    app.packages.clear();
    app.activate(Hit::Page(DRIVERS));
    let driver = drivers::Driver::Nvidia;
    app.drivers = Some(Ok(vec![
        drivers::Card {
            name: "NVIDIA GeForce GTX 1050 Ti".into(),
            detail: "10de:1c82  ·  Kernel driver  nouveau".into(),
            status: "NVIDIA proprietary driver with Vulkan recommended. Software will install headers first and verify the modules.".into(),
            install: Some(driver),
        },
        drivers::Card {
            name: "Intel".into(),
            detail: "8086:1234  ·  Kernel driver  i915".into(),
            status: "Intel firmware and Mesa installed.".into(),
            install: None,
        },
    ]));
    for width in [376, 746] {
        let cfg = Configure {
            serial: 1,
            width,
            height: 440,
        };
        view::draw(&mut app, cfg, &fonts).unwrap();
        for hit in [Hit::ScanDrivers, Hit::InstallDriver(0)] {
            let (area, _) = app.hits.iter().find(|(_, h)| *h == hit).unwrap();
            assert!(area.x >= 0. && area.x + area.w <= width as f32);
        }
        assert!(!app.hits.iter().any(|(_, h)| *h == Hit::InstallDriver(1)));
    }
    app.activate(Hit::InstallDriver(1));
    assert!(app.confirm.is_none());
    app.activate(Hit::InstallDriver(0));
    assert_eq!(app.confirm, Some(Task::Driver(driver)));
    assert!(app.request.is_none());
    app.activate(Hit::Cancel);
    assert!(app.request.is_none());
    app.activate(Hit::InstallDriver(0));
    app.activate(Hit::Confirm);
    assert_eq!(app.request.take(), Some(Task::Driver(driver)));
    app.activate(Hit::InstallDriver(0));
    assert!(app.confirm.is_none());
    app.reload(Ok(Vec::new()));
    assert!(app.drivers.is_none());
    app.drivers = Some(Ok(Vec::new()));
    app.activate(Hit::ScanDrivers);
    assert!(app.drivers.is_none());
    app.key(Key::Text('f'), true);
    assert!(app.search && app.page == 0);
}
