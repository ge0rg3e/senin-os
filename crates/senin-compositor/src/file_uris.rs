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

#[cfg(feature = "wayland-backend")]
pub(crate) fn decode(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    // Reject the whole selection if any entry isn't a local, absolute file URI.
    // Percent decoding must preserve Unix filenames that aren't valid UTF-8.
    let mut budget = senin_display::MAX_DROP_BYTES - 8;
    let mut paths = Vec::new();
    for line in bytes.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        let raw = line
            .strip_prefix(b"file://localhost")
            .or_else(|| line.strip_prefix(b"file://"))?;
        if !raw.starts_with(b"/") || raw.starts_with(b"//") {
            return None;
        }
        let mut path = Vec::new();
        let mut iter = raw.iter().copied();
        while let Some(b) = iter.next() {
            let b = match b {
                b'%' => {
                    let hi = char::from(iter.next()?).to_digit(16)?;
                    let lo = char::from(iter.next()?).to_digit(16)?;
                    (hi * 16 + lo) as u8
                }
                b'?' | b'#' | b'\r' => return None,
                b => b,
            };
            if b == 0 {
                return None;
            }
            path.push(b);
        }
        if path.split(|&b| b == b'/').any(|p| p == b".." || p == b".") || path == b"/" {
            return None;
        }
        budget = budget.checked_sub(path.len() + usize::from(!paths.is_empty()))?;
        paths.push(path);
    }
    (!paths.is_empty()).then_some(paths)
}

#[cfg(feature = "wayland-backend")]
#[test]
fn decode_local_files_only() {
    let paths = vec![b"/tmp/a b#%".to_vec(), b"/tmp/\xff".to_vec()];
    assert_eq!(decode(encode(&paths).unwrap().as_bytes()), Some(paths));
    assert_eq!(
        decode(b"# comment\r\nfile://localhost/a\n"),
        Some(vec![b"/a".to_vec()])
    );
    for bad in [
        "",
        "file://host/a",
        "file:///a%00b",
        "file:///a%2",
        "file:///a?b",
        "file:///a\nhttps://host/file",
        "file:///a/%2e%2e/b",
        "file:///",
    ] {
        assert_eq!(decode(bad.as_bytes()), None, "{bad}");
    }
    assert!(
        decode(format!("file:///{}", "a".repeat(senin_display::MAX_DROP_BYTES)).as_bytes())
            .is_none()
    );
}
