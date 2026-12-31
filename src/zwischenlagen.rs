//! Finer transitions between thick CT slices in coronal, sagittal and oblique planes, for display only: cubic through four
//! slices instead of linear through two, but never beyond the two neighbouring values.
//!
//! Measured against thin slices averaged to 3 and 5 mm (`examples/zwischenlagen.rs`). What a thick slice has averaged cannot
//! be separated again. Matching structures between slices was better on the phantom, but can join two separate lesions into
//! one strand; it was dropped (commit f72cc5b). Values shown to the user always come from the linear original.
use crate::geometrie::V3;

/// Why a volume is not suitable. Spacings of 3 and 5 mm were measured
pub fn geeignet(einheit: &str, masse: [usize; 3], schritt: V3) -> Result<(), &'static str> {
    if einheit != "HU" {
        return Err("Feinere Übergänge gibt es nur für CT in HU");
    }
    if masse[2] < 4 || masse[0] == 0 || masse[1] == 0 {
        return Err("Zu wenige Schichten für feinere Übergänge");
    }
    if !(schritt[2] <= 5.5) {
        return Err("Feinere Übergänge sind über 5,5 mm Schichtabstand nicht geprüft");
    }
    if schritt[2] < 2.0 {
        return Err("Die Schichten liegen schon dicht, feinere Übergänge sind nicht nötig");
    }
    Ok(())
}

/// Between slices z and z + 1 at fraction t; `ort` is column and row. Keys, IEEE Trans ASSP 1981;29(6):1153–1160, with
/// a = −1/2, limited to the two neighbours: an overshoot would be a value nobody measured. Linear at the ends of the scan and
/// next to missing values; NaN if a neighbour itself is missing
pub fn kubisch(werte: &[f32], [b, h, n]: [usize; 3], ort: [f64; 2], z: usize, t: f64) -> f64 {
    let schicht = |z: usize| flaeche(&werte[z * b * h..(z + 1) * b * h], [b, h], ort);
    if t < 1e-6 {
        return schicht(z);
    }
    if t > 1.0 - 1e-6 {
        return schicht(z + 1);
    }
    let (u, o) = (schicht(z), schicht(z + 1));
    if z > 0 && z + 2 < n {
        let (uu, oo) = (schicht(z - 1), schicht(z + 2));
        let (t2, t3) = (t * t, t * t * t);
        let w = uu * (-0.5 * t + t2 - 0.5 * t3) + u * (1.0 - 2.5 * t2 + 1.5 * t3) + o * (0.5 * t + 2.0 * t2 - 1.5 * t3) + oo * (-0.5 * t2 + 0.5 * t3);
        if w.is_finite() {
            return w.clamp(u.min(o), u.max(o));
        }
    }
    u * (1.0 - t) + o * t
}

/// Bilinear within one slice, held at the edge
fn flaeche(bild: &[f32], [b, h]: [usize; 2], ort: [f64; 2]) -> f64 {
    let lage = |p: f64, n: usize| {
        let p = p.clamp(0.0, (n - 1) as f64);
        let p = if (p - p.round()).abs() < 1e-6 { p.round() } else { p };
        (p as usize, p - p.floor())
    };
    let ((x, fx), (y, fy)) = (lage(ort[0], b), lage(ort[1], h));
    let mut summe = 0.0;
    for (j, gy) in [(0, 1.0 - fy), (1, fy)] {
        for (i, gx) in [(0, 1.0 - fx), (1, fx)] {
            if gx * gy > 0.0 {
                summe += gx * gy * bild[(y + j) * b + x + i] as f64;
            }
        }
    }
    summe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ohne_versatz_kubisch_aber_begrenzt() {
        // By hand: weights halfway −1/16, 9/16, 9/16, −1/16
        let w = |s: [f32; 4]| s.iter().flat_map(|s| [*s; 4]).collect::<Vec<f32>>();
        let k = |s: [f32; 4], z: usize, t: f64| kubisch(&w(s), [2, 2, 4], [0.5, 0.5], z, t);
        assert!((k([0.0, 0.0, 160.0, 160.0], 1, 0.5) - 80.0).abs() < 1e-6);
        assert!((k([0.0, 0.0, 160.0, 0.0], 1, 0.5) - 90.0).abs() < 1e-6);
        // Unlimited it would be 170 · 9/8 = 191.25, brighter than both neighbours
        assert_eq!(k([0.0, 170.0, 170.0, 0.0], 1, 0.5), 170.0);
        // Linear at the end of the scan and next to a missing value
        assert!((k([0.0, 100.0, 0.0, 0.0], 0, 0.5) - 50.0).abs() < 1e-6);
        assert!((k([f32::NAN, 100.0, 0.0, 0.0], 1, 0.25) - 75.0).abs() < 1e-6);
        assert!(k([0.0, f32::NAN, 0.0, 0.0], 1, 0.5).is_nan());
    }

    #[test]
    fn eignung() {
        let m = [512, 512, 60];
        assert!(geeignet("HU", m, [0.8, 0.8, 2.0]).is_ok() && geeignet("HU", m, [0.98, 0.98, 5.0]).is_ok());
        for (e, m, s) in [("BQML", m, 5.0), ("HU", [512, 512, 3], 5.0), ("HU", m, 1.0), ("HU", m, 8.0), ("HU", m, f64::NAN)] {
            assert!(geeignet(e, m, [0.8, 0.8, s]).is_err());
        }
    }
}
