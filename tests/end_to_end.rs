//! Audio all the way to text: frames are built here, turned into audio and
//! decoded by the ft8 crate's JS8 receiver, then read back here.

use ft8::js8::{I3_FIRST, I3_LAST};
use ft8::{decode_with, MonitorConfig, Protocol};
use js8::*;

fn slot_audio(frame: &Js8Frame, sm: Js8Submode, f0: f32) -> Vec<f32> {
    let mut audio = vec![0f32; (sm.slot_time() * 12000.0) as usize];
    let start = (sm.start_delay() * 12000.0) as usize;
    for (i, v) in ft8::js8::modulate(frame, sm, f0, 12000.0)
        .iter()
        .enumerate()
    {
        audio[start + i] = *v;
    }
    audio
}

#[test]
fn two_frame_message_over_the_air() {
    for sm in [Js8Submode::Normal, Js8Submode::Turbo] {
        let mut first = directed("KN4CRD", "K0OG", " ", None).unwrap();
        first.i3 |= I3_FIRST;
        let (mut second, n) = data("HELLO WORLD", sm == Js8Submode::Normal);
        assert_eq!(n, 11);
        second.i3 |= I3_LAST;

        let mut asm = Assembler::new(sm);
        let mut done = None;
        for (frame, f0) in [(first, 1500.0), (second, 1502.0)] {
            let decodes = decode_with(
                &slot_audio(&frame, sm, f0),
                MonitorConfig {
                    protocol: Protocol::Js8(sm),
                    ..Default::default()
                },
            );
            assert_eq!(decodes.len(), 1, "{sm:?}");
            let d = &decodes[0];
            assert!(decode(d).is_some());
            done = asm.add(&d.js8_frame().unwrap(), d.freq_hz);
        }
        let m = done.expect("message complete after the Last frame");
        assert!(m.complete);
        assert_eq!(m.text, "KN4CRD: K0OG  HELLO WORLD", "{sm:?}");
    }
}

/// What an operator does: type a message, send it, and read it at the other
/// end, one frame per slot.
#[test]
fn typed_message_over_the_air() {
    for (sm, mycall, to, typed, want) in [
        (
            Js8Submode::Normal,
            "KN4CRD",
            "K0OG",
            "hello world how are you",
            "KN4CRD: K0OG  HELLO WORLD HOW ARE YOU",
        ),
        (
            Js8Submode::Fast,
            "VE7/KN4CRD",
            "J1Y",
            "ACK",
            "VE7/KN4CRD: J1Y ACK ",
        ),
        (
            Js8Submode::Turbo,
            "KN4CRD",
            "",
            "CQ DX EM73",
            "KN4CRD: @ALLCALL CQ DX EM73 ",
        ),
    ] {
        let frames = build_frames(mycall, "EM73", to, typed, sm, BuildOptions::default());
        let mut asm = Assembler::new(sm);
        let mut done = None;
        for f in &frames {
            let decodes = decode_with(
                &slot_audio(f, sm, 1200.0),
                MonitorConfig {
                    protocol: Protocol::Js8(sm),
                    ..Default::default()
                },
            );
            assert_eq!(decodes.len(), 1, "{sm:?} {typed}");
            done = asm.add(&decodes[0].js8_frame().unwrap(), decodes[0].freq_hz);
        }
        let m = done.unwrap();
        assert!(m.complete);
        assert_eq!(m.text, want, "{sm:?}");
    }
}
