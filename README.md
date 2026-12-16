# js8

A JS8 library in Rust, MIT licensed: receive and send the digital mode used
by [JS8Call](https://github.com/js8call/js8call), from audio to readable
messages and back. It builds for macOS, iOS and WebAssembly. This is an
independent project, not affiliated with JS8Call.

It is shared as is, in case it is useful to someone. There is no support, but
you are free to copy it and change it.

## What JS8 is, and what this does

JS8 is a keyboard-to-keyboard mode built on FT8's signal: the same 8-tone
bursts and timed slots, but carrying free-form messages instead of fixed
contest exchanges. A message is split into frames of 12 characters, sent one
frame per slot (every 15 seconds in the usual Normal speed), and joined back
together at the other end.

The work is split over two libraries:

| | What it does | Where |
|---|---|---|
| **Radio layer** | turns audio into frames and frames into audio, in all four JS8 speeds | [`ibelinp/ft8`](https://github.com/ibelinp/ft8), next to FT8 |
| **Message layer** | turns frames into callsigns, commands and text, and typed text into frames | **this repository** |

Your app sits on top: it supplies audio and timing, shows
what was heard, and decides what to send.

## What works

- **Hearing JS8**: Normal, Fast, Turbo and Slow, several stations at once.
- **Reading every kind of frame**: heartbeats, CQs, commands to a station
  (`KN4CRD: K0OG SNR -05`), long callsigns like `VE7/KN4CRD`, and free
  text in both of JS8's compression schemes.
- **Joining multi-slot messages** back into one line per station.
- **Sending**: typed text is turned into frames exactly as JS8Call does it,
  including addressing, commands, checksums and long callsigns, and each
  frame into audio.

What it does not do (yet) is JS8Call's automatic behaviour: answering
`SNR?`, sending heartbeats on a timer, relaying, or keeping an inbox. That
is up to the app; [`docs/INTEGRATION.md`](docs/INTEGRATION.md) lists what
it involves.

## How it was checked

Nothing here was taken on trust. Each step was checked against JS8Call's
own code:

| What | Checked against | Result |
|---|---|---|
| Tones we send | JS8Call's encoder | identical |
| Our signals | JS8Call's decoder (built from its source, as a test tool only) | all decoded, every speed |
| JS8Call's signals | our decoder | all decoded, every speed |
| Weak signals at −18 dB | JS8Call's decoder on the same audio | about the same success rate |
| Reading frames | Python reference (`tools/js8ref.py`) | 3,000 random frames, all identical |
| Building frames | Python reference | 3,779 random cases, all identical |
| Typed text → frames | Python reference, whose text patterns match PCRE2 (JS8Call's pattern engine) on 42,000 tests | 4,000 random messages, all identical |
| The whole chain | typed text → audio → decoder → text | Normal, Fast, Turbo |

**On the air:** a heartbeat sent with this library on 40 m was answered by
five JS8Call stations (they heard it at −12 to +01 dB), and all five replies
decoded. So sending and receiving both work with real JS8Call stations.

**Still to do:** a side-by-side comparison with JS8Call on the same off-air
audio, to confirm it hears the same weak stations.

## For developers

| Path | What it is |
|---|---|
| [`src/`](src) | The Rust library. Start at `lib.rs`; `cargo doc --open` shows it all |
| [`docs/INTEGRATION.md`](docs/INTEGRATION.md) | How to add JS8 to an app: receiving, transmitting, timing, what the app must do |
| [`examples/roundtrip.rs`](examples/roundtrip.rs) | A complete exchange in software: type, transmit, receive, read |
| [`JS8_SPEC.md`](JS8_SPEC.md) | The protocol, written up from JS8Call's source in our own words |
| [`tools/js8ref.py`](tools/js8ref.py) | The spec as runnable Python, the reference everything is tested against |
| [`tests/`](tests) | `vectors.json` (hand-checked cases), `xcheck.json` (10,779 reference cases), end-to-end tests |
| [`tables/`](tables) | LDPC code tables and the 262,144-word JSC dictionary |
| `tools/gen_*.py`, `tools/extract_*.py` | Regenerate the derived files from their sources |

```bash
cargo test                                   # everything
cargo run --release --example roundtrip      # watch a message go through
python3 -I tools/js8ref.py selftest          # the Python reference
```

To use it, add both crates to your `Cargo.toml`:

```toml
ft8 = { git = "https://github.com/ibelinp/ft8", branch = "main" }
js8 = { git = "https://github.com/ibelinp/js8", branch = "main" }
```

A short taste of the API:

```rust
// Receiving: `d` is a decode from an ft8::Monitor set to Protocol::Js8.
let said = js8::decode(&d).unwrap();
println!("{:.0} Hz  {}", d.freq_hz, said.text);      // "1500 Hz  KN4CRD: K0OG SNR -05 "

// Sending: typed text to frames, then each frame to audio, one per slot.
let frames = js8::build_frames("KN4CRD", "EM73", "K0OG", "hello world",
                               js8::Js8Submode::Normal, Default::default());
let audio = ft8::js8::modulate(&frames[0], js8::Js8Submode::Normal, 1500.0, 12000.0);
```

Changing something? Change `tools/js8ref.py` first, describe it in
`JS8_SPEC.md`, regenerate `tests/xcheck.json` with
`python3 -I tools/gen_xcheck.py`, then make the Rust match.

## Licensing

MIT ([`LICENSE`](LICENSE)).

- The message layer and the JSC dictionary come from
  [`js8call/jsc`](https://github.com/js8call/jsc), which its copyright
  holder relicensed as MIT ([`LICENSE-jsc`](LICENSE-jsc)). The Rust code is
  a port of that code.
- The radio-layer facts (code tables, timings, sync patterns) were taken
  from GPL JS8Call as protocol parameters only. No GPL code was copied; the
  implementation is our own, in the `ft8` crate.
- JS8Call's decoder and encoder were compiled from source only as test
  tools, outside this repository, to check compatibility.

See `JS8_SPEC.md` §0 for details.
