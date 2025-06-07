//! Solana's "compact-u16" length prefix (a.k.a. shortvec).
//!
//! 7 bits per byte, low bits first, high bit set when another byte follows.
//! Values go up to u16::MAX, so at most 3 bytes.

pub fn encode_len(len: u16, out: &mut Vec<u8>) {
    let mut rem = len;
    loop {
        let mut byte = (rem & 0x7f) as u8;
        rem >>= 7;
        if rem == 0 {
            out.push(byte);
            return;
        }
        byte |= 0x80;
        out.push(byte);
    }
}

/// Decodes a length and returns it with the number of bytes read.
pub fn decode_len(bytes: &[u8]) -> Option<(u16, usize)> {
    let mut value: u32 = 0;
    for (i, b) in bytes.iter().take(3).enumerate() {
        let part = u32::from(b & 0x7f);
        // the third byte can only carry the 2 top bits
        if i == 2 && *b > 0x03 {
            return None;
        }
        value |= part << (7 * i);
        if b & 0x80 == 0 {
            // reject non-canonical encodings like [0x80, 0x00]
            if i > 0 && *b == 0 {
                return None;
            }
            return Some((value as u16, i + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(v: u16) -> Vec<u8> {
        let mut out = Vec::new();
        encode_len(v, &mut out);
        out
    }

    #[test]
    fn known_values() {
        assert_eq!(enc(0), vec![0x00]);
        assert_eq!(enc(0x7f), vec![0x7f]);
        assert_eq!(enc(0x80), vec![0x80, 0x01]);
        assert_eq!(enc(0x3fff), vec![0xff, 0x7f]);
        assert_eq!(enc(0x4000), vec![0x80, 0x80, 0x01]);
        assert_eq!(enc(u16::MAX), vec![0xff, 0xff, 0x03]);
    }

    #[test]
    fn roundtrip_all() {
        for v in 0..=u16::MAX {
            let bytes = enc(v);
            assert_eq!(decode_len(&bytes), Some((v, bytes.len())));
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(decode_len(&[]), None);
        assert_eq!(decode_len(&[0x80]), None);
        assert_eq!(decode_len(&[0x80, 0x00]), None);
        assert_eq!(decode_len(&[0xff, 0xff, 0x04]), None);
    }
}
