#![warn(missing_docs)]
//! JS8 message layer: what JS8 frames *say*, and the frames to send.
//!
//! # Where this fits
//!
//! JS8 has three layers. This crate is the middle one.
//!
//! | Layer | Job | Where |
//! |---|---|---|
//! | Radio | audio ↔ 12-character frames, all four submodes | [`ft8`] crate, [`Protocol::Js8`](ft8::Protocol::Js8) |
//! | **Messages** | frames ↔ callsigns, commands and text | **this crate** |
//! | Conversation | auto-replies, relays, inbox, heartbeat schedule | your app |
//!
//! # Receiving
//!
//! Each slot, an [`ft8::Monitor`] set to [`Protocol::Js8`](ft8::Protocol::Js8)
//! gives a list of decodes. [`decode`] says what each one means;
//! an [`Assembler`] joins the frames of multi-slot messages.
//!
//! ```
//! use js8::{decode_frame, Js8Frame};
//!
//! // JS8Call's own test frame: KN4CRD to K0OG, free text follows.
//! let f = Js8Frame::new("SN5-lUuJkby0", 1).unwrap();
//! assert_eq!(decode_frame(&f).text, "KN4CRD: K0OG  ");
//! ```
//!
//! # Sending
//!
//! [`build_frames`] turns typed text into frames the way JS8Call does;
//! [`ft8::js8::modulate`] turns each frame into audio, one frame per slot.
//!
//! ```
//! use js8::{build_frames, BuildOptions, Js8Submode};
//!
//! let frames = build_frames("KN4CRD", "EM73", "", "K0OG SNR -05",
//!                           Js8Submode::Normal, BuildOptions::default());
//! assert_eq!(frames.len(), 1);
//! ```
//!
//! To build a single frame of a known kind instead, use [`heartbeat`],
//! [`directed`], [`compound`], [`compound_directed`] or [`data`].
//!
//! `docs/INTEGRATION.md` walks through a complete receive and transmit loop,
//! and `examples/roundtrip.rs` runs one in software.
//!
//! # Correctness
//!
//! The protocol is written up in `JS8_SPEC.md`; section numbers in these
//! docs (§4.6 and so on) refer to it. `tools/js8ref.py` is the same spec as
//! Python. Every function here is tested against it on thousands of random
//! cases (`tests/xcheck.json`), and the reference was checked against
//! JS8Call's source, JS8Call's decoder and PCRE2. On the air (December
//! 2026, 40 m), real JS8Call stations decoded and answered a heartbeat
//! sent with it, and their replies decoded correctly.
//!
//! # Text
//!
//! JS8 text is Latin-1 and upper case. [`build_frames`] upper-cases what it
//! is given, as JS8Call's message box does; characters outside Latin-1
//! cannot be sent.

mod assemble;
mod checksum;
mod compose;
mod data;
mod fields;
mod frames;

pub use assemble::{Assembler, Message};
pub use checksum::{checksum16, checksum32};
pub use compose::{build_frames, BuildOptions};
pub use fields::{format_snr, pack_grid, unpack_grid, CMD_NAMES, CQS, GROUPS};
pub use frames::{
    compound, compound_directed, data, decode_frame, directed, heartbeat, DecodedFrame,
    EncodeError, FrameKind,
};
pub use ft8::js8::{Js8Frame, Js8Submode};

/// What a decode from an [`ft8::Monitor`] says; `None` if the monitor was
/// not set to [`Protocol::Js8`](ft8::Protocol::Js8).
///
/// Same as [`decode_frame`] on [`ft8::Decode::js8_frame`].
pub fn decode(d: &ft8::Decode) -> Option<DecodedFrame> {
    d.js8_frame().map(|f| decode_frame(&f))
}
