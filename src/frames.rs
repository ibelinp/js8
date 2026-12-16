//! One frame ↔ its meaning (spec §4.6–4.10).
//!
//! A JS8 frame carries 72 bits. The first bits say what kind of frame it is:
//!
//! | Kind | What it carries | Shown as |
//! |---|---|---|
//! | Heartbeat / CQ | sender (up to 11 characters), optional grid, CQ variant | `KN4CRD: @ALLCALL CQ DX EM73 ` |
//! | Directed | sender, recipient (standard callsigns or groups), command, number | `KN4CRD: K0OG SNR -05 ` |
//! | Compound | a callsign too long for a directed frame, optional grid | `VE7/KN4CRD: ` |
//! | Compound directed | recipient + command, after a compound frame | `J1Y ACK ` |
//! | Data | free text, compressed | `HELLO WORLD` |
//!
//! [`decode_frame`] reads any frame. The other functions here each build one
//! frame of a given kind; to turn typed text into frames, use
//! [`build_frames`](crate::build_frames) instead, which picks the kinds the
//! way JS8Call does.

use ft8::js8::{Js8Frame, I3_DATA};

use crate::data::{pack_data, unpack_data};
use crate::fields::*;

/// What one frame says, field by field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameKind {
    /// A heartbeat (`CALL: @HB HEARTBEAT GRID`) or a CQ
    /// (`CALL: @ALLCALL CQ DX GRID`).
    Heartbeat {
        /// The sending station, e.g. `KN4CRD` or `VE7/KN4CRD`.
        call: String,
        /// The CQ variant, one of [`CQS`](crate::CQS); `None` for a plain
        /// heartbeat.
        cq: Option<&'static str>,
        /// 4-character Maidenhead grid; empty if none was sent.
        grid: String,
    },
    /// A callsign that does not fit the directed format (e.g. `VE7/KN4CRD`),
    /// sent ahead of the frame it belongs to.
    Compound {
        /// The callsign, e.g. `VE7/KN4CRD`.
        call: String,
        /// Its grid with a leading space (`" EM73"`), or empty.
        extra: String,
    },
    /// The second half of a directed message involving a compound callsign:
    /// the recipient and the command.
    CompoundDirected {
        /// The recipient, e.g. `J1Y` or `VE7/J1Y`.
        call: String,
        /// The command and number as shown, e.g. `" SNR -12"`, or a grid.
        extra: String,
    },
    /// A command from one station to another: `FROM: TO CMD [NUM]`.
    Directed {
        /// Sender; `<....>` when the real callsign was sent in a compound
        /// frame just before.
        from: String,
        /// Recipient: a callsign or a group such as `@ALLCALL`.
        to: String,
        /// The command as JS8Call shows it, with its leading space where it
        /// has one, e.g. `" SNR"`, `" ACK"`, `"?"`. `" "` means free text
        /// follows in data frames. See [`CMD_NAMES`](crate::CMD_NAMES).
        cmd: &'static str,
        /// The number, if one was sent: an SNR such as `"-05"` for ` SNR`
        /// and ` HEARTBEAT SNR`, otherwise a plain number such as `"12"`.
        num: Option<String>,
    },
    /// Free text; the text itself is in [`DecodedFrame::text`].
    Data,
}

/// A decoded frame: what kind it is, and the text JS8Call would show for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedFrame {
    /// The fields, for an app that wants to act on them (e.g. reply to an
    /// SNR query or plot a grid).
    pub kind: FrameKind,
    /// The frame as JS8Call displays it, trailing space included. The
    /// frames of one message joined in order give the message's text; see
    /// [`Assembler`](crate::Assembler).
    pub text: String,
}

const MASK28: u128 = (1 << 28) - 1;
const MASK50: u128 = (1 << 50) - 1;

/// Shared layout of heartbeat and compound frames:
/// `[3 type][50 alnum][11 = num16 >> 5]` + `[5 = num16 & 31][3 bits3]`.
pub(crate) fn pack_compound_frame(
    callsign: &str,
    ftype: u8,
    num16: u32,
    bits3: u8,
) -> Option<u128> {
    let c = pack_alnum50(callsign);
    if c == 0 || ftype == 3 || ftype == 4 {
        return None;
    }
    let v64 = ((ftype as u128) << 61) | ((c as u128) << 11) | ((num16 as u128 >> 5) & 0x7FF);
    let rem8 = (((num16 & 31) << 3) | (bits3 as u32 & 7)) as u128;
    Some((v64 << 8) | rem8)
}

fn unpack_compound_frame(v: u128) -> Option<(u8, String, u32, u8)> {
    let (v64, rem8) = (v >> 8, (v & 0xFF) as u32);
    let ftype = (v64 >> 61) as u8;
    if ftype == 3 || ftype == 4 {
        return None;
    }
    let call = unpack_alnum50(((v64 >> 11) & MASK50) as u64);
    let num16 = (((v64 as u32 & 0x7FF) << 5) | (rem8 >> 3)) & 0xFFFF;
    Some((ftype, call, num16, (rem8 & 7) as u8))
}

fn unpack_heartbeat(v: u128) -> Option<DecodedFrame> {
    let (ftype, call, num, bits3) = unpack_compound_frame(v)?;
    if ftype != 0 {
        return None;
    }
    let cq = (num & (1 << 15) != 0).then_some(CQS[bits3 as usize]);
    let grid = unpack_grid(num & 0x7FFF);
    let what = match cq {
        Some(c) => format!("@ALLCALL {c}"),
        None => "@HB HEARTBEAT".to_string(),
    };
    let text = format!("{call}: {what} {grid} ");
    Some(DecodedFrame {
        kind: FrameKind::Heartbeat { call, cq, grid },
        text,
    })
}

fn unpack_compound(v: u128) -> Option<DecodedFrame> {
    let (ftype, call, extra, _) = unpack_compound_frame(v)?;
    if ftype != 1 && ftype != 2 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if extra <= NBASEGRID {
        parts.push(format!(" {}", unpack_grid(extra)));
    } else if (NUSERGRID..NMAXGRID).contains(&extra) {
        let (code, n) = unpack_cmd(extra - NUSERGRID);
        parts.push(
            CMD_NAMES
                .get(code as usize)
                .copied()
                .unwrap_or("")
                .to_string(),
        );
        if SNR_CMDS.contains(&code) {
            parts.push(format_snr(n as i32 - 31));
        }
    }
    let extra = parts.join(" ");
    if ftype == 1 {
        let text = format!("{call}: ");
        Some(DecodedFrame {
            kind: FrameKind::Compound { call, extra },
            text,
        })
    } else {
        let text = format!("{call}{extra} ");
        Some(DecodedFrame {
            kind: FrameKind::CompoundDirected { call, extra },
            text,
        })
    }
}

fn unpack_directed(v: u128) -> Option<DecodedFrame> {
    let (v64, extra) = (v >> 8, (v & 0xFF) as u32);
    if v64 >> 61 != 3 {
        return None;
    }
    let from = unpack_callsign28(((v64 >> 33) & MASK28) as u32, extra & 0x80 != 0);
    let to = unpack_callsign28(((v64 >> 5) & MASK28) as u32, extra & 0x40 != 0);
    let code = (v64 & 31) as u8;
    let cmd = CMD_NAMES[code as usize];
    let n = extra % 64;
    let num = (n != 0).then(|| {
        if SNR_CMDS.contains(&code) {
            format_snr(n as i32 - 31)
        } else {
            (n as i32 - 31).to_string()
        }
    });
    let text = match &num {
        Some(num) => format!("{from}: {to}{cmd} {num} "),
        None => format!("{from}: {to}{cmd} "),
    };
    Some(DecodedFrame {
        kind: FrameKind::Directed { from, to, cmd, num },
        text,
    })
}

/// §4.10  What a frame says, trying the types in JS8Call's order. Every
/// frame decodes as something.
pub fn decode_frame(frame: &Js8Frame) -> DecodedFrame {
    let v = frame.bits();
    let data = |text| DecodedFrame {
        kind: FrameKind::Data,
        text,
    };
    if frame.is_data() {
        return data(unpack_data(v, true).unwrap_or_default());
    }
    if let Some(text) = unpack_data(v, false) {
        return data(text);
    }
    unpack_heartbeat(v)
        .or_else(|| unpack_compound(v))
        .or_else(|| unpack_directed(v))
        .expect("types 000-011 all decode")
}

/// Why a frame could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// Callsign does not fit; directed frames need a standard callsign.
    Callsign,
    /// Not a 4-character Maidenhead grid.
    Grid,
    /// Not one of the directed commands (spec §4.6).
    Command,
    /// Not one of [`CQS`].
    Cq,
}

/// A heartbeat (`cq = None`) or CQ frame. `grid` is optional.
pub fn heartbeat(
    call: &str,
    cq: Option<&str>,
    grid: Option<&str>,
) -> Result<Js8Frame, EncodeError> {
    let mut num16 = match grid {
        Some(g) => pack_grid(g).ok_or(EncodeError::Grid)?,
        None => NMAXGRID,
    };
    let mut bits3 = 0;
    if let Some(cq) = cq {
        num16 |= 1 << 15;
        bits3 = CQS.iter().position(|c| *c == cq).ok_or(EncodeError::Cq)? as u8;
    }
    let v = pack_compound_frame(call, 0, num16, bits3).ok_or(EncodeError::Callsign)?;
    Ok(Js8Frame::from_bits(v, 0))
}

/// A compound frame: a callsign that does not fit a directed frame, with an
/// optional grid.
pub fn compound(call: &str, grid: Option<&str>) -> Result<Js8Frame, EncodeError> {
    let extra = match grid {
        Some(g) => pack_grid(g).ok_or(EncodeError::Grid)?,
        None => NMAXGRID,
    };
    let v = pack_compound_frame(call, 1, extra, 0).ok_or(EncodeError::Callsign)?;
    Ok(Js8Frame::from_bits(v, 0))
}

/// A compound-directed frame: `call` with a command and number.
pub fn compound_directed(call: &str, cmd: &str, num: Option<i32>) -> Result<Js8Frame, EncodeError> {
    let code = command_code(cmd).ok_or(EncodeError::Command)?;
    let extra = NUSERGRID + pack_cmd(code, pack_num(num));
    let v = pack_compound_frame(call, 2, extra, 0).ok_or(EncodeError::Callsign)?;
    Ok(Js8Frame::from_bits(v, 0))
}

/// A directed frame, `FROM: TO CMD [NUM]`. `cmd` is a spelling from §4.6,
/// with its leading space where it has one: `" SNR"`, `" ACK"`, `"?"`.
pub fn directed(
    from: &str,
    to: &str,
    cmd: &str,
    num: Option<i32>,
) -> Result<Js8Frame, EncodeError> {
    let (f, fp) = pack_callsign28(from).ok_or(EncodeError::Callsign)?;
    let (t, tp) = pack_callsign28(to).ok_or(EncodeError::Callsign)?;
    let code = command_code(cmd).ok_or(EncodeError::Command)?;
    let v64 = (3u128 << 61) | ((f as u128) << 33) | ((t as u128) << 5) | (code as u128 % 32);
    let rem8 = ((fp as u32) << 7) | ((tp as u32) << 6) | pack_num(num);
    Ok(Js8Frame::from_bits((v64 << 8) | rem8 as u128, 0))
}

/// As much of `text` as fits in one data frame, and how many characters
/// that used. `normal` selects the Normal-submode format; the other
/// submodes set the frame's Data flag.
pub fn data(text: &str, normal: bool) -> (Js8Frame, usize) {
    let (v, n, fast) = pack_data(text, normal);
    (Js8Frame::from_bits(v, if fast { I3_DATA } else { 0 }), n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js8calls_debug_frame_is_kn4crd_to_k0og() {
        let f = Js8Frame::new("SN5-lUuJkby0", 1).unwrap();
        let d = decode_frame(&f);
        let FrameKind::Directed { from, to, .. } = &d.kind else {
            panic!("{d:?}")
        };
        assert_eq!((from.as_str(), to.as_str()), ("KN4CRD", "K0OG"));
    }

    #[test]
    fn encoders_round_trip() {
        let hb = heartbeat("N0CALL", None, Some("EM73")).unwrap();
        assert_eq!(decode_frame(&hb).text, "N0CALL: @HB HEARTBEAT EM73 ");
        let cq = heartbeat("VE7/KN4CRD", Some("CQ DX"), None).unwrap();
        assert_eq!(decode_frame(&cq).text, "VE7/KN4CRD: @ALLCALL CQ DX  ");
        let d = directed("KN4CRD", "K0OG", " SNR", Some(-5)).unwrap();
        assert_eq!(decode_frame(&d).text, "KN4CRD: K0OG SNR -05 ");
        let c = compound_directed("K0OG", " SNR", Some(-12)).unwrap();
        assert_eq!(decode_frame(&c).text, "K0OG SNR -12 ");
        assert_eq!(
            directed("N0CALL", "K0OG", " ACK", None),
            Err(EncodeError::Callsign)
        );
        assert_eq!(
            heartbeat("K1ABC", None, Some("XX99")),
            Err(EncodeError::Grid)
        );
    }
}
