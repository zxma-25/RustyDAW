# efame – A Rust Audio DAW Prototype

**efame** (short for *E*frame **F**rame Audio **M**usic **E**ngine) is a learning‑oriented digital audio workstation built from scratch in Rust.  It uses the **eframe/egui** immediate‑mode GUI library for the front‑end and **cpal** for real‑time audio output.

## What the current implementation does

- **Transport & tempo handling** – `TransportClock` maps sample frames to musical time (bars, beats, PPQ) and supports tempo changes.
- **MIDI engine** – `MidiNote` and `MidiClip` structs store note data; a demo arpeggio can be loaded and played back.
- **Polyphonic synthesiser** – `PolySynth` (16‑voice) with selectable waveform, low‑pass filter and ADSR envelope.  Voice stealing is implemented.
- **Audio callback** – Real‑time‑safe processing that mixes synth output, metronome clicks and optional audio clips.
- **UI** – Built with `egui`/`eframe`:
  - Transport bar with BPM, time‑signature, tap‑tempo and play/stop controls.
  - Timeline widget showing a musical grid (bars/beats).
  - Controls for synth parameters (waveform, ADSR sliders, filter cutoff).
  - Drag‑and‑drop file picker for loading WAV files (async Zenity / rfd implementation).
- **Telemetry** – Live reporting of active synth voices and metronome state.

## Project structure (high‑level)

```
src/
│   main.rs               # Entry point – eframe app launch
│   lib.rs                # Crate root
│
├── audio/
│   ├── clock.rs          # TransportClock & MusicalTime
│   ├── messages.rs       # AudioCommand / AudioTelemetry enums
│   ├── midi.rs           # MidiNote, MidiClip
│   ├── synth.rs          # AdsrEnvelope, SynthVoice, PolySynth
│   └── callback.rs       # Real‑time audio processing loop
│
├── ui/
│   ├── app.rs            # Top‑level UI layout & state handling
│   └── widgets/
│       ├── timeline.rs   # Musical grid view
│       └── …             # Future widgets (piano‑roll, etc.)
│
Cargo.toml                # Dependencies (cpal, eframe, rtrb, hound, rfd …)
README.md                 # This file
``` 

## How to run

```bash
# Ensure you have a recent Rust toolchain (1.72+ recommended)
cargo run --release
```

The application opens a window with the transport bar, timeline and synth controls.  Press **Play** to hear the demo MIDI arpeggio rendered by the poly‑synth.

## Next steps (Phase 6+)

- Implement a full **piano‑roll** editor (note placement, resizing, deletion).
- Add UI for MIDI clip editing (quantisation, transpose, clip length).
- Persist synth parameters across sessions.
- Optional live keyboard input for quick testing.
- Further audio features such as mixer tracks, effects, and MIDI file import/export.

---

*This project is a learning experiment; contributions, ideas, and bug reports are welcome.*
