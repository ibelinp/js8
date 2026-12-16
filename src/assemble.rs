//! Joining frames into messages (spec §5).
//!
//! A message is one or more frames from the same station: the first has the
//! First flag, the last the Last flag. Stations are told apart by audio
//! frequency, within the submode's tolerance.

use ft8::js8::{Js8Frame, Js8Submode};

use crate::frames::decode_frame;

/// A message, or as much of one as was heard.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Audio frequency of the first frame, Hz.
    pub freq_hz: f32,
    /// The frames' texts joined, as JS8Call shows them.
    pub text: String,
    /// How many frames it took.
    pub frames: usize,
    /// True if both the First and the Last frame were heard.
    pub complete: bool,
}

/// Collects decoded frames and hands back each message as its Last frame
/// arrives. Feed it every JS8 decode, slot after slot.
#[derive(Debug)]
pub struct Assembler {
    tolerance_hz: f32,
    pending: Vec<Message>,
}

impl Assembler {
    /// An empty assembler for one submode. The submode sets how far apart
    /// in frequency two frames may be and still count as one station
    /// (10 Hz for Normal and Slow, 16 for Fast, 32 for Turbo; spec §2).
    pub fn new(submode: Js8Submode) -> Self {
        // §2: how far apart two frames may be and still be one station.
        let tolerance_hz = match submode {
            Js8Submode::Normal | Js8Submode::Slow => 10.0,
            Js8Submode::Fast => 16.0,
            Js8Submode::Turbo => 32.0,
        };
        Self {
            tolerance_hz,
            pending: Vec::new(),
        }
    }

    /// Add one decoded frame. Returns the message it finishes, if any.
    pub fn add(&mut self, frame: &Js8Frame, freq_hz: f32) -> Option<Message> {
        let text = decode_frame(frame).text;
        let near = self
            .pending
            .iter()
            .position(|m| (m.freq_hz - freq_hz).abs() <= self.tolerance_hz);
        let mut msg = match near {
            // A First frame starts over, whatever was pending there.
            Some(i) if !frame.is_first() => self.pending.swap_remove(i),
            Some(i) => {
                self.pending.swap_remove(i);
                Message {
                    freq_hz,
                    text: String::new(),
                    frames: 0,
                    complete: true,
                }
            }
            // Joining part-way through: keep it, but it is not complete.
            None => Message {
                freq_hz,
                text: String::new(),
                frames: 0,
                complete: frame.is_first(),
            },
        };
        msg.text += &text;
        msg.frames += 1;
        if frame.is_last() {
            Some(msg)
        } else {
            self.pending.push(msg);
            None
        }
    }

    /// Messages still waiting for their Last frame.
    pub fn pending(&self) -> &[Message] {
        &self.pending
    }

    /// Give up on everything pending, e.g. when the band goes quiet or the
    /// frequency changes; what was heard comes back marked incomplete.
    pub fn flush(&mut self) -> Vec<Message> {
        let mut out = std::mem::take(&mut self.pending);
        for m in &mut out {
            m.complete = false;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{data, directed};
    use ft8::js8::{I3_FIRST, I3_LAST};

    fn flagged(mut f: Js8Frame, i3: u8) -> Js8Frame {
        f.i3 |= i3;
        f
    }

    #[test]
    fn joins_frames_per_station() {
        let mut a = Assembler::new(Js8Submode::Normal);
        let d1 = flagged(directed("KN4CRD", "K0OG", " ", None).unwrap(), I3_FIRST);
        let (t1, n) = data("HELLO WORLD", true);
        assert_eq!(n, 11);
        let t1 = flagged(t1, I3_LAST);
        let other = flagged(
            directed("W1AW", "@ALLCALL", " GRID?", None).unwrap(),
            I3_FIRST | I3_LAST,
        );

        assert_eq!(a.add(&d1, 1500.0), None);
        // Another station in between, 300 Hz away, finishes on its own.
        let m = a.add(&other, 1800.0).unwrap();
        assert!(m.complete && m.text.starts_with("W1AW: @ALLCALL GRID?"));
        // 4 Hz of drift is still the same station.
        let m = a.add(&t1, 1504.0).unwrap();
        assert!(m.complete);
        assert_eq!(m.frames, 2);
        assert_eq!(m.text, "KN4CRD: K0OG  HELLO WORLD");
        assert!(a.pending().is_empty());
    }

    #[test]
    fn a_message_heard_part_way_is_incomplete() {
        let mut a = Assembler::new(Js8Submode::Normal);
        let (t, _) = data("73", true);
        let m = a.add(&flagged(t, I3_LAST), 1000.0).unwrap();
        assert!(!m.complete);
        let (t, _) = data("TNX", true);
        assert_eq!(a.add(&t, 1200.0), None);
        let left = a.flush();
        assert_eq!(left.len(), 1);
        assert!(!left[0].complete);
    }
}
