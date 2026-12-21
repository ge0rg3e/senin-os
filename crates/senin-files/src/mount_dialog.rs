use super::{
    volumes::{Password, Prompt},
    Action, View,
};
use senin_display::{Key, Modifiers, NamedKey};
use senin_ui::{Area, BG, HOVER, LINE, MUTED, SELECT, TEAL, TEXT, WELL};
use std::sync::mpsc::Sender;

pub(super) struct MountDialog {
    prompt: Prompt,
    value: Password,
    reply: Option<Sender<Password>>,
}

impl MountDialog {
    pub fn new(prompt: Prompt, reply: Sender<Password>) -> Self {
        Self {
            prompt,
            value: Password::new(String::with_capacity(512)),
            reply: Some(reply),
        }
    }

    pub fn key(&mut self, key: Key, mods: Modifiers) -> Option<Action> {
        self.reply.as_ref()?;
        match key {
            Key::Named(NamedKey::Escape) => return Some(Action::CancelMount),
            Key::Named(NamedKey::Enter) => return Some(Action::ConfirmMount),
            Key::Named(NamedKey::Backspace) => {
                self.value.pop();
            }
            Key::Text(ch)
                if !mods.ctrl
                    && !mods.alt
                    && !mods.logo
                    && !ch.is_control()
                    && self.value.len() + ch.len_utf8() <= self.value.capacity() =>
            {
                self.value.push(ch)
            }
            _ => {}
        }
        None
    }

    pub fn submit(&mut self) {
        if !self.value.is_empty() {
            if let Some(reply) = self.reply.take() {
                let _ = reply.send(std::mem::take(&mut self.value));
            }
        }
    }

    pub fn paint(&self, view: &mut View<'_, '_>, width: f32, height: f32, title: &str) {
        view.targets.clear();
        let c = &mut view.canvas;
        c.dim(110);
        let w = 366_f32.min(width - 24.);
        let h = 188.;
        let x = ((width - w) / 2.).round();
        let y = ((height - h) / 2.).round();
        let bounds = Area::new(x, y, w, h);
        c.fill_alpha(Area::new(x - 3., y + 5., w + 6., h + 4.), 18., 0, 60);
        c.fill(bounds, 16., LINE);
        c.fill(bounds.inset(1.), 15., BG);
        c.fill(Area::new(x + 19., y + 18., 38., 38.), 12., SELECT);
        c.icon(x + 38., y + 37., 20., "lock", TEAL);
        c.text(
            Area::new(x + 69., y + 14., w - 86., 24.),
            &format!("Mount {title}"),
            16.,
            TEXT,
            true,
            false,
        );
        let waiting = self.reply.is_some();
        let hint = match self.prompt {
            _ if !waiting => "Checking password…",
            Prompt::Mount => "Enter your login password to continue.",
            Prompt::ReadOnly => "Enter your password for read-only access.",
            Prompt::Retry => "Incorrect password. Try again.",
        };
        c.text(
            Area::new(x + 69., y + 37., w - 83., 20.),
            hint,
            12.,
            if waiting && self.prompt == Prompt::Retry {
                TEAL
            } else {
                MUTED
            },
            false,
            false,
        );
        let field = Area::new(x + 20., y + 73., w - 40., 40.);
        c.fill(field, 9., if waiting { TEAL } else { HOVER });
        c.fill(field.inset(1.5), 8., WELL);
        let dots = "•".repeat(self.value.chars().count());
        if waiting {
            c.text(
                Area::new(field.x + 12., field.y, field.w - 24., field.h),
                if dots.is_empty() { "Password" } else { &dots },
                14.,
                if dots.is_empty() { MUTED } else { TEXT },
                false,
                false,
            );
        }
        view.button(
            Area::new(x + w - 215., y + 133., 91., 35.),
            "Cancel",
            Action::CancelMount,
            false,
            waiting,
        );
        view.button(
            Area::new(x + w - 115., y + 133., 95., 35.),
            "Mount",
            Action::ConfirmMount,
            !dots.is_empty(),
            !dots.is_empty(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn submit_once_and_ignore_shortcuts() {
        let (send, receive) = mpsc::channel();
        let mut dialog = MountDialog::new(Prompt::Mount, send);
        dialog.submit();
        assert!(receive.try_recv().is_err());
        let mods = Modifiers::default();
        dialog.key(Key::Text('c'), Modifiers { ctrl: true, ..mods });
        dialog.key(Key::Text('a'), mods);
        dialog.key(Key::Text('ß'), mods);
        dialog.key(Key::Named(NamedKey::Backspace), mods);
        dialog.key(Key::Text('π'), mods);
        dialog.submit();
        assert!(dialog.value.is_empty());
        assert_eq!(&**receive.recv().unwrap(), "aπ");
        dialog.key(Key::Text('x'), mods);
        assert!(dialog.value.is_empty());
    }

    #[test]
    fn escape_drops_the_pending_reply() {
        let (send, receive) = mpsc::channel();
        let mut dialog = MountDialog::new(Prompt::Retry, send);
        dialog.key(Key::Text('x'), Modifiers::default());
        assert!(matches!(
            dialog.key(Key::Named(NamedKey::Escape), Modifiers::default()),
            Some(Action::CancelMount)
        ));
        drop(dialog);
        assert!(receive.recv().is_err());
    }
}
