use senin_sdk::tray::{Popover, Tray};
fn status(count: u32) -> Popover {
    Popover::new(count.to_string())
        .detail(format!("Breaks today · {count}"))
        .button("quit", "Quit")
        .button("add", "Add break")
}
fn main() -> senin_sdk::Result {
    let mut count = 0;
    let tray = Tray::with_panel(
        "org.example.Breaks",
        "Breaks",
        include_bytes!("../../../icons/document.png"),
        status(count),
    )?;
    while let Ok(command) = tray.events().recv() {
        match command.as_str() {
            senin_sdk::tray::SHOW_PANEL => {
                tray.show_panel((340, 230), &mut count, |value, ui| {
                    ui.heading("Breaks");
                    ui.label(format!("Breaks today · {value}"));
                    ui.button("Add break", |v| *v += 1);
                    ui.label("Escape closes this panel");
                })?;
                tray.update(status(count))?;
            }
            "quit" => break,
            "add" => {
                count += 1;
                tray.update(status(count))?;
            }
            _ => {}
        }
    }
    Ok(())
}
