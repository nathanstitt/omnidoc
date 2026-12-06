use crate::{malformed, StageError};

/// ASCIIHexDecode: hex digits, whitespace ignored, `>` ends the data. An odd
/// last digit is read as if a `0` follows it.
pub(crate) fn ascii_hex_decode(data: &[u8]) -> Result<Vec<u8>, StageError> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut hi: Option<u8> = None;
    for &c in data {
        if c == b'>' {
            break;
        }
        if is_ascii_space(c) {
            continue;
        }
        let Some(v) = hex_val(c) else {
            return malformed(format!("asciihex: bad digit {:?}", c as char));
        };
        match hi.take() {
            None => hi = Some(v),
            Some(h) => out.push(h << 4 | v),
        }
    }
    if let Some(h) = hi {
        out.push(h << 4);
    }
    Ok(out)
}

/// ASCII85Decode (Adobe variant). Whitespace is ignored, `z` is four zero
/// bytes, `~` ends the data. A group above `s8W-!` (2^32 - 1) is an error
/// (ISO 32000-1 7.4.3). The padded last group of valid data cannot overflow.
pub(crate) fn ascii85_decode(data: &[u8]) -> Result<Vec<u8>, StageError> {
    let value = |group: &[u8; 5]| -> Result<u32, StageError> {
        let v = group.iter().try_fold(0u32, |val, &g| {
            val.checked_mul(85)?.checked_add(u32::from(g))
        });
        v.map_or_else(|| malformed("ascii85: group value above 2^32 - 1"), Ok)
    };
    let mut out = Vec::with_capacity(data.len() * 4 / 5);
    let mut group = [0u8; 5];
    let mut n = 0;
    for &c in data {
        if c == b'~' {
            break;
        }
        if is_ascii_space(c) {
            continue;
        }
        if c == b'z' && n == 0 {
            out.extend_from_slice(&[0; 4]);
            continue;
        }
        if !(b'!'..=b'u').contains(&c) {
            return malformed(format!("ascii85: byte out of range {:?}", c as char));
        }
        group[n] = c - b'!';
        n += 1;
        if n == 5 {
            out.extend_from_slice(&value(&group)?.to_be_bytes());
            n = 0;
        }
    }
    if n == 1 {
        return malformed("ascii85: invalid final group of length 1");
    }
    if n > 0 {
        // Pad the last group with the maximum digit and emit n-1 bytes.
        group[n..].fill(84);
        out.extend_from_slice(&value(&group)?.to_be_bytes()[..n - 1]);
    }
    Ok(out)
}

/// RunLengthDecode. A length byte L: 0..=127 copies L+1 literal bytes;
/// 129..=255 repeats the next byte 257-L times; 128 is end of data. A run
/// that the data cuts short gives the bytes that are there.
pub(crate) fn run_length_decode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let l = data[i];
        i += 1;
        match l {
            128 => break,
            0..=127 => {
                let n = (usize::from(l) + 1).min(data.len() - i);
                out.extend_from_slice(&data[i..i + n]);
                i += n;
            }
            _ => {
                let Some(&b) = data.get(i) else { break };
                i += 1;
                out.resize(out.len() + 257 - usize::from(l), b);
            }
        }
    }
    out
}

fn is_ascii_space(c: u8) -> bool {
    matches!(c, 0x00 | 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}
