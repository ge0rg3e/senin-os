//! File drops preserve Unix path bytes, including names that aren't UTF-8.
pub(crate) const URI_LIST: &str = "text/uri-list";

pub(crate) fn encode(paths: &[Vec<u8>]) -> Option<String> {
    let mut budget = senin_display::MAX_DROP_BYTES;
    let mut list = String::new();
    for path in paths {
        budget = budget.checked_sub(path.len() + 1)?;
        if !path.starts_with(b"/") || path.contains(&0) {
            return None;
        }
        list.push_str("file://");
        for &byte in path {
            if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
                list.push(byte as char);
            } else {
                const HEX: &[u8] = b"0123456789ABCDEF";
                list.push('%');
                list.push(HEX[(byte >> 4) as usize] as char);
                list.push(HEX[(byte & 15) as usize] as char);
            }
        }
        list.push_str("\r\n");
    }
    (!list.is_empty()).then_some(list)
}

#[test]
fn encode_file_selection() {
    assert_eq!(
        encode(&[b"/tmp/a b#%".to_vec(), b"/tmp/\xff\n".to_vec()]).unwrap(),
        "file:///tmp/a%20b%23%25\r\nfile:///tmp/%FF%0A\r\n"
    );
    for paths in [
        vec![],
        vec![b"relative".to_vec()],
        vec![b"/a\0b".to_vec()],
        vec![vec![b'/'; senin_display::MAX_DROP_BYTES]],
    ] {
        assert!(encode(&paths).is_none());
    }
}
