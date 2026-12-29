//! Schnitte in beliebiger Lage durch ein Volumen (MPR), auch als dicke Schicht. Ergebnis sind Messwerte, keine Grauwerte.
use crate::geometrie::{V3, kreuz, skalar};
use crate::volumen::Volumen;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ebene {
    Axial,
    Koronar,
    Sagittal,
}

impl Ebene {
    /// Bildrichtungen nach rechts und unten im Patienten (x nach links, y nach hinten, z zum Kopf). Übliche Ansicht:
    /// rechte Patientenseite links im Bild, sagittal vorn links im Bild
    pub fn achsen(self) -> [V3; 2] {
        match self {
            Ebene::Axial => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            Ebene::Koronar => [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
            Ebene::Sagittal => [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        }
    }
}

/// Was entlang der Schichtdicke zusammengefasst wird
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Art {
    #[default]
    Mittel,
    Max,
    Min,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Schnitt {
    /// Mitte des ersten Bildpunkts im Patienten
    pub ort: V3,
    /// Einheitsvektoren, senkrecht zueinander
    pub rechts: V3,
    pub unten: V3,
    /// Abstand der Bildpunkte in mm, in beide Richtungen
    pub punkt: [f64; 2],
    pub masse: [usize; 2],
    /// Schichtdicke in mm; 0 ist ein dünner Schnitt
    pub dicke: f64,
    pub art: Art,
}

impl Schnitt {
    /// Ganze Ausdehnung des Volumens in dieser Ebene, durch den Ort `durch`; quadratische Bildpunkte
    pub fn durch(v: &Volumen, [rechts, unten]: [V3; 2], durch: V3, punkt: f64) -> Self {
        let n = kreuz(rechts, unten);
        let spanne = |a: V3| {
            let mut s = (f64::INFINITY, f64::NEG_INFINITY);
            for ecke in 0..8 {
                // Bis zum Rand der Bildpunkte, nicht nur bis zu ihrer Mitte
                let i = std::array::from_fn(|k| if ecke >> k & 1 == 0 { -0.5 } else { v.masse[k] as f64 - 0.5 });
                let p = skalar(v.gitter.ort(i), a);
                s = (s.0.min(p), s.1.max(p));
            }
            s
        };
        let (x, y) = (spanne(rechts), spanne(unten));
        let zahl = |s: (f64, f64)| (((s.1 - s.0) / punkt - 1e-6).ceil() as usize).max(1);
        let (a, b, c) = (x.0 + punkt / 2.0, y.0 + punkt / 2.0, skalar(durch, n));
        Schnitt {
            ort: std::array::from_fn(|k| rechts[k] * a + unten[k] * b + n[k] * c),
            rechts,
            unten,
            punkt: [punkt; 2],
            masse: [zahl(x), zahl(y)],
            dicke: 0.0,
            art: Art::Mittel,
        }
    }

    /// Ort eines Bildpunkts; ganze Zahlen sind Mitten
    pub fn ort_von(&self, x: f64, y: f64) -> V3 {
        std::array::from_fn(|k| self.ort[k] + self.rechts[k] * x * self.punkt[0] + self.unten[k] * y * self.punkt[1])
    }

    /// Bildpunkt zu einem Ort und sein Abstand von der Ebene in mm
    pub fn punkt_von(&self, p: V3) -> ([f64; 2], f64) {
        let d: V3 = std::array::from_fn(|k| p[k] - self.ort[k]);
        ([skalar(d, self.rechts) / self.punkt[0], skalar(d, self.unten) / self.punkt[1]], skalar(d, self.normale()))
    }

    pub fn normale(&self) -> V3 {
        kreuz(self.rechts, self.unten)
    }
}

/// Zwischen den acht Nachbarn gerechneter Wert an einem Index des Volumens. NaN außerhalb und neben Füllwerten: Dort gibt
/// es keinen ehrlichen Zwischenwert. Der Faktor je Schicht wirkt vor dem Mischen, denn er kann von Bett zu Bett wechseln.
#[inline]
fn probe(v: &Volumen, faktoren: Option<&[f64]>, i: V3) -> f64 {
    let mut unten = [0usize; 3];
    let mut anteil = [0f64; 3];
    for k in 0..3 {
        let n = v.masse[k] as f64;
        // Der halbe Bildpunkt am Rand gehört noch dazu; so auch bei NaN abgelehnt
        if !(i[k] >= -0.5 - 1e-6 && i[k] <= n - 0.5 + 1e-6) {
            return f64::NAN;
        }
        let x = i[k].clamp(0.0, n - 1.0);
        unten[k] = x as usize;
        anteil[k] = x - unten[k] as f64;
        // Rechenreste würden sonst einen Nachbarn hereinziehen, auch einen Füllwert
        if anteil[k] < 1e-6 {
            anteil[k] = 0.0;
        } else if anteil[k] > 1.0 - 1e-6 {
            unten[k] += 1;
            anteil[k] = 0.0;
        }
    }
    let [b, h, _] = v.masse;
    let mut summe = 0.0;
    for z in 0..=(anteil[2] > 0.0) as usize {
        let gz = if z == 0 { 1.0 - anteil[2] } else { anteil[2] };
        let f = faktoren.map_or(1.0, |f| f[unten[2] + z]);
        for y in 0..=(anteil[1] > 0.0) as usize {
            let gy = if y == 0 { 1.0 - anteil[1] } else { anteil[1] };
            let zeile = ((unten[2] + z) * h + unten[1] + y) * b + unten[0];
            let mut w = v.werte[zeile] as f64 * (1.0 - anteil[0]);
            if anteil[0] > 0.0 {
                w += v.werte[zeile + 1] as f64 * anteil[0];
            }
            summe += w * gy * gz * f;
        }
    }
    summe
}

/// Wert an einem Ort im Patienten
pub fn wert(v: &Volumen, faktoren: Option<&[f64]>, ort: V3) -> Option<f64> {
    Some(probe(v, faktoren, v.gitter.index(ort))).filter(|w| w.is_finite())
}

/// Rechnet den Schnitt; NaN, wo es keinen Wert gibt. None nach Abbruch.
pub fn schneide(v: &Volumen, faktoren: Option<&[f64]>, s: &Schnitt, abbruch: &AtomicBool) -> Option<Vec<f32>> {
    let [breite, hoehe] = s.masse;
    if breite * hoehe == 0 {
        return Some(Vec::new());
    }
    // Schritte als Index im Volumen: spart die Umrechnung je Punkt
    let index = |p: V3| v.gitter.index(p);
    let null = index(s.ort);
    let richtung = |r: V3| {
        let i = index(std::array::from_fn(|k| s.ort[k] + r[k]));
        std::array::from_fn::<f64, 3, _>(|k| i[k] - null[k])
    };
    let (dx, dy, dn) = (richtung(s.rechts.map(|x| x * s.punkt[0])), richtung(s.unten.map(|x| x * s.punkt[1])), richtung(s.normale()));
    // Halber kleinster Punktabstand: dichter bringt nichts, weiter ließe Punkte aus
    let fein = v.gitter.schritt.iter().fold(f64::INFINITY, |a, b| a.min(*b)) / 2.0;
    let lagen = ((s.dicke / fein - 1e-6).ceil() as usize).max(1);
    let tiefen: Vec<f64> = (0..lagen).map(|k| ((k as f64 + 0.5) / lagen as f64 - 0.5) * s.dicke.max(0.0)).collect();
    let punkt = |x: usize, y: usize| -> f32 {
        let i: V3 = std::array::from_fn(|k| null[k] + dx[k] * x as f64 + dy[k] * y as f64);
        let (mut summe, mut zahl, mut grenze) = (0.0, 0u32, f64::NAN);
        for t in &tiefen {
            let w = probe(v, faktoren, std::array::from_fn(|k| i[k] + dn[k] * t));
            // Am Rand des Volumens zählt, was von der Schicht darin liegt
            if w.is_finite() {
                summe += w;
                zahl += 1;
                grenze = if s.art == Art::Min { w.min(grenze) } else { w.max(grenze) };
            }
        }
        match s.art {
            _ if zahl == 0 => f32::NAN,
            Art::Mittel => (summe / zahl as f64) as f32,
            _ => grenze as f32,
        }
    };
    let mut bild = vec![f32::NAN; breite * hoehe];
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let je = hoehe.div_ceil(faeden);
    std::thread::scope(|sc| {
        for (teil, zeilen) in bild.chunks_mut(je * breite).enumerate() {
            let punkt = &punkt;
            sc.spawn(move || {
                for (y, z) in zeilen.chunks_mut(breite).enumerate() {
                    if abbruch.load(Ordering::Relaxed) {
                        return;
                    }
                    z.iter_mut().enumerate().for_each(|(x, w)| *w = punkt(x, teil * je + y));
                }
            });
        }
    });
    (!abbruch.load(Ordering::Relaxed)).then_some(bild)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumen::Gitter;

    /// Volumen, dessen Werte nur vom Ort im Patienten abhängen
    fn volumen(masse: [usize; 3], gitter: Gitter, f: impl Fn(V3) -> f64) -> Volumen {
        let mut werte = Vec::new();
        for z in 0..masse[2] {
            for y in 0..masse[1] {
                for x in 0..masse[0] {
                    werte.push(f(gitter.ort([x as f64, y as f64, z as f64])) as f32);
                }
            }
        }
        Volumen { masse, werte, einheit: "HU".into(), gitter, bezug: "1".into(), bilder: (0..masse[2]).collect(), suv: None }
    }
    fn axial() -> Gitter {
        Gitter { ort: [-20.0, -30.0, 100.0], achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], schritt: [1.0, 1.5, 4.0] }
    }
    /// Um 30° um die Längsachse gedreht aufgenommen
    fn gedreht() -> Gitter {
        let (s, c) = 30f64.to_radians().sin_cos();
        Gitter { achsen: [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]], ..axial() }
    }
    /// Koronar aufgenommen, Schichten von hinten nach vorn
    fn koronar() -> Gitter {
        Gitter { ort: [-20.0, 30.0, 140.0], achsen: [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]], schritt: [1.0, 1.5, 4.0] }
    }
    fn schnitt(v: &Volumen, f: Option<&[f64]>, s: &Schnitt) -> Vec<f32> {
        schneide(v, f, s, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn lineare_werte_bleiben_in_jeder_lage_genau() {
        // Lineare Funktionen gibt die Interpolation genau wieder, also ist jeder Punkt nachrechenbar
        let f = |p: V3| 3.0 * p[0] - 2.0 * p[1] + 0.5 * p[2] + 7.0;
        let r = 0.5f64.sqrt();
        for g in [axial(), gedreht(), koronar()] {
            let v = volumen([40, 40, 20], g, f);
            let mitte = v.gitter.ort([19.5, 19.5, 9.5]);
            let schraeg = [[r, r, 0.0], [0.0, 0.0, -1.0]];
            for achsen in [Ebene::Axial.achsen(), Ebene::Koronar.achsen(), Ebene::Sagittal.achsen(), schraeg] {
                for (dicke, art) in [(0.0, Art::Mittel), (6.0, Art::Mittel), (0.0, Art::Max)] {
                    let s = Schnitt { dicke, art, ..Schnitt::durch(&v, achsen, mitte, 0.7) };
                    let bild = schnitt(&v, None, &s);
                    let mut geprueft = 0;
                    for (n, w) in bild.iter().enumerate() {
                        let p = s.ort_von((n % s.masse[0]) as f64, (n / s.masse[0]) as f64);
                        let i = v.gitter.index(p);
                        // Nur wo die ganze Dicke zwischen Bildpunktmitten liegt
                        let rand = |k: usize| dicke / 2.0 / v.gitter.schritt[k];
                        if (0..3).all(|k| i[k] >= rand(k) && i[k] <= (v.masse[k] - 1) as f64 - rand(k)) {
                            assert!((*w as f64 - f(p)).abs() < 1e-3, "{achsen:?} {p:?}: {w} statt {}", f(p));
                            geprueft += 1;
                        }
                    }
                    assert!(geprueft > 200, "{geprueft}");
                }
            }
        }
    }

    #[test]
    fn heller_punkt_an_der_richtigen_seite() {
        // Punkt links (+x), vorn (−y), kopfwärts (+z) von der Mitte
        for g in [axial(), koronar()] {
            let ziel = {
                let v = volumen([40, 40, 20], g, |_| 0.0);
                let m = v.gitter.ort([19.0, 19.0, 9.0]);
                let i = v.gitter.index([m[0] + 8.0, m[1] - 12.0, m[2] + 12.0]).map(f64::round);
                v.gitter.ort(i)
            };
            let v = volumen([40, 40, 20], g, |p| if (0..3).all(|k| (p[k] - ziel[k]).abs() < 0.01) { 100.0 } else { 0.0 });
            let mitte = v.gitter.ort([19.0, 19.0, 9.0]);
            // Erwartet: axial rechts oben, koronar rechts oben, sagittal links oben
            for (e, rechts, oben) in [(Ebene::Axial, true, true), (Ebene::Koronar, true, true), (Ebene::Sagittal, false, true)] {
                let s = Schnitt::durch(&v, e.achsen(), ziel, 0.5);
                let bild = schnitt(&v, None, &s);
                let (n, w) = bild.iter().enumerate().filter(|(_, w)| w.is_finite()).max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
                let (x, y) = ((n % s.masse[0]) as f64, (n / s.masse[0]) as f64);
                let (m, _) = s.punkt_von(mitte);
                assert!(*w > 50.0 && (x > m[0]) == rechts && (y < m[1]) == oben, "{e:?} {x} {y} {m:?} {w}");
                let (z, tief) = s.punkt_von(ziel);
                assert!((z[0] - x).abs() <= 1.0 && (z[1] - y).abs() <= 1.0 && tief.abs() < 1e-9);
            }
        }
    }

    #[test]
    fn dicke_schicht() {
        // Rampe quer zur Schicht: über 8 mm in 16 Lagen von je 0,5 mm
        let v = volumen([40, 40, 20], axial(), |p| p[1]);
        let mitte = v.gitter.ort([20.0, 20.0, 10.0]);
        let wert = |dicke, art| {
            let s = Schnitt { dicke, art, ..Schnitt::durch(&v, Ebene::Koronar.achsen(), mitte, 1.0) };
            schnitt(&v, None, &s)[s.masse[0] * (s.masse[1] / 2) + 20] as f64
        };
        assert!((wert(8.0, Art::Mittel) - mitte[1]).abs() < 1e-4);
        assert!((wert(8.0, Art::Max) - (mitte[1] + 3.75)).abs() < 1e-4);
        assert!((wert(8.0, Art::Min) - (mitte[1] - 3.75)).abs() < 1e-4);
    }

    #[test]
    fn rand_fuellwerte_und_suv() {
        let mut v = volumen([4, 4, 4], axial(), |_| 10.0);
        let bei = |v: &Volumen, i: V3| wert(v, None, v.gitter.ort(i));
        assert_eq!((bei(&v, [-0.4, 0.0, 0.0]), bei(&v, [3.5, 3.5, 3.5])), (Some(10.0), Some(10.0)));
        assert_eq!((bei(&v, [-0.6, 0.0, 0.0]), bei(&v, [0.0, 0.0, 3.6])), (None, None));
        v.werte[0] = f32::NAN;
        assert_eq!((bei(&v, [0.5, 0.0, 0.0]), bei(&v, [1.0, 0.0, 0.0])), (None, Some(10.0)));
        // Zwei Betten mit verschiedenem Faktor: erst umrechnen, dann mischen
        let f = [1.0, 1.0, 3.0, 3.0];
        let suv = |z| wert(&v, Some(&f), v.gitter.ort([2.0, 2.0, z])).unwrap();
        assert!((suv(1.0) - 10.0).abs() < 1e-9 && (suv(1.25) - 15.0).abs() < 1e-9 && (suv(2.0) - 30.0).abs() < 1e-9);
        // Der Schnitt umfasst das Volumen genau
        let s = Schnitt::durch(&v, Ebene::Koronar.achsen(), v.gitter.ort([0.0, 1.0, 0.0]), 1.0);
        assert_eq!(s.masse, [4, 16]);
        assert!(schneide(&v, None, &s, &AtomicBool::new(true)).is_none());
    }
}
