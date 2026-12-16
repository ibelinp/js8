//! Data frames (spec §4.9): free text, Huffman-coded or compressed with the
//! JSC dictionary.
//!
//! JS8 text is Latin-1. Internally text is handled as Latin-1 bytes, which
//! is also how the reference counts characters; characters outside Latin-1
//! cannot be sent.

use std::collections::HashMap;
use std::sync::OnceLock;

/// §4.9.3  Huffman codes for Normal-mode data frames.
const HUFF: [(u8, &str); 44] = [
    (b' ', "01"),
    (b'E', "100"),
    (b'T', "1101"),
    (b'A', "0011"),
    (b'O', "11111"),
    (b'I', "11100"),
    (b'N', "10111"),
    (b'S', "10100"),
    (b'H', "00011"),
    (b'R', "00000"),
    (b'D', "111011"),
    (b'L', "110011"),
    (b'C', "110001"),
    (b'U', "101101"),
    (b'M', "101011"),
    (b'W', "001011"),
    (b'F', "001001"),
    (b'G', "000101"),
    (b'Y', "000011"),
    (b'P', "1111011"),
    (b'B', "1111001"),
    (b'.', "1110100"),
    (b'V', "1100101"),
    (b'K', "1100100"),
    (b'-', "1100001"),
    (b'+', "1100000"),
    (b'?', "1011001"),
    (b'!', "1011000"),
    (b'"', "1010101"),
    (b'X', "1010100"),
    (b'0', "0010101"),
    (b'J', "0010100"),
    (b'1', "0010001"),
    (b'Q', "0010000"),
    (b'2', "0001001"),
    (b'Z', "0001000"),
    (b'3', "0000101"),
    (b'5', "0000100"),
    (b'4', "11110101"),
    (b'9', "11110100"),
    (b'8', "11110001"),
    (b'6', "11110000"),
    (b'7', "11101011"),
    (b'/', "11101010"),
];

fn huff_code(c: u8) -> Option<&'static str> {
    HUFF.iter().find(|(k, _)| *k == c).map(|&(_, v)| v)
}

/// Bits as a string of '0'/'1', like the reference; frames are only 72 bits,
/// so clarity wins over speed here.
type Bits = String;

/// §4.9.1  Pad to 72 bits: one 0, then 1s.
fn pad72(mut bits: Bits) -> Bits {
    let pad = 72 - bits.len();
    if pad > 0 {
        bits.push('0');
        bits.extend(std::iter::repeat_n('1', pad - 1));
    }
    bits
}

/// Python-style `s[a:b]` with a possibly negative `b`.
fn slice(s: &str, a: usize, b: isize) -> &str {
    let len = s.len() as isize;
    let b = if b < 0 { (len + b).max(0) } else { b.min(len) } as usize;
    if a >= b {
        ""
    } else {
        &s[a..b]
    }
}

/// Undo [`pad72`]: drop everything from the last 0.
fn strip_pad(bits: &str) -> &str {
    slice(bits, 0, bits.rfind('0').map_or(-1, |i| i as isize))
}

fn huff_pack(text: &[u8], prefix: &str) -> (Bits, usize) {
    if text
        .iter()
        .any(|c| huff_code(c.to_ascii_uppercase()).is_none())
    {
        return (Bits::new(), 0);
    }
    let (mut bits, mut n) = (Bits::from(prefix), 0);
    for &c in text {
        // Lower case passes the check above but has no code of its own: it
        // is counted as sent and skipped, exactly as JS8Call does.
        let Some(code) = huff_code(c) else {
            n += 1;
            continue;
        };
        if bits.len() + code.len() < 72 {
            bits += code;
            n += 1;
        } else {
            break;
        }
    }
    (pad72(bits), n)
}

fn huff_unpack(mut bits: &str) -> Vec<u8> {
    let mut out = Vec::new();
    'outer: while !bits.is_empty() {
        for (c, code) in HUFF {
            if let Some(rest) = bits.strip_prefix(code) {
                out.push(c);
                bits = rest;
                continue 'outer;
            }
        }
        break;
    }
    out
}

const JSC_S: u32 = 7;
const JSC_C: u32 = 9;
const JSC_WORDS: u32 = 262_144;

/// The JSC dictionary: 262,144 words, NUL-terminated, from
/// `tables/jsc_words.bin` (regenerate with `tools/gen_jsc_bin.py`).
struct Jsc {
    words: Vec<&'static [u8]>,
    by_key: HashMap<&'static [u8], u32>,
    maxlen: usize,
}

fn jsc() -> &'static Jsc {
    static JSC: OnceLock<Jsc> = OnceLock::new();
    JSC.get_or_init(|| {
        static RAW: &[u8] = include_bytes!("../tables/jsc_words.bin");
        let words: Vec<&[u8]> = RAW[..RAW.len() - 1].split(|&b| b == 0).collect();
        assert_eq!(words.len(), JSC_WORDS as usize);
        let mut by_key = HashMap::with_capacity(words.len());
        for (i, w) in words.iter().enumerate() {
            // A word starting with "@" is always sent as a bare "@" first,
            // so the longer "@..." entries are never looked up (spec §4.9.2).
            if w[0] == b'@' && w.len() > 1 {
                continue;
            }
            by_key.entry(*w).or_insert(i as u32);
        }
        let maxlen = words.iter().map(|w| w.len()).max().unwrap_or(0);
        Jsc {
            words,
            by_key,
            maxlen,
        }
    })
}

impl Jsc {
    /// Longest dictionary word that `w` starts with.
    fn lookup(&self, w: &[u8]) -> Option<u32> {
        (1..=w.len().min(self.maxlen))
            .rev()
            .find_map(|n| self.by_key.get(&w[..n]).copied())
    }

    /// The (7,9)-dense code for one word: 4-bit digits, the last followed by
    /// the separator bit.
    fn codeword(index: u32, separate: bool) -> Bits {
        let v = ((index % JSC_S) << 1) | separate as u32;
        let mut out = format!("{v:05b}");
        let mut x = index / JSC_S;
        while x > 0 {
            x -= 1;
            out = format!("{:04b}{out}", x % JSC_C + JSC_S);
            x /= JSC_C;
        }
        out
    }

    /// Codewords for `text`, each with the number of characters it covers.
    fn compress(&self, text: &[u8]) -> Vec<(Bits, usize)> {
        let mut out = Vec::new();
        let words: Vec<&[u8]> = text.split(|&c| c == b' ').collect();
        for (i, &word) in words.iter().enumerate() {
            let last_word = i == words.len() - 1;
            let (mut w, is_space) = if word.is_empty() && !last_word {
                (&b" "[..], true)
            } else {
                (word, false)
            };
            while !w.is_empty() {
                let Some(idx) = self.lookup(w) else { break };
                let size = self.words[idx as usize].len();
                w = &w[size..];
                let sep = w.is_empty() && !is_space && !last_word;
                out.push((Self::codeword(idx, sep), size + sep as usize));
            }
        }
        out
    }

    fn decompress(&self, bits: &str) -> Vec<u8> {
        let mut base = [0u32; 8];
        for k in 1..8 {
            base[k] = base[k - 1] + JSC_S * JSC_C.pow(k as u32 - 1);
        }
        let b = bits.as_bytes();
        let (mut digits, mut seps) = (Vec::new(), std::collections::VecDeque::new());
        let mut i = 0;
        while i + 4 <= b.len() {
            let d = u32::from_str_radix(&bits[i..i + 4], 2).unwrap();
            digits.push(d);
            i += 4;
            if d < JSC_S {
                if i < b.len() && b[i] == b'1' {
                    seps.push_back(digits.len() - 1);
                }
                i += 1;
            }
        }
        let mut out = Vec::new();
        let mut start = 0;
        while start < digits.len() {
            let (mut j, mut k) = (0u64, 0usize);
            while start + k < digits.len() && digits[start + k] >= JSC_S {
                j = j * JSC_C as u64 + (digits[start + k] - JSC_S) as u64;
                k += 1;
            }
            if j >= JSC_WORDS as u64 || start + k >= digits.len() {
                break;
            }
            let j = j * JSC_S as u64 + digits[start + k] as u64 + base[k.min(7)] as u64;
            if j >= JSC_WORDS as u64 {
                break;
            }
            out.extend_from_slice(self.words[j as usize]);
            if seps.front() == Some(&(start + k)) {
                out.push(b' ');
                seps.pop_front();
            }
            start += k + 1;
        }
        out
    }

    fn pack(&self, text: &[u8], prefix: &str) -> (Bits, usize) {
        let (mut bits, mut n) = (Bits::from(prefix), 0);
        for (cw, chars) in self.compress(text) {
            if bits.len() + cw.len() < 72 {
                bits += &cw;
                n += chars;
            } else {
                break;
            }
        }
        (pad72(bits), n)
    }
}

pub(crate) fn to_latin1(text: &str) -> Vec<u8> {
    // NUL is in no code table, so an unsendable character stops the encoder
    // at that point, as it would in JS8Call.
    text.chars()
        .map(|c| u8::try_from(c as u32).unwrap_or(0))
        .collect()
}

pub(crate) fn from_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn bits_to_u128(bits: &str) -> u128 {
    bits.bytes().fold(0, |v, b| (v << 1) | (b == b'1') as u128)
}

/// §4.9.3  As much of `text` as fits in one data frame. Returns the 72 frame
/// bits, the number of characters used, and whether it is a "fast data"
/// frame (i3 Data flag, used in every submode but Normal).
pub(crate) fn pack_data(text: &str, normal: bool) -> (u128, usize, bool) {
    let t = to_latin1(text);
    if !normal {
        let (bits, n) = jsc().pack(&t, "");
        return (bits_to_u128(&bits), n, true);
    }
    let (hb, hn) = huff_pack(&t, "10");
    let (cb, cn) = jsc().pack(&t, "11");
    let (bits, n) = if hn > cn { (hb, hn) } else { (cb, cn) };
    (bits_to_u128(&bits), n, false)
}

/// The text of a data frame; `None` if `bits` is not one.
pub(crate) fn unpack_data(bits72: u128, fast: bool) -> Option<String> {
    let bits = format!("{bits72:072b}");
    if fast {
        return Some(from_latin1(&jsc().decompress(strip_pad(&bits))));
    }
    if !bits.starts_with('1') {
        return None;
    }
    let body = &bits[1..];
    let compressed = body.starts_with('1');
    let payload = slice(body, 1, body.rfind('0').map_or(-1, |i| i as isize));
    Some(from_latin1(&if compressed {
        jsc().decompress(payload)
    } else {
        huff_unpack(payload)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsc_round_trips() {
        let j = jsc();
        for t in [
            "HELLO WORLD",
            "THE QUICK BROWN FOX",
            "TEST 123",
            "CQ CQ DE N0CALL",
        ] {
            let bits: String = j
                .compress(t.as_bytes())
                .into_iter()
                .map(|(cw, _)| cw)
                .collect();
            assert_eq!(from_latin1(&j.decompress(&bits)), t);
        }
    }

    #[test]
    fn data_frames_round_trip() {
        for t in ["HELLO WORLD", "TNX FER THE QSO 73", "RIG IC7300 ANT DIPOLE"] {
            for normal in [true, false] {
                let (bits, n, fast) = pack_data(t, normal);
                assert_eq!(fast, !normal);
                assert_eq!(unpack_data(bits, fast).unwrap(), t[..n]);
            }
        }
    }
}
