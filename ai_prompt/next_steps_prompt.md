# AI Prompt for Continuing the Oxide DAW Project

## Goal
Create an Antigravity sub-agent (or run directly) that **examines the current codebase** in the Oxide repository and **continues working on the remaining phases** of the DAW implementation. The agent should:
1. **Identify which phases are incomplete** based on the roadmap and existing source files.
2. **Prioritise the next logical phase** (currently Phase 12 – Offline WAV bouncing/exporting).
   - Preserve the versioned `.oxide` project format and keep Standard MIDI (`.mid` / `.midi`) interchange separate from native project files.
3. **Implement the missing functionality** while respecting the project constraints:
   - Use `eframe/egui` for all UI components.
   - Keep real‑time audio processing lock‑free and heap‑allocation‑free.
   - Follow the existing module layout (`src/audio`, `src/ui/widgets`).
   - Write clean, idiomatic Rust with comments/documentation.
4. **Update telemetry and UI state** so that new features appear correctly in the running application.
5. **Run `cargo test` / `cargo build` locally** to verify that the code compiles after changes.

## Suggested Work Plan (high‑level)
| Step | Description |
|------|-------------|
| **A** | Scan the repository (`src/`) to confirm which modules already exist and which are still placeholders. |
| **B** | Implement the **Piano‑Roll widget** (`src/ui/widgets/piano_roll.rs`):
   - Render 88‑key vertical piano keyboard.
   - Draw notes from `MidiClip` on the timeline grid.
   - Allow click/drag to create, move, and resize notes; right‑click to delete.
| **C** | Add **MIDI Clip Editing UI** in `src/ui/app.rs` (or a dedicated widget): length adjustment, quantise, transpose, add/remove note buttons.
| **D** | (Optional) Capture host keyboard input for live note testing.
| **E** | Persist synth parameters (waveform, ADSR, cutoff) using a simple config file (`settings.toml`) loaded at startup.
| **F** | Write unit tests for `MidiClip` manipulation and `PolySynth` voice allocation.
| **G** | Clean up dead‑code warnings, add documentation comments for new structs/functions.
| **H** | Update the README with the new features and usage instructions.

## Execution Instructions for the Agent
1. **Read the repository** using the built‑in file‑reading tools or by invoking a `research` sub‑agent.
2. **Determine the current phase** by inspecting the existing code (look for `piano_roll.rs`, UI hooks, etc.).
3. **Follow the work plan** above, committing changes to the appropriate files.
4. **Run `cargo build`** after each logical chunk to ensure the project stays buildable.
5. **Provide a short status report** after completing each step, including any open questions or decisions that need user input.

---
*This prompt is intended for the Antigravity AI to autonomously continue the development of the Oxide DAW project. Adjust the steps as needed based on the actual state of the codebase.*
