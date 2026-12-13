//! Fetch a single DBusMenu level at a time, including lazy submenus.
use super::{null, CStr, CString, Entry, Value, Watcher, MENU};
use crate::shell::tray::Row;

const MAX_ROWS: usize = 256;

// A single underscore introduces a mnemonic. Two encode a literal underscore.
fn label(text: &str) -> String {
    let mut chars = text.chars().peekable();
    let mut output = String::new();
    while let Some(ch) = chars.next() {
        if ch != '_' || chars.next_if_eq(&'_').is_some() {
            output.push(ch);
        }
    }
    output
}

impl Value<'_> {
    pub(super) unsafe fn flag(&self, key: &CStr, default: bool) -> bool {
        self.lookup(key, c"b")
            .map_or(default, |v| (self.0.g_variant_get_boolean)(v.1) != 0)
    }

    pub(super) unsafe fn menu_path(&self) -> Option<CString> {
        let path = self.lookup(c"Menu", c"o")?;
        let mut ptr = null::<std::ffi::c_char>();
        (self.0.g_variant_get)(path.1, c"&o".as_ptr(), &mut ptr);
        let path = CStr::from_ptr(ptr);
        (path != c"/NO_DBUSMENU").then(|| path.to_owned())
    }

    unsafe fn rows(&self, parent: i32) -> Option<Vec<Row>> {
        let api = self.0;
        if (api.g_variant_get_int32)(self.child(0).1) != parent {
            return None;
        }
        let children = self.child(2);
        let mut rows = Vec::new();
        let mut separator = false;
        for i in 0..(api.g_variant_n_children)(children.1).min(MAX_ROWS) {
            let variant = children.child(i);
            let child = variant.child(0);
            // The outer reply type checks the root, but each child is a variant.
            if (api.g_variant_is_of_type)(child.1, c"(ia{sv}av)".as_ptr()) == 0 {
                continue;
            }
            let props = child.child(1);
            if !props.flag(c"visible", true) {
                continue;
            }
            if props.text(c"type") == "separator" {
                separator = !rows.is_empty();
                continue;
            }
            let id = (api.g_variant_get_int32)(child.child(0).1);
            let mut title = label(&props.text(c"label"));
            if id == 0 || id == parent || title.trim().is_empty() {
                continue;
            }
            if let Some(state) = props.lookup(c"toggle-state", c"i") {
                let mark = match (api.g_variant_get_int32)(state.1) {
                    1 if props.text(c"toggle-type") == "radio" => "●  ",
                    1 => "✓  ",
                    -1 => "−  ",
                    _ => "",
                };
                title.insert_str(0, mark);
            }
            rows.push(Row {
                id,
                label: title,
                enabled: props.flag(c"enabled", true),
                submenu: props.text(c"children-display") == "submenu"
                    || (api.g_variant_n_children)(child.child(2).1) != 0,
                starts_group: std::mem::take(&mut separator),
            });
        }
        Some(rows)
    }
}

impl Watcher {
    pub(super) unsafe fn layout(
        &self,
        entry: &Entry,
        parent: i32,
        opening: bool,
    ) -> Option<Vec<Row>> {
        let api = &self.api;
        let target = (entry.owner.as_c_str(), entry.menu.as_deref()?);
        if opening {
            let _ = api.request(
                self.conn,
                target,
                MENU,
                c"AboutToShow",
                (api.g_variant_new)(c"(i)".as_ptr(), parent),
                c"(b)",
            );
        }
        let keys = [
            c"label",
            c"type",
            c"enabled",
            c"visible",
            c"children-display",
            c"toggle-type",
            c"toggle-state",
        ]
        .map(CStr::as_ptr);
        let names = (api.g_variant_new_strv)(keys.as_ptr(), keys.len() as isize);
        let result = api.request(
            self.conn,
            target,
            MENU,
            c"GetLayout",
            (api.g_variant_new)(c"(ii@as)".as_ptr(), parent, 1i32, names),
            c"(u(ia{sv}av))",
        )?;
        let root = result.child(1);
        root.rows(parent)
    }

    pub(super) unsafe fn invoke(&self, entry: &Entry, action: i32) {
        let Some(path) = entry.menu.as_deref() else {
            return;
        };
        let api = &self.api;
        let data = (api.g_variant_new)(c"i".as_ptr(), 0i32);
        let _ = api.request(
            self.conn,
            (&entry.owner, path),
            MENU,
            c"Event",
            (api.g_variant_new)(c"(isvu)".as_ptr(), action, c"clicked".as_ptr(), data, 0u32),
            c"()",
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn removes_mnemonics_and_preserves_escaped_underscores() {
        assert_eq!(super::label("_Open file__1"), "Open file_1");
        assert_eq!(super::label("_Închide"), "Închide");
    }
}
