# Temnora

**Free and open-source DICOM viewer. Blazing fast.**

Temnora opens CT, PET/CT, SPECT, MR and X-ray images from folders or a PACS. It is written in Rust with GTK 4 and
inspired by [RadiAnt](https://www.radiantviewer.com/): open, scroll, window, measure, without waiting.

![CT, PET, fusion and rotating MIP side by side, artificial phantom](docs/images/pet-ct.png)

> [!WARNING]
> **Not a medical device. Not for diagnosis.** Temnora is meant for teaching, research and looking at your own images.

## The name
*Temnora* is a coined name derived from the Greek *τέμνειν* (témnein), "to cut", the same root as in *tomography*.

## What it does
| Images | Highlights | Details |
|---|---|---|
| CT | window presets, three planes at any angle, noise reduction, edge enhancement | [CT](docs/ct.md) |
| PET and PET/CT | SUV, linked CT, PET and fusion, rotating MIP, measuring sphere with SUVmax, SUVmean, SUVpeak and TLG | [PET/CT](docs/pet-ct.md) |
| SPECT and planar scintigraphy | colour tables, cardiac colour memory, cine | [Nuclear medicine](docs/nuclear-medicine.md) |
| MR | windowing, three planes, linked series | [MR](docs/mr.md) |
| X-ray | contrast tables, rotate and flip, distances marked as measured at the detector | [X-ray](docs/x-ray.md) |

Also: [PACS access over DICOMweb](docs/pacs.md) (read-only), every DICOM field searchable, and
[every key and mouse button can be changed](docs/controls.md).

## Status
Early version 0.1. It works on Linux (GNOME). Windows and macOS (Apple silicon) builds pass the automated tests, but
nobody has used the program there yet.
The user interface is in German only. Please read the [known limitations](docs/limitations.md).

## Build and run
You need a current Rust toolchain, `gtk4` (4.14 or newer), `libadwaita` (1.5 or newer), `cmake` and a C++ compiler.

    cargo run --release -- /path/to/dicom/folder

No images at hand? Create an artificial phantom:

    cargo run --example testdaten -- /tmp/phantom

## Contributing
Contributions are welcome, see [CONTRIBUTING.md](CONTRIBUTING.md). Notes for coding agents are in [AGENTS.md](AGENTS.md),
the roadmap (German) is in [docs/PLAN.md](docs/PLAN.md). **Never attach real patient data**, not even in a screenshot.

## License
[AGPL-3.0-or-later](LICENSE). In short (only the license text is binding):

- Anyone may use, change and sell Temnora or offer services for it, companies included.
- Research and teaching are explicitly welcome, also in hospitals, companies and paid studies. Your results, images and
  measurements are not covered by the license.
- If you pass on a modified version or let others use it over a network, you must offer them its source code under the
  same license.

A manufacturer may certify and sell its own version as a medical device. That certification then covers only that
version, and the manufacturer is responsible for it.

Temnora is an independent project, not affiliated with RadiAnt or its maker.
