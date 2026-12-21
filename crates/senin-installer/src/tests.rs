use super::*;
use std::io::{BufRead, BufReader, Write};

#[test]
fn details_preserve_choice_and_reset_between_questions() {
    let q = Question {
        tag: "localechooser/shortlist".into(),
        label: "Country, territory or area:".into(),
        detail: "Choose other for more countries.".into(),
        kind: "select".into(),
        value: "RO".into(),
        ..Default::default()
    };
    assert!(optional_help(&q));
    let mut w = Wizard {
        questions: vec![q],
        ..Default::default()
    };
    w.act(Button::Details, &mpsc::channel().0);
    assert!(w.details);
    assert_eq!(w.question().unwrap().value, "RO");
    w.reset();
    assert!(!w.details);
    let q = &mut w.questions[0];
    q.kind = "error".into();
    assert!(!optional_help(&q));
    q.kind = "select".into();
    q.tag = "partman-auto/select_disk".into();
    assert!(!optional_help(&q));
}

#[test]
fn confirmation_needs_deliberate_choice() {
    let q = Question {
        tag: "partman/confirm".into(),
        kind: "boolean".into(),
        value: "true".into(),
        ..Default::default()
    };
    let mut wizard = Wizard {
        running: true,
        questions: vec![q],
        ..Default::default()
    };
    wizard.reset();
    assert_eq!(wizard.step, 9);
    assert!(wizard
        .key(
            Key::Named(NamedKey::Enter),
            Default::default(),
            &mut Vec::new()
        )
        .is_none());
    assert!(!wizard.act(Button::Close, &mpsc::channel().0));
}

#[test]
fn network_failure_is_detected_for_offline_fallback() {
    let q = Question {
        tag: "netcfg/dhcp_failed".into(),
        label: "Network autoconfiguration failed".into(),
        detail: "No DHCP server responded".into(),
        kind: "error".into(),
        ..Default::default()
    };
    assert!(q.network_failure());
}

#[test]
fn backend_roundtrip() {
    let (a, b) = UnixStream::pair().unwrap();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || debconf::converse(a, tx));
    b.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut io = BufReader::new(b);
    let mut request = |command: &str| {
        writeln!(io.get_mut(), "{command}").unwrap();
        let mut line = String::new();
        io.read_line(&mut line).unwrap();
        line
    };
    for cmd in [
        "CAPB backup",
        "DATA language type select",
        "DATA language choices-c en, ro",
        "DATA language choices English, Română",
        "SET language en",
        "INPUT high language",
        "DATA partman/confirm type boolean",
        "SET partman/confirm true",
        "DATA partman/confirm extended_description First line\nSecond line",
        "INPUT critical partman/confirm",
    ] {
        assert!(request(cmd).starts_with('0'));
    }
    let actor = thread::spawn(move || {
        let Message::Ask(mut q, true, answer) = rx.recv_timeout(Duration::from_secs(3)).unwrap()
        else {
            panic!()
        };
        assert_eq!(q[1].detail, "First line\nSecond line");
        assert_eq!(q[1].value, "false");
        q[0].choose(1);
        assert!(answer.send(Some(q)).is_ok());
        let Message::Ask(_, true, answer) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!()
        };
        assert!(answer.send(None).is_ok());
        let Message::Progress(_) = rx.recv().unwrap() else {
            panic!()
        };
        let Message::Progress(p) = rx.recv().unwrap() else {
            panic!()
        };
        assert_eq!(p.fraction(), Some(0.5));
    });
    assert_eq!(request("GO"), "0\n");
    assert_eq!(request("GET language"), "0 ro\n");
    assert_eq!(request("GET partman/confirm"), "0 false\n");
    for cmd in ["DATA retry type string", "INPUT high retry"] {
        assert_eq!(request(cmd), "0\n");
    }
    assert_eq!(request("GO"), "30 backup\n");
    assert_eq!(request("PROGRESS START 10 30 copy"), "0\n");
    assert_eq!(request("PROGRESS STEP 10"), "0\n");
    actor.join().unwrap();
    drop(io);
    handle.join().unwrap().unwrap();
}

#[test]
fn multi_select_roundtrip() {
    let mut q = Question {
        kind: "multiselect".into(),
        keys: vec!["a,b".into(), "c".into()],
        ..Default::default()
    };
    q.choose(0);
    q.choose(1);
    assert_eq!(q.value, "a\\,b, c");
    q.choose(1);
    assert!(q.selected(0));
    assert!(!q.selected(1));
}
