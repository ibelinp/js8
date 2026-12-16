//! Typed text → frames (spec §5): what JS8Call's `buildMessageFrames` does.
//! Ported from the MIT-licensed js8call/jsc `varicode.cpp`; see LICENSE-jsc.
//!
//! The patterns are JS8Call's own. JS8Call matches them with PCRE2 in ASCII
//! mode, so `\s` and `\b` are spelled out here as ASCII classes; the Python
//! reference was checked against PCRE2 on 42,000 matches.

use std::sync::OnceLock;

use fancy_regex::{Captures, Regex};
use ft8::js8::{Js8Frame, Js8Submode, I3_DATA, I3_FIRST, I3_LAST};

use crate::checksum::{checksum16, checksum32};
use crate::data::pack_data;
use crate::fields::*;
use crate::frames::pack_compound_frame;

/// Choices JS8Call makes from its settings.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildOptions {
    /// Put `MYCALL: ` in front of plain text that names no station, so
    /// listeners know who sent it. JS8Call's default is on.
    pub force_identify: bool,
    /// Send everything as data frames, without looking for commands.
    pub force_data: bool,
}

struct Patterns {
    directed: Regex,
    heartbeat: Regex,
    compound: Regex,
    grid: Regex,
    base_call: Regex,
    compound_call: Regex,
    compound_call_start: Regex,
    alnum_mix: Regex,
}

/// PCRE's ASCII `\s` and `\b`.
fn ascii(p: &str) -> String {
    p.replace(r"\s", r"[ \t\n\x0B\x0C\r]").replace(
        r"\b",
        r"(?:(?<=[A-Za-z0-9_])(?![A-Za-z0-9_])|(?<![A-Za-z0-9_])(?=[A-Za-z0-9_]))",
    )
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let callsign = r"(?P<callsign>[@]?[A-Z0-9/]+)";
        let cmd = r"(?P<cmd>\s?(?:AGN[?]|QSL[?]|HW CPY[?]|MSG TO[:]|SNR[?]|INFO[?]|GRID[?]|STATUS[?]|QUERY MSGS[?]|HEARING[?]|(?:(?:STATUS|HEARING|QUERY CALL|QUERY MSGS|QUERY|CMD|MSG|NACK|ACK|73|YES|NO|HEARTBEAT SNR|SNR|QSL|RR|SK|FB|INFO|GRID|DIT DIT)(?=[ ]|$))|[?> ]))?";
        let grid_opt = r"(?P<grid>\s?[A-R]{2}[0-9]{2})?";
        let num = r"(?P<num>(?<=SNR)\s?[-+]?(?:3[01]|[0-2]?[0-9]))?";
        let compound_call = r"(?P<callsign>(?:[@]?|\b)(?P<extended>[A-Z0-9\/@][A-Z0-9\/]{0,2}[\/]?[A-Z0-9\/]{0,3}[\/]?[A-Z0-9\/]{0,3})\b)";
        let re = |p: String| Regex::new(&ascii(&p)).expect("valid pattern");
        Patterns {
            directed: re(format!("^{callsign}{cmd}{num}")),
            heartbeat: re(r"^\s*(?P<callsign>[@](?:ALLCALL|HB)\s+)?(?P<type>CQ CQ CQ|CQ DX|CQ QRP|CQ CONTEST|CQ FIELD|CQ FD|CQ CQ|CQ|HB|HEARTBEAT(?!\s+SNR))(?:\s(?P<grid>[A-R]{2}[0-9]{2}))?\b".into()),
            compound: re(format!(r"^\s*[`]{callsign}(?P<extra>{grid_opt}{cmd}{num})")),
            grid: re(r"(?P<grid>[A-X]{2}[0-9]{2}(?:[A-X]{2}(?:[0-9]{2})?)*)+".into()),
            base_call: re(r"(?P<callsign>\b(?P<base>([0-9A-Z])?([0-9A-Z])([0-9])([A-Z])?([A-Z])?([A-Z])?)(?P<portable>[/][P])?\b)".into()),
            compound_call: re(compound_call.into()),
            compound_call_start: re(format!("^{compound_call}")),
            alnum_mix: re("[0-9][A-Z]|[A-Z][0-9]".into()),
        }
    })
}

fn caps<'t>(rx: &Regex, s: &'t str) -> Option<Captures<'t>> {
    rx.captures(s).ok().flatten()
}

fn group<'t>(c: &Captures<'t>, name: &str) -> &'t str {
    c.name(name).map_or("", |m| m.as_str())
}

fn matches(rx: &Regex, s: &str) -> bool {
    rx.is_match(s).unwrap_or(false)
}

/// The first match covers all of `s`.
fn full(rx: &Regex, s: &str) -> bool {
    matches!(rx.find(s), Ok(Some(m)) if m.start() == 0 && m.end() == s.len())
}

fn is_group(c: &str) -> bool {
    GROUPS.contains(&c)
}

fn valid_compound(c: &str) -> bool {
    if c.replace('/', "").chars().count() > 9 {
        return false;
    }
    if let Some(i) = c.find('/') {
        return !is_group(&c[..i]);
    }
    if c.starts_with('@') {
        return true;
    }
    c.chars().count() > 2 && matches(&patterns().alnum_mix, c)
}

/// (valid, compound), as JS8Call's `isValidCallsign`.
fn is_valid_callsign(c: &str) -> (bool, bool) {
    let p = patterns();
    if is_group(c) {
        return (true, false);
    }
    if full(&p.base_call, c) {
        return (c.chars().count() > 2 && matches(&p.alnum_mix, c), false);
    }
    if full(&p.compound_call_start, c) {
        let v = valid_compound(c);
        return (v, v);
    }
    (false, false)
}

fn is_compound_callsign(c: &str) -> bool {
    let p = patterns();
    if is_group(c) && !c.starts_with('@') {
        return false;
    }
    if full(&p.base_call, c) {
        return false;
    }
    full(&p.compound_call_start, c) && valid_compound(c)
}

fn parse_callsigns(text: &str) -> Vec<&str> {
    let p = patterns();
    p.compound_call
        .captures_iter(text)
        .filter_map(|c| c.ok())
        .map(|c| group(&c, "callsign").trim())
        .filter(|c| is_valid_callsign(c).0 && !matches(&p.grid, c))
        .collect()
}

/// Command code, including the three faux commands JS8Call allows.
fn cmd_code(cmd: &str) -> Option<i32> {
    match cmd {
        " HEARTBEAT" | " HB" | " CQ" => Some(-1),
        _ => command_code(cmd).map(i32::from),
    }
}

fn pack_num_str(num: &str) -> (u32, bool) {
    if num.is_empty() {
        return (0, false);
    }
    let (v, ok) = match num.parse::<i32>() {
        Ok(v) => (v, true),
        Err(_) => (0, false),
    };
    ((v.clamp(-30, 31) + 31) as u32, ok)
}

fn heartbeat_message(text: &str, mycall: &str) -> Option<(u128, usize)> {
    let c = caps(&patterns().heartbeat, text)?;
    if mycall.is_empty() {
        return None;
    }
    let grid = group(&c, "grid");
    let kind = group(&c, "type");
    let mut packed = NMAXGRID;
    if grid.len() == 4 && matches(&patterns().grid, grid) {
        packed = pack_grid(grid).unwrap_or(NMAXGRID);
    }
    let mut bits3 = 0;
    if kind.starts_with("CQ") {
        packed |= 1 << 15;
        bits3 = CQS.iter().position(|q| *q == kind).unwrap_or(0) as u8;
    }
    let f = pack_compound_frame(mycall, 0, packed, bits3)?;
    Some((f, c.get(0).unwrap().end()))
}

/// The frame (if it packs) and how much of `text` it covers.
fn compound_message(text: &str) -> Option<(Option<u128>, usize)> {
    let c = caps(&patterns().compound, text)?;
    let call = group(&c, "callsign");
    let (grid, cmd, num) = (group(&c, "grid"), group(&c, "cmd"), group(&c, "num").trim());
    if call.is_empty() {
        return None;
    }
    let (mut ftype, mut extra) = (1, NMAXGRID);
    if let (false, Some(code)) = (cmd.is_empty(), cmd_code(cmd)) {
        extra = NUSERGRID + pack_cmd(code as u8, pack_num_str(num).0);
        ftype = 2;
    } else if !grid.is_empty() {
        extra = pack_grid(grid).unwrap_or(NMAXGRID);
    }
    Some((
        pack_compound_frame(call, ftype, extra, 0),
        c.get(0).unwrap().end(),
    ))
}

#[derive(Default)]
struct Directed {
    frame: u128,
    n: usize,
    to: String,
    to_compound: bool,
    cmd: &'static str,
    num: String,
}

fn directed_message(text: &str, mycall: &str) -> Directed {
    let mut out = Directed::default();
    let Some(c) = caps(&patterns().directed, text) else {
        return out;
    };
    let from = if is_compound_callsign(mycall) {
        "<....>"
    } else {
        mycall
    };
    let (mut to, cmd, num) = (group(&c, "callsign"), group(&c, "cmd"), group(&c, "num"));
    if cmd.is_empty() {
        return out;
    }
    let (valid, to_compound) = is_valid_callsign(to);
    if to == mycall || !valid {
        return out;
    }
    out.to = to.to_string();
    out.to_compound = to_compound;
    if to_compound {
        to = "<....>";
    }
    if cmd_code(cmd).is_none() && cmd_code(cmd.trim()).is_none() {
        return out;
    }
    let (inum, ok) = pack_num_str(num.trim());
    if ok {
        out.num = num.to_string();
    }
    let (Some((f, fp)), Some((t, tp))) = (pack_callsign28(from), pack_callsign28(to)) else {
        return out;
    };
    let mut code = 0u8;
    // The trimmed spelling wins when both are commands, as in JS8Call.
    for spelling in [cmd, cmd.trim()] {
        if let Some(s) = command_spelling(spelling) {
            out.cmd = s;
            code = command_code(s).unwrap();
        }
    }
    let v64 = (3u128 << 61) | ((f as u128) << 33) | ((t as u128) << 5) | (code as u128 % 32);
    let rem8 = (((fp as u32) << 7) + ((tp as u32) << 6) + inum) & 0xFF;
    out.frame = (v64 << 8) | rem8 as u128;
    out.n = c.get(0).unwrap().end();
    out
}

/// Byte offset of the `n`-th character.
fn char_offset(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

const BUFFERED_CMDS: [u8; 8] = [5, 9, 10, 11, 12, 13, 15, 24];

/// Checksum size for a buffered command: 16, or 0 for ` GRID`.
fn checksum_size(code: u8) -> u32 {
    match code {
        15 => 0,
        c if BUFFERED_CMDS.contains(&c) => 16,
        _ => 0,
    }
}

/// The frames for one typed message, in order, with First and Last set.
///
/// - `mycall`, `mygrid`: this station (only 4 grid characters are sent).
/// - `selected`: the station selected in the call list, or `""`. Text that
///   does not start with a callsign is sent to it.
/// - `text`: what was typed. Upper-cased first, as JS8Call's message box does.
///
/// ```
/// use js8::{build_frames, decode_frame, BuildOptions, Js8Submode};
///
/// let frames = build_frames("KN4CRD", "EM73", "K0OG", "hello world how are you",
///                           Js8Submode::Normal, BuildOptions::default());
/// let text: String = frames.iter().map(|f| decode_frame(f).text).collect();
/// assert_eq!(text, "KN4CRD: K0OG  HELLO WORLD HOW ARE YOU");
/// assert_eq!(frames[0].as_str(), "SN5-lUuJkby0"); // JS8Call's own test frame
/// ```
pub fn build_frames(
    mycall: &str,
    mygrid: &str,
    selected: &str,
    text: &str,
    submode: Js8Submode,
    opts: BuildOptions,
) -> Vec<Js8Frame> {
    let mut line = text.to_uppercase();
    let mygrid: String = mygrid.chars().take(4).collect();
    let my_compound = is_compound_callsign(mycall);
    let normal = submode == Js8Submode::Normal;
    let mut frames: Vec<Js8Frame> = Vec::new();
    let (mut has_directed, mut has_data) = (false, false);
    let mut force_identify = opts.force_identify;
    if opts.force_data {
        force_identify = false;
        has_data = true;
    }

    // Drop our own callsign from the front.
    if line.starts_with(&format!("{mycall}:")) || line.starts_with(&format!("{mycall} ")) {
        line = line[mycall.len() + 1..].trim_start().to_string();
    }

    // Address it to the selected station unless it already names someone.
    if !selected.is_empty()
        && !line.starts_with(selected)
        && !line.starts_with('`')
        && !opts.force_data
    {
        let base = line.starts_with("@ALLCALL")
            || CQS.iter().any(|c| line.starts_with(c))
            || line.starts_with("HB");
        let calls = parse_callsigns(&line);
        let std = calls
            .first()
            .is_some_and(|c| line.starts_with(c) && c.chars().count() > 3);
        if !(base || std) {
            let sep = if line.starts_with(' ') { "" } else { " " };
            line = format!("{selected}{sep}{line}");
        }
    }

    let frame = |v: u128, i3: u8| Js8Frame::from_bits(v, i3);
    while !line.is_empty() {
        let hb = heartbeat_message(&line, mycall);
        let cmp = compound_message(&line);
        let d = directed_message(&line, mycall);
        let likely_data = frames.is_empty()
            && selected.is_empty()
            && d.to.is_empty()
            && hb.is_none()
            && cmp.is_none();
        if force_identify && likely_data && !line.contains(mycall) {
            line = format!("{mycall}: {line}");
        }
        let (dat, m, fast) = pack_data(&line, normal);
        let fresh = !has_directed && !has_data;

        if let (true, Some((f, l))) = (fresh, hb) {
            frames.push(frame(f, 0));
            line = line[l..].to_string();
        } else if let (true, Some((f, o))) = (fresh, cmp.filter(|&(_, o)| o > 0)) {
            if let Some(f) = f {
                frames.push(frame(f, 0));
            }
            line = line[o..].to_string();
        } else if fresh && d.n > 0 {
            has_directed = true;
            if my_compound || d.to_compound {
                // Our call and/or theirs does not fit a directed frame: send
                // `MYCALL GRID` and `TO CMD NUM` as two compound frames.
                let de = format!("`{mycall} {mygrid}");
                let to = format!("`{}{}{}", d.to, d.cmd, d.num);
                for text in [de, to] {
                    if let Some((Some(f), _)) = compound_message(&text) {
                        frames.push(frame(f, 0));
                    }
                }
            } else {
                frames.push(frame(d.frame, 0));
            }
            line = line[d.n..].to_string();
            let code = command_code(d.cmd);
            let buffered = code.is_some_and(|c| d.cmd.contains(' ') || BUFFERED_CMDS.contains(&c));
            if buffered && !line.is_empty() {
                line = line.trim_start().to_string();
                match code.map_or(0, checksum_size) {
                    32 => line = format!("{line} {}", checksum32(&line)),
                    16 => line = format!("{line} {}", checksum16(&line)),
                    _ => {}
                }
            }
        } else if m > 0 {
            has_data = true;
            frames.push(frame(dat, if fast { I3_DATA } else { 0 }));
            line = line[char_offset(&line, m)..].to_string();
        } else {
            break; // nothing fits (JS8Call would loop forever here)
        }
    }
    if let Some(f) = frames.first_mut() {
        f.i3 |= I3_FIRST;
    }
    if let Some(f) = frames.last_mut() {
        f.i3 |= I3_LAST;
    }
    frames
}
