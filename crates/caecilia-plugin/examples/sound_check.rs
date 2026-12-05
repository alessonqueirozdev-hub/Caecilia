// SPDX-License-Identifier: Apache-2.0
// Copyright (c) 2026 Alesson Queiroz and the Caecilia contributors.

//! Plays a fixed passage through a built Caecilia and prints a digest of
//! every sample that came out, to tell whether two builds sound the same.
//!
//!   cargo build --profile caecilia-release -p caecilia-plugin --example sound_check
//!   taskset -c 0 target/caecilia-release/examples/sound_check \
//!       <target>/bundled/Caecilia.clap [another build's Caecilia.clap ...]
//!
//! On one core, as `taskset -c 0` gives it: the instrument renders its voices
//! on every core it may use, and gives up on a group a core is late with (a
//! block of silence for those voices), which on a busy machine changes the
//! samples from one run to the next. On one core it has no other thread to
//! wait for, and renders the same samples it would with all of them when none
//! is late (`caecilia-engine`'s `tests/threads.rs`).
//!
//! Each file is loaded the way a host does (a CLAP or VST 3 bundle, or the
//! shared library itself) and plays the same passage twice: once with the
//! parameters as the plugin starts, once with every switch (each stop,
//! coupler and option with steps) at its top. The passage is chords and
//! runs on every MIDI channel, at 48 kHz in blocks of 256 frames, for eight
//! seconds each time. Every output channel of every block goes into an
//! FNV-1a digest of the samples' bits.
//!
//! Two builds whose lines show the same digests produced the same samples,
//! bit for bit. Compare builds made by the same compiler for the same kind
//! of machine: another compiler may round differently, and its digests differ
//! with the sound unchanged. The same build must show the same digests every time it
//! runs: the instrument has nothing random that is not seeded.

#![allow(unsafe_code)]

use manguebyte_core::AudioBuffer;
use manguebyte_dsp::event::{Event, EventBuffer, EventKind, NoteRef};
use manguebyte_dsp::{ProcessContext, Transport};
use manguebyte_host::any::Library;

const RATE: f64 = 48000.0;
const BLOCK: usize = 256;
const SECONDS: usize = 8;

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "give the builds to play");
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    if cores > 1 {
        println!("note: {cores} cores; the digests may change from run to run (try taskset -c 0)");
    }
    let mut failed = false;
    for path in &paths {
        match check(path) {
            Ok(line) => println!("{line}  {path}"),
            Err(e) => {
                println!("FAIL  {path}: {e}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}

/// The digest of the two passes, and how loud each was.
fn check(path: &str) -> Result<String, String> {
    let mut parts = Vec::new();
    for all_switches in [false, true] {
        let (digest, rms_db) = play(path, all_switches)?;
        if rms_db < -90.0 {
            return Err(format!("silent ({rms_db:.1} dBFS)"));
        }
        parts.push(format!("{digest:016x} ({rms_db:.2} dBFS)"));
    }
    Ok(format!("defaults {}  switches {}", parts[0], parts[1]))
}

/// One pass: a fresh instance, the passage, the digest of what came out and
/// its level.
fn play(path: &str, all_switches: bool) -> Result<(u64, f64), String> {
    // SAFETY: loading a plugin runs its code; these are our own builds.
    let library = unsafe { Library::load(path) }.map_err(|e| format!("load: {e}"))?;
    let entry = library
        .plugins()
        .first()
        .ok_or("no plugin in the bundle")?
        .clone();
    let mut plugin = library
        .create(&entry.id)
        .map_err(|e| format!("create: {e}"))?;
    let channels: usize = plugin
        .audio_outputs()
        .iter()
        .map(|bus| bus.channels as usize)
        .sum::<usize>()
        .max(2);
    let mut processor = plugin
        .activate(RATE, BLOCK)
        .map_err(|e| format!("activate: {e}"))?;
    if all_switches {
        for param in plugin.params() {
            if param.steps.is_some() && !param.bypass && !param.read_only {
                plugin
                    .set_param(param.id, param.max)
                    .map_err(|e| format!("{}: {e}", param.name))?;
            }
        }
    }

    let transport = Transport::default();
    let mut events = EventBuffer::with_capacity(64);
    let mut buffer = AudioBuffer::<f32>::new(channels, BLOCK);
    let mut digest = Fnv::new();
    let (mut sum, mut n) = (0.0f64, 0usize);
    let blocks = SECONDS * RATE as usize / BLOCK;
    for block in 0..blocks {
        events.clear();
        passage(block, &mut events);
        buffer.clear();
        processor.process_with(&mut buffer, &ProcessContext::new(&events, &transport));
        for c in 0..channels {
            for &x in buffer.channel(c) {
                digest.add(x.to_bits());
                sum += f64::from(x) * f64::from(x);
                n += 1;
            }
        }
    }
    let rms_db = 10.0 * (sum / n.max(1) as f64).max(1e-24).log10();
    Ok((digest.0, rms_db))
}

/// The notes of `block`: on each of the first four channels (the manuals and
/// the pedal of the organs the instrument carries), a chord held and let go,
/// then a run of short notes up the keyboard, each channel a little after
/// the one before.
fn passage(block: usize, events: &mut EventBuffer) {
    let mut send = |offset: usize, kind: EventKind| {
        let _ = events.push(Event {
            offset: offset as u32,
            kind,
        });
    };
    for channel in 0u8..4 {
        let start = 10 + usize::from(channel) * 37;
        let base = [36u8, 48, 60, 67][usize::from(channel)];
        let chord = [base, base + 4, base + 7, base + 12];
        let at = |b: usize| b == start;
        let off = |b: usize| b == start + 180;
        let note = |key: u8, velocity: f32, on: bool| {
            let note = NoteRef::new(channel, key);
            if on {
                EventKind::NoteOn { note, velocity }
            } else {
                EventKind::NoteOff { note, velocity }
            }
        };
        if at(block) {
            for &key in &chord {
                send(usize::from(channel) * 11, note(key, 0.8, true));
            }
        }
        if off(block) {
            for &key in &chord {
                send(usize::from(channel) * 13, note(key, 0.5, false));
            }
        }
        // The run: a note every 12 blocks (64 ms), held for 9.
        if block >= start + 200 {
            let step = block - start - 200;
            let key = base + (step / 12) as u8 % 24;
            if step % 12 == 0 && step / 12 < 24 {
                send(5, note(key, 0.7, true));
            }
            if step % 12 == 9 && step / 12 < 24 {
                send(200, note(key, 0.7, false));
            }
        }
    }
}

/// FNV-1a, 64 bits, over 32-bit words.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn add(&mut self, word: u32) {
        for byte in word.to_le_bytes() {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}
