//! Lage eines Schnittbilds im Patienten (DICOM: +x links, +y hinten, +z kopfwärts).
use crate::tags;
use dicom_dictionary_std::tags as t;
use dicom_object::InMemDicomObject;

pub type V3 = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lage {
    pub ort: V3,
    /// Richtung entlang einer Bildzeile (nach rechts im Bild)
    pub rechts: V3,
    /// Richtung entlang einer Bildspalte (nach unten im Bild)
    pub unten: V3,
}

pub fn skalar(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn kreuz(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Lage {
    pub fn lies(o: &InMemDicomObject, rahmen: u32) -> Option<Self> {
        let p = tags::zahlen(
            tags::gruppe(o, rahmen, t::PLANE_POSITION_SEQUENCE),
            t::IMAGE_POSITION_PATIENT,
        );
        let r = tags::zahlen(
            tags::gruppe(o, rahmen, t::PLANE_ORIENTATION_SEQUENCE),
            t::IMAGE_ORIENTATION_PATIENT,
        );
        if p.len() != 3 || r.len() != 6 {
            return None;
        }
        let l = Lage {
            ort: [p[0], p[1], p[2]],
            rechts: [r[0], r[1], r[2]],
            unten: [r[3], r[4], r[5]],
        };
        // Unbrauchbare Richtungen (Nullvektoren, nicht senkrecht) nicht weiterverwenden
        let n = l.normale();
        ((skalar(n, n) - 1.0).abs() < 0.05).then_some(l)
    }

    pub fn normale(&self) -> V3 {
        kreuz(self.rechts, self.unten)
    }

    /// Beschriftung der Bildränder: links, rechts, oben, unten
    pub fn raender(&self) -> [String; 4] {
        let neg = |v: V3| [-v[0], -v[1], -v[2]];
        [
            richtung(neg(self.rechts)),
            richtung(self.rechts),
            richtung(neg(self.unten)),
            richtung(self.unten),
        ]
    }
}

/// Richtungsbuchstaben, wichtigste Achse zuerst: L/R links/rechts, A/P vorn/hinten, H/F Kopf/Fuß
pub fn richtung(v: V3) -> String {
    let mut a = [
        (v[0].abs(), if v[0] > 0.0 { 'L' } else { 'R' }),
        (v[1].abs(), if v[1] > 0.0 { 'P' } else { 'A' }),
        (v[2].abs(), if v[2] > 0.0 { 'H' } else { 'F' }),
    ];
    a.sort_by(|x, y| y.0.total_cmp(&x.0));
    // Nebenachsen erst ab etwa 17 Grad Kippung nennen
    a.iter().filter(|x| x.0 > 0.3).map(|x| x.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axial_beschriftung() {
        let l = Lage { ort: [0.0; 3], rechts: [1.0, 0.0, 0.0], unten: [0.0, 1.0, 0.0] };
        assert_eq!(l.raender(), ["R", "L", "A", "P"]);
        assert_eq!(l.normale(), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn koronar_und_sagittal() {
        let k = Lage { ort: [0.0; 3], rechts: [1.0, 0.0, 0.0], unten: [0.0, 0.0, -1.0] };
        assert_eq!(k.raender(), ["R", "L", "H", "F"]);
        let s = Lage { ort: [0.0; 3], rechts: [0.0, 1.0, 0.0], unten: [0.0, 0.0, -1.0] };
        assert_eq!(s.raender(), ["A", "P", "H", "F"]);
    }

    #[test]
    fn schraege_richtung() {
        assert_eq!(richtung([0.8, 0.6, 0.0]), "LP");
        assert_eq!(richtung([0.99, 0.1, 0.0]), "L");
    }
}
