# Notes for coding agents

Temnora is a DICOM viewer in Rust (GTK 4, libadwaita). Wrong values, lengths or sides are worse than a missing feature.

## Rules
- **No real patient data** in code, tests, commits, screenshots or messages. Use `src/testdaten.rs`.
- What cannot be displayed reliably is rejected with a message. Never guess.
- Anything that affects values, lengths or left and right needs a test with a known result, calculated independently of
  the code under test.
- Measured values always come from the original data, never from smoothed, sharpened or interpolated images.
- Modified images say so on screen. No "SUV" label without a valid SUV.
- Take formulas, limits and nuclide data from sources and name them. No proprietary colour tables, icons or names.
- Files and PACS answers are untrusted input: check sizes, never panic.
- Keep it portable: use `Path`, no D-Bus, platform code only behind `cfg` in its own file.
- Developed and tested on Linux. Windows and macOS are planned, but there is no established test environment for them yet: do
  not claim that they work, and say when a change could not be tested there.
- Do not claim EARL compliance or suitability for diagnosis.

## Language
**English** is the common language: documentation, commit messages and new code comments. Other languages are welcome, for
example translated guides, but there is no guarantee that they are kept up to date; the English text counts.
The user interface and existing names and comments in the code are German. Translate old comments when you touch them, not in
bulk. Match the style around you: short names, comments only for the reason why.

## Commands
    cargo test
    cargo build --examples && tests/bedienung.sh     # real mouse and keyboard events, Linux only

`tests/bedienung.sh` runs in its own hidden session (`mutter`, `dbus-run-session`) with its own HOME.
`TEMNORA_ABLAUF=alles|felder|einstellungen|kugeln` runs one part. Never test against someone's real session, keyring or PACS.

## Where things are
| Part | Files |
|---|---|
| Reading files and series | `modell.rs`, `lader.rs`, `bild.rs`, `datenstrom.rs`, `tags.rs` |
| Geometry, volume, slices | `geometrie.rs`, `volumen.rs`, `vorrat.rs`, `mpr.rs`, `mip.rs` |
| SUV and measuring | `suv.rs`, `eigene.rs`, `voi.rs`, `messen.rs`, `strecken.rs` |
| Display filters for CT and PET | `verbesserung.rs`, `petrauschen.rs`, `ctbild.rs` |
| Colours | `farbe.rs`, `farbtabellen.rs` |
| Single image, fields, three planes | `ansicht.rs`, `felder.rs`, `mpransicht.rs` |
| Window, settings, keys | `hauptfenster.rs`, `einstellungen.rs`, `belegung.rs`, `anordnung.rs` |
| PACS | `dicomweb.rs`, `pacs.rs`, `zwischenspeicher.rs` |

Coordinates are DICOM LPS in millimetres. Views are linked by position in the patient, never by slice number.
Decisions, required tests and open points are in `docs/PLAN.md`. Update it together with the code.
