# Adding JS8 to an app

How to wire JS8 into an app: what to call, when,
and what the app has to do itself. [`examples/roundtrip.rs`](../examples/roundtrip.rs)
does all of this in software and is the best place to start reading code.

```
            RECEIVE                                   TRANSMIT

  radio audio (USB, 12 kHz)                  typed text
          │                                      │
          ▼                                      ▼
  ft8::Monitor  (Protocol::Js8)          js8::build_frames
          │  one decode per frame                │  one frame per slot
          ▼                                      ▼
  js8::decode  →  text, fields           ft8::js8::modulate
          │                                      │
          ▼                                      ▼
  js8::Assembler  →  whole messages      audio to the radio, keyed at
                                         slot start + start delay
```

## 1. Dependencies

```toml
[dependencies]
ft8 = { git = "https://github.com/ibelinp/ft8", branch = "main" }
js8 = { git = "https://github.com/ibelinp/js8", branch = "main" }
```

Both crates build for iOS, macOS and wasm32. `js8` embeds its 1.9 MB
dictionary in the binary and indexes it on first use (about 10 ms on an
M-series Mac; after that, lookups are instant).

## 2. Submodes and timing

| Submode | Slot | Start delay | Burst | Tone spacing | Width | Use |
|---|---|---|---|---|---|---|
| `Normal` | 15 s | 0.5 s | 12.6 s | 6.25 Hz | 50 Hz | the default; most stations |
| `Fast` | 10 s | 0.2 s | 7.9 s | 10 Hz | 80 Hz | |
| `Turbo` | 6 s | 0.1 s | 4.0 s | 20 Hz | 160 Hz | strong signals |
| `Slow` | 30 s | 0.5 s | 25.3 s | 3.125 Hz | 25 Hz | weak signals |

Slots start on multiples of the slot length counted from **UTC midnight**
(`seconds_since_midnight % slot == 0`). The computer clock must be right to
well under a second; the decoder finds signals between about −1.6 s and
+3.2 s from where they should be.

`Js8Submode` has these numbers: `slot_time()`, `start_delay()`,
`symbol_period()`, `samples_per_symbol()`.

Typical frequencies are 14.078, 7.078 and 3.578 MHz USB, with signals
between about 500 and 2500 Hz audio.

## 3. Receiving

### Feed audio

Create one `Monitor` per submode you want to hear. Several can share the
same audio, because each only decodes its own submode (this is tested).

```rust
let mut monitor = ft8::Monitor::new(ft8::MonitorConfig {
    protocol: ft8::Protocol::Js8(js8::Js8Submode::Normal),
    sample_rate: 12000.0,
    ..Default::default()
});
```

At each slot boundary, call `monitor.reset()`. As audio arrives, hand it
over in pieces of exactly `monitor.block_size()` samples (one symbol:
1920 at 12 kHz in Normal) with `monitor.process(&block)`. Doing the work as
audio arrives spreads the cost over the slot, instead of a stall at the
end. Anything after the slot is full is ignored.

Audio should be mono `f32`, ideally resampled to 12 kHz. Everything has
been tested at 12 kHz; other rates work in principle, as long as one
symbol is a whole number of samples.

### Decode

Near the end of the slot (once the burst can have finished:
`start_delay + 79 × symbol_period`), call:

```rust
for d in monitor.decode_all(30, 10, 30) {
    let frame = d.js8_frame().unwrap();          // e.g. "SN5-lUuJkby0" + flags
    let said  = js8::decode(&d).unwrap();        // what it means
    // d.freq_hz      audio frequency of the signal (tone 0), Hz
    // d.status.snr_db SNR in 2500 Hz, as JS8Call reports it, ±2 dB or so
    // d.time_sec     start time from the slot boundary, s (reads about one
    //                symbol late; subtract start_delay for a "DT" column)
    // said.text      e.g. "KN4CRD: K0OG SNR -05 "
    // said.kind      the same as fields: FrameKind::Directed { from, to, cmd, num }
}
```

`decode_all(max_candidates, min_score, max_iterations)`: 30 / 10 / 30 are
the values everything was tested with.

### Join frames into messages

Longer messages take several slots, one frame per slot. Give every decode
to one `Assembler` per submode:

```rust
if let Some(msg) = assembler.add(&frame, d.freq_hz) {
    // msg.text      "KN4CRD: K0OG  HELLO WORLD, GOOD COPY HERE. 73"
    // msg.complete  false if the first frame was missed
}
```

The assembler keeps stations apart by frequency (10 Hz in Normal) and
returns a message when its last frame arrives. If a station stops
half-way, its part-message stays in `assembler.pending()`. A sensible rule
is to call `assembler.flush()` (which returns those as incomplete) when
nothing has been heard on that frequency for two or three slots, and when
the user changes band.

### Showing text

`text` follows JS8Call's display exactly, including a trailing space after
heartbeats and commands, and a double space after `FROM: TO` when free
text follows. Trim or collapse spaces for display if you prefer; keep the
original if you compare with JS8Call.

## 4. Transmitting

### Build the frames

```rust
let frames = js8::build_frames(
    "KN4CRD",          // my callsign
    "EM73",            // my grid (only 4 characters are sent)
    "K0OG",            // selected station, or "" for none
    "hello world",     // what was typed
    js8::Js8Submode::Normal,
    js8::BuildOptions { force_identify: true, ..Default::default() },
);
```

This does what JS8Call does with the text in its message box: upper-case
it, address it to the selected station unless it already starts with a
callsign, recognise CQs, heartbeats and commands, add checksums, and
compress the rest. It never fails: text that cannot be sent at all gives
an empty list.

What to type for the common cases:

| Typed | Selected | Sent as |
|---|---|---|
| `CQ CQ CQ EM73` | — | one CQ frame (include the grid: it is only sent if typed) |
| `HB EM73` | — | one heartbeat frame |
| `SNR?` | `K0OG` | `KN4CRD: K0OG SNR?` |
| `K0OG SNR -05` | — | one directed frame |
| `hello world` | `K0OG` | `KN4CRD: K0OG  HELLO WORLD`, 2 frames |
| `K0OG MSG see you sunday` | — | directed frame + text + checksum |
| `@ALLCALL QSY 7.078` | any | to everyone |

`force_identify` (JS8Call's default is on) puts `MYCALL: ` in front of
plain text that names nobody, so listeners know who sent it.

### Turn frames into audio and key the radio

Send **one frame per slot**, in order, in consecutive slots:

```rust
for frame in &frames {
    // wait for the next slot boundary, then for submode.start_delay()
    let audio = ft8::js8::modulate(frame, submode, 1500.0, 12000.0);
    // key PTT, play `audio`, unkey
}
```

- `1500.0` is the audio frequency of the lowest tone. The signal occupies
  that plus the submode's width (50 Hz in Normal). Pick a clear spot;
  JS8Call users usually stay between 500 and 2500 Hz.
- The audio is the burst only, with a short fade at each end. Silence
  before and after, PTT and audio level are the app's job. Keep ALC at
  zero: JS8 is constant-envelope, and overdriving it splatters.
- Leave the receive side running between frames if the radio allows, so
  replies are not missed.

### Building single frames

For automatic replies, building one frame directly is simpler than
composing text: `js8::directed("KN4CRD", "K0OG", " SNR", Some(-5))`,
`js8::heartbeat("KN4CRD", None, Some("EM73"))`, and so on. Set the First
and Last flags yourself (`frame.i3 |= I3_FIRST | I3_LAST` for a one-frame
message).

## 5. What the app does itself

The crates stop at messages. JS8Call's behaviour on top of them is
application logic, not part of the protocol:

- **Automatic replies.** JS8Call flags these commands as auto-reply
  commands (ones it answers, or that are answers, without the operator):
  ` SNR?` / `?`, ` NACK`, ` HEARING?`, ` GRID?`, ` STATUS?`, ` MSG`,
  ` MSG TO:`, ` QUERY`, ` QUERY MSGS`, ` QUERY CALL`, ` ACK`, ` INFO?` and
  ` AGN?`. Relays (`>`) pass a message on to a third station.
- **Heartbeats.** Periodic `HB` frames, and replying to others' heartbeats
  with ` HEARTBEAT SNR`.
- **Inbox.** Storing ` MSG TO:` messages for others, and answering
  ` QUERY MSGS`.
- **Checksums.** Buffered commands arrive with a checksum after the text;
  `js8::checksum16` (and `checksum32`) give the value to compare with.

Add these one at a time, and only those your app needs; a receive-only
display needs none of them.

## 6. Checking it still works

```bash
cargo test                                  # all tests, including 10,779 reference cases
cargo run --release --example roundtrip     # a full exchange, printed
python3 -I tools/js8ref.py selftest         # the Python reference
```

If the Python reference changes, regenerate the cases with
`python3 -I tools/gen_xcheck.py` and run `cargo test` again.
