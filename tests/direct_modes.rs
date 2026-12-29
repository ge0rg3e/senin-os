//! Run only inside a disposable VM with a focused native Settings connection.
//! Exercise the real protocol, including timeout while the client is idle.
use senin_display::{DisplayAction as Action, Event};
use std::{os::unix::net::UnixStream, time::Duration};

fn main() -> std::io::Result<()> {
    let mut stream = UnixStream::connect(std::env::var_os("SENIN_DISPLAY").unwrap())?;
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    senin_display::hello_desktop(&mut stream)?;
    let mut focused = false;
    let mut initial = None;
    let mut phase = 0;
    loop {
        match Event::read_from(&mut stream)? {
            Event::Configure(config) => {
                senin_display::present(
                    &mut stream,
                    config,
                    &vec![0x92; config.byte_len().unwrap()],
                )?;
            }
            Event::Focus(active) => focused = active,
            Event::Settings(s) => {
                if initial.is_none() {
                    assert!(s.display.resolution);
                    initial = Some((s.width, s.height));
                }
                let original = initial.unwrap() == (s.width, s.height);
                assert!(!s.display.failed);
                println!(
                    "{phase} {}x{} @ {} Hz, {}s",
                    s.width, s.height, s.refresh_hz, s.display.seconds
                );
                match (phase, original, s.display.seconds) {
                    (1, false, 1..) => {
                        Action::Revert.send(&mut stream)?;
                        phase = 2;
                    }
                    (2, true, 0) => {
                        Action::Smaller.send(&mut stream)?;
                        phase = 3;
                    }
                    (3, false, 1..) => phase = 4,
                    (4, true, 0) => {
                        Action::Smaller.send(&mut stream)?;
                        phase = 5;
                    }
                    (5, false, 1..) => {
                        Action::Keep.send(&mut stream)?;
                        phase = 6;
                    }
                    (6, false, 0) => {
                        println!("PASS revert, timeout and keep");
                        return Ok(());
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if focused && initial.is_some() && phase == 0 {
            Action::Smaller.send(&mut stream)?;
            phase = 1;
        }
    }
}
