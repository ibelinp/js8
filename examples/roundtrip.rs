//! A complete JS8 exchange in software: what an app using it does,
//! with the radio replaced by a buffer of audio plus noise.
//!
//!     cargo run --release --example roundtrip
//!     cargo run --release --example roundtrip -- turbo "K0OG SNR -12"
//!
//! Sender: types a message, turns it into frames, and turns each frame into
//! audio, one frame per slot, starting at the submode's start delay.
//! Receiver: feeds the audio to an ft8 Monitor one symbol at a time (as live
//! audio would arrive), decodes at the end of each slot, and joins the
//! frames into a message.

use ft8::{Monitor, MonitorConfig, Protocol};
use js8::{build_frames, decode, Assembler, BuildOptions, Js8Submode};

const SAMPLE_RATE: f32 = 12000.0;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let submode = match args.get(1).map(String::as_str) {
        Some("fast") => Js8Submode::Fast,
        Some("turbo") => Js8Submode::Turbo,
        Some("slow") => Js8Submode::Slow,
        _ => Js8Submode::Normal,
    };
    let typed = args
        .get(2)
        .map_or("hello world, good copy here. 73", String::as_str);

    // ---- Sender: KN4CRD in EM73, with K0OG selected in the call list ----
    let frames = build_frames(
        "KN4CRD",
        "EM73",
        "K0OG",
        typed,
        submode,
        BuildOptions::default(),
    );
    println!("{submode:?}: \"{typed}\" -> {} frame(s)", frames.len());
    for f in &frames {
        println!("  {f}");
    }

    // ---- Receiver ----
    let mut monitor = Monitor::new(MonitorConfig {
        protocol: Protocol::Js8(submode),
        sample_rate: SAMPLE_RATE,
        ..MonitorConfig::default()
    });
    let mut assembler = Assembler::new(submode);
    let mut noise = Noise(1);

    for (slot, frame) in frames.iter().enumerate() {
        // One slot of "received" audio: the burst at 1500 Hz, 0.3 of full
        // scale, starting `start_delay` into the slot, plus noise.
        let mut audio = vec![0f32; (submode.slot_time() * SAMPLE_RATE) as usize];
        let start = (submode.start_delay() * SAMPLE_RATE) as usize;
        let burst = ft8::js8::modulate(frame, submode, 1500.0, SAMPLE_RATE);
        for (i, v) in burst.iter().enumerate() {
            audio[start + i] += 0.3 * v;
        }
        for v in audio.iter_mut() {
            *v += 0.3 * noise.next();
        }

        // Live audio arrives in pieces; the Monitor wants one symbol at a time.
        monitor.reset();
        for block in audio.chunks(monitor.block_size()) {
            monitor.process(block);
        }

        for d in monitor.decode_all(30, 10, 30) {
            let said = decode(&d).expect("JS8 monitor gives JS8 decodes");
            println!(
                "slot {slot}: {:6.1} Hz  {:+3.0} dB  {}  {:?}",
                d.freq_hz,
                d.status.snr_db,
                d.js8_frame().unwrap(),
                said.text
            );
            if let Some(message) = assembler.add(&d.js8_frame().unwrap(), d.freq_hz) {
                println!(
                    "\nmessage at {:.0} Hz ({} frames, {}):\n  {}",
                    message.freq_hz,
                    message.frames,
                    if message.complete {
                        "complete"
                    } else {
                        "partial"
                    },
                    message.text
                );
            }
        }
    }
}

/// Gaussian noise, deterministic so runs are repeatable.
struct Noise(u64);
impl Noise {
    fn uniform(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }
    fn next(&mut self) -> f32 {
        let (a, b) = (self.uniform(), self.uniform());
        (-2.0 * a.ln()).sqrt() * (std::f32::consts::TAU * b).cos()
    }
}
