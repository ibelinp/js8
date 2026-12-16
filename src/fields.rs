//! The fields frames are built from (spec §4.3–4.6): callsigns, the 50-bit
//! alphanumeric, grids, numbers and command codes.

/// Characters of the callsign and alphanumeric fields, index = digit value.
pub(crate) const ALNUM: &[u8; 39] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ /@";

const NBASECALL: u32 = 37 * 36 * 10 * 27 * 27 * 27; // 262,177,560
pub(crate) const NBASEGRID: u32 = 180 * 180; // 32,400
pub(crate) const NUSERGRID: u32 = NBASEGRID + 10; // 32,410
pub(crate) const NMAXGRID: u32 = (1 << 15) - 1; // 32,767

/// Group "callsigns" that occupy fixed codes after the real callsigns (§4.3).
pub const GROUPS: [&str; 54] = [
    "<....>",
    "@ALLCALL",
    "@JS8NET",
    "@DX/NA",
    "@DX/SA",
    "@DX/EU",
    "@DX/AS",
    "@DX/AF",
    "@DX/OC",
    "@DX/AN",
    "@REGION/1",
    "@REGION/2",
    "@REGION/3",
    "@GROUP/0",
    "@GROUP/1",
    "@GROUP/2",
    "@GROUP/3",
    "@GROUP/4",
    "@GROUP/5",
    "@GROUP/6",
    "@GROUP/7",
    "@GROUP/8",
    "@GROUP/9",
    "@COMMAND",
    "@CONTROL",
    "@NET",
    "@NTS",
    "@RESERVE/0",
    "@RESERVE/1",
    "@RESERVE/2",
    "@RESERVE/3",
    "@RESERVE/4",
    "@APRSIS",
    "@RAGCHEW",
    "@JS8",
    "@EMCOMM",
    "@ARES",
    "@MARS",
    "@AMRRON",
    "@RACES",
    "@RAYNET",
    "@RADAR",
    "@SKYWARN",
    "@CQ",
    "@HB",
    "@QSO",
    "@QSOPARTY",
    "@CONTEST",
    "@FIELDDAY",
    "@SOTA",
    "@IOTA",
    "@POTA",
    "@QRP",
    "@QRO",
];

/// The CQ variants a heartbeat frame can carry, index = its 3-bit code (§4.7).
pub const CQS: [&str; 8] = [
    "CQ CQ CQ",
    "CQ DX",
    "CQ QRP",
    "CQ CONTEST",
    "CQ FIELD",
    "CQ FD",
    "CQ CQ",
    "CQ",
];

/// Directed command spellings and their 5-bit codes (§4.6). Several
/// spellings share a code.
const DIRECTED_CMDS: [(&str, u8); 35] = [
    (" SNR?", 0),
    ("?", 0),
    (" DIT DIT", 1),
    (" NACK", 2),
    (" HEARING?", 3),
    (" GRID?", 4),
    (">", 5),
    (" STATUS?", 6),
    (" STATUS", 7),
    (" HEARING", 8),
    (" MSG", 9),
    (" MSG TO:", 10),
    (" QUERY", 11),
    (" QUERY MSGS", 12),
    (" QUERY MSGS?", 12),
    (" QUERY CALL", 13),
    (" ACK", 14),
    (" GRID", 15),
    (" INFO?", 16),
    (" INFO", 17),
    (" FB", 18),
    (" HW CPY?", 19),
    (" SK", 20),
    (" RR", 21),
    (" QSL?", 22),
    (" QSL", 23),
    (" CMD", 24),
    (" SNR", 25),
    (" NO", 26),
    (" YES", 27),
    (" 73", 28),
    (" HEARTBEAT SNR", 29),
    (" AGN?", 30),
    ("  ", 31),
    (" ", 31),
];

/// The spelling shown for each code: of the spellings sharing a code, the one
/// that sorts first as a string, as JS8Call shows it.
pub const CMD_NAMES: [&str; 32] = [
    " SNR?",
    " DIT DIT",
    " NACK",
    " HEARING?",
    " GRID?",
    ">",
    " STATUS?",
    " STATUS",
    " HEARING",
    " MSG",
    " MSG TO:",
    " QUERY",
    " QUERY MSGS",
    " QUERY CALL",
    " ACK",
    " GRID",
    " INFO?",
    " INFO",
    " FB",
    " HW CPY?",
    " SK",
    " RR",
    " QSL?",
    " QSL",
    " CMD",
    " SNR",
    " NO",
    " YES",
    " 73",
    " HEARTBEAT SNR",
    " AGN?",
    " ",
];

/// Codes whose number is an SNR, shown as `+05` / `-12`.
pub(crate) const SNR_CMDS: [u8; 2] = [25, 29];

/// The table's own copy of a command spelling, if `cmd` is one.
pub(crate) fn command_spelling(cmd: &str) -> Option<&'static str> {
    DIRECTED_CMDS
        .iter()
        .find(|(s, _)| *s == cmd)
        .map(|&(s, _)| s)
}

/// The code for a command spelling, e.g. `" SNR"` or `"?"`.
pub fn command_code(cmd: &str) -> Option<u8> {
    DIRECTED_CMDS
        .iter()
        .find(|(s, _)| *s == cmd)
        .map(|&(_, c)| c)
}

fn alnum_index(c: u8) -> Option<u32> {
    ALNUM.iter().position(|&x| x == c).map(|i| i as u32)
}

/// §4.3  A standard callsign or group as 28 bits, plus its `/P` flag.
/// `None` if it does not fit; such callsigns go in compound frames.
pub fn pack_callsign28(call: &str) -> Option<(u32, bool)> {
    let call = call.trim().to_ascii_uppercase();
    if let Some(i) = GROUPS.iter().position(|g| *g == call) {
        return Some((NBASECALL + 1 + i as u32, false));
    }
    let (mut call, portable) = match call.strip_suffix("/P") {
        Some(c) => (c.to_string(), true),
        None => (call, false),
    };
    if let Some(rest) = call.strip_prefix("3DA0") {
        call = format!("3D0{rest}");
    }
    if call.len() > 2 && call.starts_with("3X") && call.as_bytes()[2].is_ascii_uppercase() {
        call = format!("Q{}", &call[2..]);
    }
    let n = call.len();
    if !(2..=6).contains(&n) {
        return None;
    }
    // Pad so the digit lands in position 2. JS8Call tries these forms in
    // order and keeps the last that matches.
    let mut forms = vec![call.clone()];
    match n {
        2 => forms.push(format!(" {call}   ")),
        3 => forms.extend([format!(" {call}  "), format!("{call}   ")]),
        4 => forms.extend([format!(" {call} "), format!("{call}  ")]),
        5 => forms.extend([format!(" {call}"), format!("{call} ")]),
        _ => {}
    }
    let fits = |w: &[u8]| {
        let letter_or_space = |c: u8| c.is_ascii_uppercase() || c == b' ';
        (w[0].is_ascii_digit() || letter_or_space(w[0]))
            && (w[1].is_ascii_digit() || w[1].is_ascii_uppercase())
            && w[2].is_ascii_digit()
            && w[3..].iter().all(|&c| letter_or_space(c))
    };
    // The last form that matches wins: search from the end.
    let matched = forms.iter().rev().find_map(|f| {
        f.as_bytes()
            .windows(6)
            .find(|w| fits(w))
            .map(|w| w.to_vec())
    })?;
    let ix = |c| alnum_index(c).unwrap();
    let mut v = ix(matched[0]);
    v = 36 * v + ix(matched[1]);
    v = 10 * v + ix(matched[2]);
    for &c in &matched[3..] {
        v = 27 * v + ix(c) - 10;
    }
    Some((v, portable))
}

/// Inverse of [`pack_callsign28`].
pub fn unpack_callsign28(v: u32, portable: bool) -> String {
    if v > NBASECALL {
        if let Some(g) = GROUPS.get((v - NBASECALL - 1) as usize) {
            return g.to_string();
        }
    }
    let mut v = v;
    let mut w = [0u8; 6];
    for pos in [5, 4, 3] {
        w[pos] = ALNUM[(v % 27 + 10) as usize];
        v /= 27;
    }
    w[2] = ALNUM[(v % 10) as usize];
    v /= 10;
    w[1] = ALNUM[(v % 36) as usize];
    v /= 36;
    w[0] = ALNUM[v as usize];
    let mut call: String = w.iter().map(|&c| c as char).collect();
    if let Some(rest) = call.strip_prefix("3D0") {
        call = format!("3DA0{rest}");
    }
    let b = call.as_bytes();
    if b[0] == b'Q' && b[1].is_ascii_uppercase() {
        call = format!("3X{}", &call[1..]);
    }
    if portable {
        call = format!("{}/P", call.trim());
    }
    call.trim().to_string()
}

/// Radices of the 11 alphanumeric positions, most significant first (§4.4).
const ALNUM50_RADIX: [u64; 11] = [39, 38, 38, 2, 38, 38, 38, 2, 38, 38, 38];

/// §4.4  Up to 11 characters, with `/` allowed only in positions 3 and 7, as
/// 50 bits. Used for heartbeats and compound callsigns like `VE7/KN4CRD`.
pub fn pack_alnum50(value: &str) -> u64 {
    let mut w: Vec<u8> = value
        .bytes()
        .filter(|&c| c.is_ascii_uppercase() || c.is_ascii_digit() || b" /@".contains(&c))
        .collect();
    if w.len() > 3 && w[3] != b'/' {
        w.insert(3, b' ');
    }
    if w.len() > 7 && w[7] != b'/' {
        w.insert(7, b' ');
    }
    w.resize(w.len().max(11), b' ');
    let mut v = 0u64;
    for (&c, &radix) in w.iter().zip(ALNUM50_RADIX.iter()) {
        let d = if radix == 2 {
            (c == b'/') as u64
        } else {
            alnum_index(c).unwrap() as u64
        };
        v = v * radix + d;
    }
    v
}

/// Inverse of [`pack_alnum50`]; spaces are dropped.
pub fn unpack_alnum50(v: u64) -> String {
    let mut v = v;
    let mut out = Vec::with_capacity(11);
    for &radix in ALNUM50_RADIX.iter().rev() {
        let d = v % radix;
        v /= radix;
        out.push(if radix == 2 {
            if d != 0 {
                b'/'
            } else {
                b' '
            }
        } else {
            ALNUM[d as usize]
        });
    }
    out.iter()
        .rev()
        .filter(|&&c| c != b' ')
        .map(|&c| c as char)
        .collect()
}

/// §4.5  A Maidenhead grid as 0..32399. Only the first 4 characters are
/// sent (`FN42AB` goes as `FN42`). `None` unless those are two letters A–R
/// and two digits.
pub fn pack_grid(grid: &str) -> Option<u32> {
    let g = grid.trim().as_bytes();
    if g.len() < 4 {
        return None;
    }
    let (a, b) = (g[0].to_ascii_uppercase(), g[1].to_ascii_uppercase());
    if !(b'A'..=b'R').contains(&a) || !(b'A'..=b'R').contains(&b) {
        return None;
    }
    if !g[2].is_ascii_digit() || !g[3].is_ascii_digit() {
        return None;
    }
    let (a, b) = ((a - b'A') as u32, (b - b'A') as u32);
    let (n, m) = ((g[2] - b'0') as u32, (g[3] - b'0') as u32);
    Some((179 - 10 * a - n) * 180 + (10 * b + m))
}

/// Inverse of [`pack_grid`]; empty for "no grid" (values above 32400).
pub fn unpack_grid(v: u32) -> String {
    if v > NBASEGRID {
        return String::new();
    }
    // Floor division, as the reference does: 32400 itself is not a real grid
    // and comes out as "@A90", exactly as JS8Call shows it.
    let (lon_idx, lat) = ((v / 180) as i32, (v % 180) as i32);
    let t = 179 - lon_idx;
    let (a, n) = (t.div_euclid(10), t.rem_euclid(10));
    let (b, m) = (lat / 10, lat % 10);
    format!(
        "{}{}{}{}",
        (65 + a) as u8 as char,
        (65 + b) as u8 as char,
        n,
        m
    )
}

/// An SNR as JS8Call shows it, `+05` / `-12`; empty outside ±60 dB.
pub fn format_snr(snr: i32) -> String {
    if !(-60..=60).contains(&snr) {
        return String::new();
    }
    format!("{snr:+03}")
}

/// The 6-bit number field: 0 = none, else `clamp(n, -30, 31) + 31`.
pub(crate) fn pack_num(num: Option<i32>) -> u32 {
    match num {
        None => 0,
        Some(n) => (n.clamp(-30, 31) + 31) as u32,
    }
}

pub(crate) fn pack_cmd(code: u8, inum: u32) -> u32 {
    if SNR_CMDS.contains(&code) {
        (((1 << 1) | (code == 29) as u32) << 6) + (inum & 63)
    } else {
        (code & 127) as u32
    }
}

pub(crate) fn unpack_cmd(v: u32) -> (u8, u32) {
    if v & 0x80 != 0 {
        (if v & 0x40 != 0 { 29 } else { 25 }, v & 63)
    } else {
        ((v & 127) as u8, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callsigns_round_trip() {
        for c in [
            "K1ABC", "KN4CRD", "W1AW", "G4ABC", "VK1MIC", "3DA0XYZ", "K1ABC/P", "@ALLCALL",
        ] {
            let (v, p) = pack_callsign28(c).unwrap_or_else(|| panic!("{c}"));
            assert_eq!(unpack_callsign28(v, p), c);
        }
        // The digit must land in position 3 of 6: N0CALL does not fit and
        // has to go as a compound frame.
        assert!(pack_callsign28("N0CALL").is_none());
    }

    #[test]
    fn alnum_round_trips() {
        for c in ["VE7/KN4CRD", "KN4CRD/P", "@GROUP/4", "PJ4/K1ABC", "N0CALL"] {
            assert_eq!(unpack_alnum50(pack_alnum50(c)), c);
        }
    }

    #[test]
    fn every_grid_round_trips() {
        for a in b'A'..=b'R' {
            for b in b'A'..=b'R' {
                for n in 0..10 {
                    for m in 0..10 {
                        let g = format!("{}{}{n}{m}", a as char, b as char);
                        assert_eq!(unpack_grid(pack_grid(&g).unwrap()), g);
                    }
                }
            }
        }
        assert_eq!(pack_grid("FN42"), Some(22632));
        assert_eq!(pack_grid("FN4"), None);
    }

    #[test]
    fn command_names_are_the_first_spelling() {
        for (s, c) in DIRECTED_CMDS {
            assert!(CMD_NAMES[c as usize] <= s, "{s}");
            assert_eq!(command_code(CMD_NAMES[c as usize]), Some(c));
        }
        assert_eq!(format_snr(-5), "-05");
        assert_eq!(format_snr(12), "+12");
    }
}
