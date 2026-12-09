# Oxide – A Rust Audio DAW Prototype

**Oxide** is a learning‑oriented digital audio workstation built from scratch in Rust. It uses the **eframe/egui** immediate‑mode GUI library for the front-end and **cpal** for lock-free, real-time audio output.

## Features & Implementation

- **Playlist and MIDI Patterns**:
  - Start with 4 structural Playlist lanes and add lanes independently of mixer tracks.
  - Compose songs from audio clips and reusable MIDI patterns; pattern clips and audio clips can share any lane.
  - Each pattern is a named container of independent MIDI parts. Each part is named after its selected plugin, such as **OxyGen Synth**, and has its own notes and mixer-track route.
  - A pattern clip is a movable/duplicable Playlist item linked to its reusable source pattern. Double-click the clip or choose **Edit Source Pattern** to open the pattern view, which shows aligned rows with each part's plugin-derived name, note preview, volume control, and mixer-track assignment.
  - MIDI pattern volume, mixer routing, and instrument settings are saved with the project. Standalone Playlist MIDI clips use the default OxyGen Synth.
  - Place WAV or MP3 audio in the Playlist, then route each audio clip to a mixer track independently of its lane; audio clip duration is mapped to the current tempo.
  - Arrangement clip management:
    - Position and drag Audio Clips, MIDI Clips, and Pattern Clips across musical time.
    - Drag right-edge handle to resize/trim clip lengths.
    - Move clips between tracks vertically with snap alignment.
    - One-click clip duplication (`⎘ Duplicate Clip`) and deletion (`🗑 Delete Clip` / right-click).
    - Bi-directional integration with Piano Roll: edits to a source pattern's MIDI parts are immediately reflected in every pattern clip that references it.
  - Multi-lane interactive time ruler:
    - Musical bar lines, beat subdivisions, and time ruler seeking on click or drag.
    - Draggable loop region bracket (yellow bracket) with customizable loop start and loop end bars.
  - In-clip visualizations:
    - Audio clips render miniature waveform envelopes.
    - MIDI clips render miniature horizontal piano roll note previews; pattern clips show a row preview for each MIDI part.
  - Playlist lanes are structural only; mixer routing and Mute/Solo controls live on mixer tracks.
  - Lock-free real-time playback targets either the Playlist or the selected pattern, including synthesized MIDI.

- **Transport & Tempo Handling**:
  - Sample-accurate `TransportClock` mapping sample frames to musical time (bars, beats, 16ths).
  - High-precision BPM adjustment with interactive Tap-Tempo calculator.
  - Audible and visual metronome click with downbeat emphasis and accent flashers.
  - Master output volume is placed beside (and visually separated from) the metronome; project mute remains a separate control.

- **Multi-Track Engine & Mixer Console (Phase 7)**:
  - Starts with 4 mixer tracks; add tracks up to a total of 16.
  - Mixer tracks are independent from Playlist lanes and receive routing from audio clips and individual MIDI patterns.
  - **Full Channel Strip DSP**:
    - Constant-power stereo panning law (`compute_pan_gains`) with 3 dB center attenuation.
    - Track Gain / Volume fader (0.0 to +3.5 dB) with dB readout and 0 dB reset button.
    - Interactive **Mute (`M`)** and **Solo (`S`)** bus logic.
    - Live dual-channel peak LED meters per track and master bus.
  - Dedicated **Mixer Console view** (`[🎛 Mixer Console]`) and **Split View** (`[◫ Split View]`).
  - Persistent track volumes and pan settings in `settings.toml`.

- **Per-Track Effects Inserts (Phase 9)**:
  - Independent parametric EQ, stereo delay, reverb, and compressor on each track.
  - Select a mixer channel to edit its effects in the panel below the channel strips; each effect has an enable switch and live controls.
  - Effect parameters are bounded and applied on the audio thread through the existing lock-free command queue.
  - DSP buffers are allocated before audio processing begins; the callback performs no effect-related allocations or locking.

- **Built-in OxyGen Synth (Phase 13)**:
  - Each MIDI pattern part can select its own instrument when it is added to a pattern; double-click its plugin-derived name to open the instrument settings, or right-click it to delete, open the Piano Roll, or replace its plugin.
  - The part name always follows its selected plugin. OxyGen Synth exposes three configurable oscillators and a dedicated bass oscillator in its instrument settings.
  - Oscillators provide sine, triangle, saw, square, and pulse waveforms, semitone tuning, fine detune, unison voices, unison detune, and stereo spread.
  - Stateful SVF filter (low-pass, high-pass, band-pass) with envelope amount and key-tracking, dual ADSR envelopes for amp and filter, drive saturation, and glide.
  - The Audio Sampler plugin loads WAV or MP3 files as instruments. MIDI pitch transposes the sample relative to C4; choose full-sample one-shot or note-gated playback in the sampler settings.
  - MIDI pattern parts keep their own plugin settings while routing to their assigned mixer track. Standalone Playlist MIDI clips use the default OxyGen Synth.
  - Per-part instrument settings and embedded samples are saved with the project and included in offline WAV exports.

- **Standard MIDI File Import & Export (Phase 10)**:
  - Import and export Standard MIDI Files (`.mid`, `.midi`) from the piano-roll editor.
  - Direct path fields are available when the desktop file chooser is unavailable.
  - MIDI note positions, durations, velocities, clip length, and initial file tempo are preserved during import/export.
  - Imported MIDI notes from multiple tracks are merged into the active clip.

- **Oxide Project Files (Phase 11)**:
  - Open and save versioned `.oxide` projects from the **File** menu (`Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S`).
  - Direct project paths are available in the **File** menu when the desktop chooser is unavailable.
  - Project files use the `com.oxide.daw.project` format identifier and a versioned schema.
  - Playlist lanes and clips, audio-to-mixer routing, MIDI notes and patterns, tempo/time signature, mixer/effects/per-pattern instrument state, and playhead position are restored on open.
  - Audio assets are embedded as stereo float samples, so projects do not depend on external audio-file paths.
  - Opening a project with unsaved changes asks before replacing the current session.

- **Offline WAV Mixdown (Phase 12)**:
  - Export the arrangement from the **File** menu as stereo 44.1 kHz, 16-bit PCM WAV.
  - The offline renderer reuses the DAW audio processor, including Playlist audio and MIDI, mixer levels and pans, mute/solo, track effects, and per-pattern synth and sampler instruments.
  - A three-second tail is rendered for effect decay; export runs in the background without requiring an audio device.
  - A direct output path is available when the system file chooser is unavailable.
- **FL Studio-inspired workflow**:
  - Space toggles playback; `F5` opens Playlist, `F6` Audio Editor, `F7` Piano Roll, and `F9` Mixer.

- **Piano-Roll & MIDI Clip Editor (Phase 6)**:
  - 88-key interactive vertical keyboard (A0 to C8).
  - Interactive grid editing:
    - Click and drag on empty grid to create notes with configurable snap grid (`1/32`, `1/16`, `1/8`, `1/4`, `1 Bar`).
    - Drag note body to move in time and pitch.
    - Drag note right-edge handle to resize duration.
    - Right-click note to delete.
  - Dynamic red playhead tracking playback across the musical grid.
  - Clip operations:
    - Snap Grid selection (`1/32`, `1/16`, `1/8`, `1/4`, `1 Bar`).
    - Clip length adjustment (`1 Bar`, `2 Bars`, `4 Bars`, `8 Bars`).
    - One-click Quantization (`⏱ Quantize`).
    - Transposition (`▼ -1 Oct`, `▽ -1 St`, `△ +1 St`, `▲ +1 Oct`).
    - Duplicate Loop (`⎘ 2x Loop`), Reload Demo Arpeggio (`✨ Demo Arp`), and Clear (`🗑 Clear`).

- **Audio Clip & Waveform Timeline**:
  - High-performance downsampled peak overview waveform rendering.
  - Interactive scrubbing and seeking with musical grid overlay.
  - Drag-and-drop WAV/MP3 loading, a direct audio path field, and system file dialogs; Linux uses the XDG Desktop Portal with a `zenity` fallback.

- **Settings Persistence**:
  - The initial four track volumes and pans, master volume, and tempo persist across sessions in `settings.toml`.
  - Added mixer tracks and their settings persist in saved `.oxide` projects.

- **Lock-Free Audio Architecture**:
  - Real-time audio processing on a dedicated audio thread using SPSC lock-free ringbuffers (`rtrb`).
  - Zero heap allocations and zero mutexes inside the real-time audio callback.

## Project Structure

```
src/
├── main.rs                   # Application entry point and eframe runner
├── audio/
│   ├── mod.rs                # Audio module exports
│   ├── arrangement.rs        # Arrangement, ArrangementClip, SnapGrid (Phase 8)
│   ├── callback.rs           # Real-time lock-free multi-track audio summing & DSP
│   ├── clip.rs               # AudioClip, WAV/MP3 decoding, peak generation
│   ├── clock.rs              # TransportClock, MusicalTime & PPQ conversion
│   ├── engine.rs             # CPAL audio stream lifecycle & ringbuffer setup
│   ├── effects.rs            # Real-time per-track EQ, delay, reverb, and compressor
│   ├── messages.rs           # AudioCommand & AudioTelemetry lock-free messages
│   ├── midi.rs               # MidiNote, MidiClip, quantize, transpose
│   ├── render.rs             # Offline WAV rendering through the audio processor
│   ├── settings.rs           # DawSettings persistence (settings.toml)
│   ├── synth.rs              # Built-in 3-oscillator and bass MIDI synthesizer
│   ├── pattern.rs            # Multilane MIDI pattern model and Playlist placement
│   └── track.rs              # TrackChannelStrip, constant-power panning, mute/solo
└── ui/
    ├── mod.rs                # UI module exports
    ├── app.rs                # DawApp main layout, transport, view routing
    ├── logo.rs               # Rounded Oxide SVG rendering and native window icon
    └── widgets/
        ├── mod.rs            # Widget exports
        ├── arrangement.rs    # Multi-Lane ArrangementWidget & timeline lanes (Phase 8)
        ├── meter.rs          # Stereo PeakMeter widget with dB scale
        ├── mixer.rs          # Multi-Track MixerConsole widget with channel strips
        ├── piano_roll.rs     # PianoRollWidget, 88-key keyboard, note interaction
        └── timeline.rs       # TimelineView waveform & musical ruler
```

## How to Run

### Install

- **Linux x86_64:** Download `oxide-linux-x86_64-install.sh` from the [latest release](https://github.com/zxma-25/RustyDAW/releases/latest), then run `sh ./oxide-linux-x86_64-install.sh` in its download directory. It installs Oxide and adds it to the applications menu.
- **Windows x86_64:** Download and run `oxide-windows-x86_64-setup.exe` from the [latest release](https://github.com/zxma-25/RustyDAW/releases/latest).

On Linux, uninstall with `~/.local/opt/oxide/uninstall-linux.sh`; this preserves `settings.toml`. On Windows, use **Uninstall Oxide** in the Start Menu or the Windows installed-apps list.

Prebuilt installers are also published on the [GitHub Releases](https://github.com/zxma-25/RustyDAW/releases) page.

```bash
# Build and run the DAW
cargo run --release

# Run the automated unit tests suite
cargo test
```

## What's Next

- Additional production and workflow improvements.

Standard MIDI files remain interoperable `.mid`/`.midi` files and are distinct from native `.oxide` projects.
