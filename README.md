# efame – A Rust Audio DAW Prototype

**efame** (short for *E*frame **F**rame Audio **M**usic **E**ngine) is a learning‑oriented digital audio workstation built from scratch in Rust. It uses the **eframe/egui** immediate‑mode GUI library for the front‑end and **cpal** for lock‑free, real‑time audio output.

## Features & Implementation

- **Transport & Tempo Handling**:
  - Sample-accurate `TransportClock` mapping sample frames to musical time (bars, beats, 16ths).
  - High-precision BPM adjustment with interactive Tap-Tempo calculator.
  - Audible and visual metronome click with downbeat emphasis and accent flashers.

- **Multi-Track Engine & Mixer Console (Phase 7)**:
  - 4 Discrete Audio/Instrument Tracks + Master Bus:
    - **Track 1**: Drums & Audio Clip playback.
    - **Track 2**: Synth Lead (polyphonic arpeggio & live chords).
    - **Track 3**: Dedicated Synth Bass (warm low-end foundation).
    - **Track 4**: Auxiliary Tone Generator.
  - **Full Channel Strip DSP**:
    - Constant-power stereo panning law (`compute_pan_gains`) with 3 dB center attenuation.
    - Track Gain / Volume fader (0.0 to +3.5 dB) with dB readout and 0 dB reset button.
    - Interactive **Mute (`M`)** and **Solo (`S`)** bus logic.
    - Live dual-channel peak LED meters per track and master bus.
  - Dedicated **Mixer Console view** (`[🎛 Mixer Console]`) and **Split View** (`[◫ Split View]`).
  - Persistent track volumes and pan settings in `settings.toml`.

- **Piano-Roll & MIDI Clip Editor (Phase 6)**:
  - 88-key interactive vertical keyboard (A0 to C8) with pitch auditioning on click.
  - Interactive grid editing:
    - Click and drag on empty grid to create notes with configurable snap grid (`1/32`, `1/16`, `1/8`, `1/4`, `1 Bar`).
    - Drag note body to move in time and pitch with live pitch auditioning.
    - Drag note right-edge handle to resize duration.
    - Right-click note to delete.
  - Dynamic red playhead tracking playback across the musical grid.
  - Clip operations:
    - Snap Grid selection (`1/32`, `1/16`, `1/8`, `1/4`, `1 Bar`).
    - Clip length adjustment (`1 Bar`, `2 Bars`, `4 Bars`, `8 Bars`).
    - One-click Quantization (`⏱ Quantize`).
    - Transposition (`▼ -1 Oct`, `▽ -1 St`, `△ +1 St`, `▲ +1 Oct`).
    - Duplicate Loop (`⎘ 2x Loop`), Reload Demo Arpeggio (`✨ Demo Arp`), and Clear (`🗑 Clear`).

- **Computer Keyboard Musical Typing**:
  - Live note testing using standard keyboard keys:
    - `A` (C), `W` (C#), `S` (D), `E` (D#), `D` (E), `F` (F), `T` (F#), `G` (G), `Y` (G#), `H` (A), `U` (A#), `J` (B), `K` (C+1), `O` (C#+1), `L` (D+1), `P` (D#+1).
  - Quick octave shifts with `Z` (down) and `X` (up).

- **Dual Polyphonic Synthesizers (`PolySynth`)**:
  - Lead and dedicated bass polyphonic synthesizers (up to 32 concurrent voices).
  - Multi-waveform generators (Sine, Sawtooth, Square, Triangle, White Noise).
  - Per-voice 4-stage ADSR envelope (Attack, Decay, Sustain, Release) and one-pole low-pass filter.
  - Voice stealing and voice re-triggering.
  - Synth Presets (Default, Pluck, Pad).

- **Audio Clip & Waveform Timeline**:
  - High-performance downsampled peak overview waveform rendering.
  - Interactive scrubbing and seeking with musical grid overlay.
  - Drag-and-drop WAV loading and system file dialog chooser (`zenity` / `rfd`).

- **Settings Persistence**:
  - Synth parameters (waveform, ADSR envelope, filter cutoff), track volumes, pans, and master tempo persist across sessions in `settings.toml`.

- **Lock-Free Audio Architecture**:
  - Real-time audio processing on a dedicated audio thread using SPSC lock-free ringbuffers (`rtrb`).
  - Zero heap allocations and zero mutexes inside the real-time audio callback.

## Project Structure

```
src/
├── main.rs                   # Application entry point and eframe runner
├── audio/
│   ├── mod.rs                # Audio module exports
│   ├── callback.rs           # Real-time lock-free multi-track audio summing & DSP
│   ├── clip.rs               # AudioClip, WAV decoding, peak generation
│   ├── clock.rs              # TransportClock, MusicalTime & PPQ conversion
│   ├── engine.rs             # CPAL audio stream lifecycle & ringbuffer setup
│   ├── messages.rs           # AudioCommand & AudioTelemetry lock-free messages
│   ├── midi.rs               # MidiNote, MidiClip, quantize, transpose
│   ├── settings.rs           # DawSettings persistence (settings.toml)
│   ├── synth.rs              # AdsrEnvelope, SynthVoice, PolySynth & voice stealing
│   └── track.rs              # TrackChannelStrip, constant-power panning, mute/solo
└── ui/
    ├── mod.rs                # UI module exports
    ├── app.rs                # DawApp main layout, transport, view routing
    └── widgets/
        ├── mod.rs            # Widget exports
        ├── meter.rs          # Stereo PeakMeter widget with dB scale
        ├── mixer.rs          # Multi-Track MixerConsole widget with channel strips
        ├── piano_roll.rs     # PianoRollWidget, 88-key keyboard, note interaction
        └── timeline.rs       # TimelineView waveform & musical ruler
```

## How to Run

```bash
# Build and run the DAW
cargo run --release

# Run the automated unit tests suite
cargo test
```

## What's Next (Phase 8+)

- Multi-lane horizontal arrangement view (positioning and trimming clips on the timeline).
- Track DSP effects insert chain (Parametric EQ, Stereo Delay, Reverb, Compressor).
- Standard MIDI file (.mid) import and export.
- Offline WAV bouncing/exporting.
