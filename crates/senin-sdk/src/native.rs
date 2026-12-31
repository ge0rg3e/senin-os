use super::{Event as Action, Input, Kind, Result, Ui};
use senin_display::{Configure, Event, FocusLabel, Key, NamedKey, Setting, Settings, DISPLAY_ENV};
use senin_ui::{
    Area, Canvas, Fonts, Pixmap, WindowControls, BG, HEADER_HEIGHT, LINE, TEXT, WINDOW_GUTTER,
};
use std::{env, os::unix::net::UnixStream};

pub(super) fn run<S>(title: &str, state: S, view: impl Fn(&S, &mut Ui<S>)) -> Result {
    let path = env::var_os(DISPLAY_ENV)
        .filter(|s| !s.is_empty())
        .ok_or("SENIN_DISPLAY is missing. Launch from Senin Terminal or the SeninOS app menu.")?;
    session(UnixStream::connect(path)?, title, state, view)
}

fn session<S>(
    mut stream: UnixStream,
    title: &str,
    mut state: S,
    view: impl Fn(&S, &mut Ui<S>),
) -> Result {
    senin_display::hello_appearance(&mut stream)?;
    senin_display::title(&mut stream, title)?;
    let fonts = Fonts::load()?;
    let mut config: Option<Configure> = None;
    let mut settings = Settings::default();
    let mut chrome = WindowControls::default();
    let mut focus = FocusLabel::default();
    let mut input = Input::default();
    let mut ui = Ui::new(0);
    loop {
        let event = Event::read_from(&mut stream)?;
        focus.event(&event);
        if matches!(event, Event::Close) {
            return Ok(());
        }
        if let Event::Settings(value) = event {
            settings = value;
        }
        if let Event::Configure(size) = event {
            config = Some(size);
            input = Input::default();
            ui = Ui::new(size.width);
            view(&state, &mut ui);
        }
        let Some(size) = config else { continue };
        let (w, h) = (size.width, size.height);
        let header = Area::new(0., 0., w as f32, HEADER_HEIGHT);
        let before = input;
        let repaint = chrome.input(&mut stream, &event, header, w as f32)?;
        let mut activated = None;
        match event {
            Event::Motion { x, y } => {
                let action = if x < 0 || y < 0 {
                    Action::Leave
                } else {
                    Action::Motion(x as f32, y as f32)
                };
                input.handle(action, &ui);
            }
            Event::Button { x, y, pressed, .. } => {
                input.handle(Action::Motion(x as f32, y as f32), &ui);
                if repaint.is_some() {
                    input.pressed = None;
                } else {
                    activated = input.handle(if pressed { Action::Down } else { Action::Up }, &ui);
                }
            }
            Event::Key { key, modifiers }
                if !modifiers.ctrl && !modifiers.alt && !modifiers.logo =>
            {
                let action = match key {
                    Key::Named(NamedKey::Tab) => Action::Next(modifiers.shift),
                    Key::Named(NamedKey::Enter) | Key::Text(' ') => Action::Activate,
                    _ => continue,
                };
                activated = input.handle(action, &ui);
            }
            Event::Focus(false) => {
                input.handle(Action::Blur, &ui);
            }
            _ => {}
        }
        if let Some(i) = activated {
            (ui.actions[i])(&mut state);
            ui = Ui::new(w);
            view(&state, &mut ui);
            input.focus = input.focus.filter(|&i| i < ui.actions.len());
            input.hover = None;
            input.pressed = None;
        } else if before == input
            && !repaint.unwrap_or(false)
            && !matches!(
                event,
                Event::Configure(_) | Event::Settings(_) | Event::Focus(_)
            )
        {
            continue;
        }
        focus.update(&mut stream, || {
            ui.items
                .iter()
                .find(|item| matches!(item.kind,Kind::Button(i) if Some(i)==input.focus))
                .map_or_else(|| title.to_owned(), |item| format!("{} button", item.text))
        })?;
        let pixels = Pixmap::new(w, h).ok_or("invalid native window dimensions")?;
        let mut canvas = Canvas::new(pixels, 1., &fonts);
        canvas.appearance(settings);
        canvas.fill(Area::new(0., 0., w as f32, h as f32), 0., BG);
        canvas.text(
            Area::new(16., 0., w as f32 - WINDOW_GUTTER - 24., HEADER_HEIGHT),
            title,
            14.,
            TEXT,
            true,
            false,
        );
        canvas.fill(Area::new(0., HEADER_HEIGHT - 1., w as f32, 1.), 0., LINE);
        ui.draw(&mut canvas, &input);
        chrome.paint_controls(&mut canvas.pixels, settings.get(Setting::LightTheme) != 0);
        senin_display::present(&mut stream, size, canvas.pixels.data())?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use senin_display::{Request, RequestReader, WindowAction, APPEARANCE_VERSION};
    use std::{io::Write, thread, time::Duration};

    #[test]
    fn native_session_handles_resize_theme_input_and_close() {
        let (mut server, client) = UnixStream::pair().unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let app = thread::spawn(move || {
            session(client, "Test", 0, |count, ui| {
                ui.button(format!("Count {count}"), |n| *n += 1);
            })
            .unwrap()
        });
        let mut reader = RequestReader::default();
        macro_rules! read {
            () => {{
                reader.reset();
                let mut budget = usize::MAX;
                assert!(reader.receive(&mut server, &mut budget).unwrap());
                reader.request().unwrap()
            }};
        }
        macro_rules! frame {
            ($event:expr, $serial:literal) => {{
                server.write_all(&$event.encode()).unwrap();
                let Request::Present {
                    serial: $serial,
                    pixels,
                } = read!()
                else {
                    panic!("missing frame")
                };
                pixels.to_vec()
            }};
        }
        assert!(matches!(read!(), Request::Hello(APPEARANCE_VERSION)));
        assert!(matches!(read!(), Request::Title("Test")));
        let config = Configure {
            serial: 1,
            width: 320,
            height: 180,
        };
        let dark = frame!(Event::Configure(config), 1);
        let mut settings = Settings::default();
        settings.set(Setting::LightTheme, 1);
        let light = frame!(Event::Settings(settings), 1);
        assert_ne!(&dark[..4], &light[..4]);
        let resized = frame!(
            Event::Configure(Configure {
                serial: 2,
                width: 360,
                ..config
            }),
            2
        );
        assert_eq!(resized.len(), 360 * 180 * 4);
        let button = |x, y, pressed| Event::Button {
            x,
            y,
            pressed,
            modifiers: Default::default(),
        };
        frame!(button(40, 80, true), 2);
        let clicked = frame!(button(40, 80, false), 2);
        let keyboard = frame!(
            Event::Key {
                key: Key::Named(NamedKey::Enter),
                modifiers: Default::default()
            },
            2
        );
        assert!(clicked != keyboard);
        frame!(button(332, 22, true), 2);
        server.write_all(&button(332, 22, false).encode()).unwrap();
        assert!(matches!(read!(), Request::Window(WindowAction::Close)));
        assert!(matches!(read!(), Request::Present { serial: 2, .. }));
        server.write_all(&Event::Close.encode()).unwrap();
        app.join().unwrap();
    }
}
