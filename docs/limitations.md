# Known limitations

- **Not a medical device, not for diagnosis**
- Used and tested by hand only on Linux with GNOME. On Windows and macOS only the automated tests have run, without the
  user interface.
- German user interface only
- Rarely tested with real files: JPEG, JPEG-LS, JPEG 2000 and RLE were checked mainly with self-made data or not at all
- Rejected with a message: some colour formats, 12-bit JPEG, segmented palettes, volumes with irregular slices
- Overlays and shutters are not drawn; a note appears in the image
- Ellipse, rectangle, angle, rotating and flipping exist in the single image only
- Measurements are not saved
- No import from CD, no export, no anonymising, no printing yet

If something cannot be displayed reliably, Temnora should refuse with a message. If you find a case where it shows
something wrong instead, please report it, **without patient data**.

The full list and the roadmap are in [PLAN.md](PLAN.md) (German).
