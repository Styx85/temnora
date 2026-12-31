# CT

![CT with a distance and HU scale, artificial phantom](images/ct.png)

**Windows**
- Presets for soft tissue, lung, bone, liver and more, on keys and in the menu; add your own
- Type centre and width by hand (H), or drag with the left mouse button
- HU scale next to the image, HU value at the pointer

**Three planes (R)**
- Axial, coronal and sagittal, linked at one point; drag the handles for oblique planes
- CT starts with 3 mm slabs (mean value), adjustable; also maximum (MIP) and minimum (MinIP)
- Double-click shows one plane alone

**Soft tissue and lung side by side (D)**, scrolling together by position in the patient.

**Better to look at, never measured from**
- Noise reduction, light (E) or strong (Shift+E). A quick preview appears first; the precise result replaces it
- Edge enhancement for the bone window (C), only where values exceed about 150 HU: bone and calcium, but also contrast
  medium and metal. Skin and pleura get no bright rim. Edges may overshoot by up to 200 HU, for display only
- In the single image, E or C splits the view: processed on the left, original on the right, same slice and same window.
  Switching the last filter off returns to the single image
- Finer transitions between thick slices in the three planes (menu “CT-Bild verbessern”, off by default): cubic through four
  slices, never brighter or darker than the two neighbours. For CT with 2 to 5.5 mm slice spacing. On two thin chest CTs
  averaged to thicker slices, the error at edges was 12 to 16 % smaller than with linear interpolation. Detail lost within a
  thick slice does not come back; thin slices are always better
- Results stay in memory, so switching off and on again is immediate
- The image always says what was changed. All values come from the original data

Noise reduction makes an image calmer; it does not make lesions easier to detect, and small faint ones may fade.
Edge enhancement does not replace a reconstruction with a bone or lung kernel.

**Measuring:** distances and a sphere (mean, minimum, maximum, volume) in every view; ellipse, rectangle and angle in the
single image.

A stack with missing, tilted or unevenly spaced slices is not turned into a volume. Temnora says why instead.
