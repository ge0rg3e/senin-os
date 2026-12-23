// HID short items. Accumulate bits by report type and ID, even across collections.
#[derive(Clone, Copy, Default)]
struct Globals {
    size: u32,
    count: u32,
    id: u8,
}
pub fn bytes(mut data: &[u8], kind: u8, id: u8) -> Option<usize> {
    let mut g = Globals::default();
    let mut stack = vec![];
    let mut bits = 0usize;
    while let Some((&tag, rest)) = data.split_first() {
        if tag == 254 {
            data = rest.get(2 + *rest.first()? as usize..)?;
            continue;
        }
        let n = [0, 1, 2, 4][(tag & 3) as usize];
        let mut value = [0; 4];
        value[..n].copy_from_slice(rest.get(..n)?);
        data = &rest[n..];
        let value = u32::from_le_bytes(value);
        match tag & 0xfc {
            0x74 => g.size = value,
            0x84 => g.id = value.try_into().ok()?,
            0x94 => g.count = value,
            0xa4 => stack.push(g),
            0xb4 => g = stack.pop()?,
            t if t == kind && g.id == id => {
                bits = bits.checked_add(g.size.checked_mul(g.count)? as usize)?
            }
            _ => (),
        }
    }
    Some(bits.div_ceil(8))
}
#[test]
fn separates_ids_and_handles_truncation() {
    let d = [0x85, 8, 0x75, 8, 0x95, 16, 0x91, 2, 0x85, 9, 0x91, 2];
    assert_eq!(bytes(&d, 0x90, 8), Some(16));
    assert_eq!(bytes(&d, 0x80, 8), Some(0));
    assert_eq!(bytes(&d[..11], 0x90, 8), None);
}
