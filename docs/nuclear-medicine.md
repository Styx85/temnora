# SPECT and planar scintigraphy

- Standard DICOM colour tables (Hot Iron, Hot Metal Blue, PET and others), three rainbows and one evenly graded table
- Separate start colour for scintigraphy and SPECT
- **Heart:** if the file names the heart as the body part, the next cardiac study starts with the colour table you used
  last. Temnora does not guess this from the series name
- Step colour tables carry a note that the German guideline advises against them for myocardial SPECT
- Cine playback (X) with adjustable speed
- Three planes for SPECT if the slices form a regular volume

**Not there yet:** SPECT/CT fusion, polar maps, washout, kidney and thyroid evaluation. Multi-frame SPECT files can be
scrolled, but may not form a volume. No real SPECT data has been tested so far.
