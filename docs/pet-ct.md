# PET and PET/CT

![Measuring sphere in CT, PET, fusion and MIP, artificial phantom](images/sphere.png)

**Views**
- CT, PET, fusion and rotating MIP (A); CT, PET and fusion (U); CT and PET (B); your own layouts
- All fields follow the same position in the patient. Fusion needs a common frame of reference; otherwise Temnora warns
- The MIP is calculated from the PET data, so its window and colours can be changed
- Optional noise reduction, light (J) or strong (Shift+J), off by default, for PET fields, fusion and the three planes. The
  image says so, the MIP and all measured values stay original. Small lesions, even intense ones, and small cold
  defects may fade clearly, and single noise peaks can remain and look like small lesions. In the single image, J shows
  the filtered PET next to the original
- Hot Iron for fusion by default, adjustable opacity, 13 colour tables

**SUV (body weight)**
- From activity, injection time, decay correction and weight; per slice, also for uncorrected data with several bed
  positions
- If something needed is missing or contradictory, there is no SUV, and Temnora gives the reason
- Injection time, nuclide, activity, height and weight can be corrected for display; the file stays untouched, and the
  image says so
- Ranges such as SUV 0 to 5 on keys; the lower limit stays at 0 unless you change it

**Measuring sphere (K)**
- SUVmax, SUVmean, SUVpeak (1 cm³ sphere), volume and TLG
- Whole sphere, a percentage of the maximum or a fixed threshold
- Appears at the same place in CT, PET, fusion, MIP and the three planes. Placed in the MIP, it goes to the depth of the
  maximum

**Tested** with artificial phantoms of known activity, and partly recalculated independently on one anonymous real
study. A comparison with an established program and tests with data from more manufacturers are still missing.
SUVpeak is based on body weight, so it is not a PERCIST value.
