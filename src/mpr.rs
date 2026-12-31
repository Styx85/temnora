//! Schnitte in beliebiger Lage durch ein Volumen (MPR), auch als dicke Schicht. Ergebnis sind Messwerte, keine Grauwerte.
use crate::geometrie::{V3, kreuz, skalar};
use crate::volumen::Volumen;
use std::sync::atomic::{AtomicBool, Ordering};

/// Mehr Bildpunkte je Richtung sieht man nicht, sie kosten nur Zeit
const FEINSTE: usize = 1536;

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

    /// Nächstliegende Ebene, ihr Winkel dazu in Grad und ob der Blick von der anderen Seite kommt als üblich
    pub fn naechste(achsen: [V3; 2]) -> (Self, f64, bool) {
        let n = kreuz(achsen[0], achsen[1]);
        let k = (0..3).max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs())).unwrap_or(2);
        let e = [Ebene::Sagittal, Ebene::Koronar, Ebene::Axial][k];
        let [r, u] = e.achsen();
        (e, n[k].abs().min(1.0).acos().to_degrees(), skalar(n, kreuz(r, u)) < 0.0)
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
    /// Aus welcher Fassung des Volumens gerechnet, siehe `ctbild::Fassung`; 0 ist das Original
    pub fassung: u8,
    /// Cubic between slices, for display only (`zwischenlagen`)
    pub kubisch: bool,
}

/// Achse des Volumens, die in diese Richtung oder ihr entgegen läuft. Über die ganze Aufnahme darf die Richtung höchstens
/// 1 % eines Bildpunkts abweichen, sonst wären Werte am Rand schon merklich gemischt.
pub fn achse(v: &Volumen, r: V3) -> Option<usize> {
    achse_bis(v, r, 0.01)
}

/// Wie `achse`, mit erlaubter Abweichung in Teilen eines Bildpunkts
pub fn achse_bis(v: &Volumen, r: V3, anteil: f64) -> Option<usize> {
    let g = &v.gitter;
    let weit = (0..3).map(|a| g.schritt[a] * v.masse[a] as f64).fold(0.0, f64::max);
    let fein = g.schritt.iter().fold(f64::INFINITY, |a, b| a.min(*b));
    (0..3).find(|a| (0..3).all(|b| b == *a || skalar(g.achsen[b], r).abs() * weit <= anteil * fein))
}

/// Ausdehnung des Volumens in einer Richtung, bis zum Rand der Bildpunkte und nicht nur bis zu ihrer Mitte
pub fn spanne(v: &Volumen, r: V3) -> (f64, f64) {
    let mut s = (f64::INFINITY, f64::NEG_INFINITY);
    for ecke in 0..8 {
        let i = std::array::from_fn(|k| if ecke >> k & 1 == 0 { -0.5 } else { v.masse[k] as f64 - 0.5 });
        let p = skalar(v.gitter.ort(i), r);
        s = (s.0.min(p), s.1.max(p));
    }
    s
}

/// Dreht einen Vektor um eine Achse der Länge 1. Positiv heißt im Bild mit dieser Normale: im Uhrzeigersinn
fn drehe(r: V3, um: V3, winkel: f64) -> V3 {
    let (s, c) = winkel.sin_cos();
    let (q, l) = (kreuz(um, r), skalar(um, r));
    std::array::from_fn(|k| r[k] * c + q[k] * s + um[k] * l * (1.0 - c))
}

/// Dreht die beiden anderen Ebenen um die Blickrichtung der Ebene `i`; ihr eigenes Bild bleibt stehen
pub fn drehe_andere(achsen: &mut [[V3; 2]; 3], i: usize, winkel: f64) {
    let n = kreuz(achsen[i][0], achsen[i][1]);
    let norm = |v: V3| v.map(|x| x / skalar(v, v).sqrt());
    for (j, a) in achsen.iter_mut().enumerate() {
        if j != i {
            let r = norm(drehe(a[0], n, winkel));
            let u = drehe(a[1], n, winkel);
            // Rundungsreste sammeln sich beim Ziehen, die Richtungen müssen senkrecht bleiben
            let s = skalar(u, r);
            *a = [r, norm(std::array::from_fn(|k| u[k] - s * r[k]))];
        }
    }
}

/// Gemeinsamer Punkt der drei zueinander senkrechten Ebenen. Liegen alle entlang der Aufnahme, die nächste
/// Bildpunktmitte: So zeigen sie echte Messwerte. Sonst genau dieser Ort, denn das Runden würde die anderen Ebenen
/// verschieben. Er darf dann neben der Aufnahme liegen, solange jede Ebene sie noch erreicht; sonst endete das Blättern
/// vor ihrem Rand.
pub fn kreuzpunkt(v: &Volumen, p: V3, achsen: &[[V3; 2]; 3]) -> V3 {
    if achsen.iter().all(|a| gerade(v, *a)) {
        let i = v.gitter.index(p);
        return v.gitter.ort(std::array::from_fn(|k| i[k].round().clamp(0.0, v.masse[k] as f64 - 1.0)));
    }
    achsen.iter().fold(p, |p, a| {
        let n = kreuz(a[0], a[1]);
        let (s, d) = (spanne(v, n), skalar(p, n));
        std::array::from_fn(|k| p[k] + n[k] * (d.clamp(s.0, s.1) - d))
    })
}

/// Zeigt der Schnitt in seiner Mitte echte Bildpunkte, ohne in der Ebene oder zwischen zwei Schichten zu mischen?
pub fn echt(v: &Volumen, s: &Schnitt) -> bool {
    gerade(v, [s.rechts, s.unten])
        && achse(v, s.normale()).is_some_and(|a| {
            let i = v.gitter.index(s.ort)[a];
            (i - i.round()).abs() <= 0.02
        })
}

/// Liegen beide Bildrichtungen, und damit auch die Tiefe, entlang der Aufnahme?
pub fn gerade(v: &Volumen, [rechts, unten]: [V3; 2]) -> bool {
    achse(v, rechts).is_some() && achse(v, unten).is_some()
}

/// Abstand der Bildpunkte für `durch`. Entlang der Aufnahme trifft jede Bildpunktmitte des Volumens genau eine Mitte im
/// Schnitt: Ein Raster daneben würde Spitzen verfehlen und den SUV zu niedrig zeigen.
pub fn raster(v: &Volumen, achsen: [V3; 2]) -> [f64; 2] {
    // Der Abstand quer zum Bild zählt nicht: Er machte es nur langsamer
    let quer = achse(v, kreuz(achsen[0], achsen[1]));
    let fein = (0..3).filter(|a| Some(*a) != quer).map(|a| v.gitter.schritt[a]).fold(f64::INFINITY, f64::min);
    achsen.map(|r| match achse(v, r) {
        Some(a) => {
            // Ungerade Teilung: Die mittlere liegt auf der Mitte des Bildpunkts
            let teile = (v.gitter.schritt[a] / fein - 1e-6).ceil().clamp(1.0, 15.0) as usize;
            let teile = if teile * v.masse[a] > FEINSTE { 1 } else { teile | 1 };
            v.gitter.schritt[a] / teile as f64
        }
        None => {
            let mm = (0..3).map(|a| (skalar(v.gitter.achsen[a], r) * v.gitter.schritt[a] * v.masse[a] as f64).abs()).sum::<f64>();
            // Schräg trifft kein Raster die Bildpunktmitten; feiner verfehlt es Spitzen weniger
            if mm / fein * 2.0 <= FEINSTE as f64 / 2.0 { fein / 2.0 } else { fein.max(mm / FEINSTE as f64) }
        }
    })
}

impl Schnitt {
    /// Ganze Ausdehnung des Volumens in dieser Ebene, durch den Ort `durch`
    pub fn durch(v: &Volumen, [rechts, unten]: [V3; 2], durch: V3, punkt: [f64; 2]) -> Self {
        let n = kreuz(rechts, unten);
        let (x, y) = (spanne(v, rechts), spanne(v, unten));
        let zahl = |s: (f64, f64), punkt: f64| (((s.1 - s.0) / punkt - 1e-6).ceil() as usize).max(1);
        let (a, b, c) = (x.0 + punkt[0] / 2.0, y.0 + punkt[1] / 2.0, skalar(durch, n));
        Schnitt {
            ort: std::array::from_fn(|k| rechts[k] * a + unten[k] * b + n[k] * c),
            rechts,
            unten,
            punkt,
            masse: [zahl(x, punkt[0]), zahl(y, punkt[1])],
            dicke: 0.0,
            art: Art::Mittel,
            fassung: 0,
            kubisch: false,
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

/// Like `probe`, but cubic between slices
fn probe_kubisch(v: &Volumen, i: V3) -> f64 {
    // NaN is rejected as well
    if !(0..3).all(|k| i[k] >= -0.5 - 1e-6 && i[k] <= v.masse[k] as f64 - 0.5 + 1e-6) {
        return f64::NAN;
    }
    let [x, y, z] = std::array::from_fn(|k| i[k].clamp(0.0, v.masse[k] as f64 - 1.0));
    let unten = (z as usize).min(v.masse[2].saturating_sub(2));
    crate::zwischenlagen::kubisch(&v.werte, v.masse, [x, y], unten, z - unten as f64)
}

/// Wert an einem Ort im Patienten
pub fn wert(v: &Volumen, faktoren: Option<&[f64]>, ort: V3) -> Option<f64> {
    Some(probe(v, faktoren, v.gitter.index(ort))).filter(|w| w.is_finite())
}

/// Ein einziger Bildpunkt dieses Schnitts, gerechnet aus `v`: Messwerte sollen nie aus einer verbesserten Fassung kommen
pub fn einzelwert(v: &Volumen, faktoren: Option<&[f64]>, s: &Schnitt, x: f64, y: f64) -> Option<f32> {
    let innen = x >= 0.0 && y >= 0.0 && x < s.masse[0] as f64 && y < s.masse[1] as f64;
    let eins = Schnitt { ort: s.ort_von(x, y), masse: [1, 1], fassung: 0, kubisch: false, ..*s };
    innen.then(|| schneide(v, faktoren, &eins, &AtomicBool::new(false))).flatten()?.first().copied().filter(|w| w.is_finite())
}

/// Messwert zu einem Punkt des gezeigten Bildes `werte`; ist es verändert, wird er aus dem Original `v` neu gerechnet
pub fn messwert(v: &Volumen, faktoren: Option<&[f64]>, s: &Schnitt, werte: &[f32], x: usize, y: usize) -> Option<f32> {
    if s.fassung == 0 && !s.kubisch { werte.get(y * s.masse[0] + x).copied() } else { einzelwert(v, faktoren, s, x as f64, y as f64) }
}

/// Abstände von der Ebene in mm, an denen eine dicke Schicht abgetastet wird
fn tiefen(v: &Volumen, s: &Schnitt) -> Vec<f64> {
    let d = s.dicke.max(0.0);
    // Halber kleinster Punktabstand: weiter ließe Punkte aus
    let fein = v.gitter.schritt.iter().fold(f64::INFINITY, |a, b| a.min(*b)) / 2.0;
    if d == 0.0 {
        return vec![0.0];
    }
    if s.art == Art::Mittel {
        let lagen = ((d / fein - 1e-6).ceil() as usize).max(1);
        return (0..lagen).map(|k| ((k as f64 + 0.5) / lagen as f64 - 0.5) * d).collect();
    }
    // Größter und kleinster Wert: Eine dickere Schicht darf nie weniger finden als eine dünnere
    let halb = d / 2.0 + 1e-6;
    let n = s.normale();
    match achse(v, n) {
        // Zwischen zwei Schichten verläuft der Wert gerade, die Grenzwerte liegen also auf Schichten oder an den Enden
        Some(a) => {
            let (schritt, i) = (v.gitter.schritt[a], v.gitter.index(s.ort)[a]);
            let r = skalar(v.gitter.achsen[a], n).signum();
            let (von, bis) = ((i - halb / schritt).ceil() as i64, (i + halb / schritt).floor() as i64);
            let mut t: Vec<f64> = (von..=bis).map(|k| (k as f64 - i) * schritt * r).collect();
            // Auch die Ebene selbst, damit die dicke Schicht nie weniger zeigt als der dünne Schnitt
            t.extend([-d / 2.0, 0.0, d / 2.0]);
            t
        }
        // Festes Raster um die Mitte, damit dickere Schichten alle Stellen der dünneren enthalten
        None => {
            // Teiler von 0,5 mm: So reicht die Abtastung bei ganzen mm genau bis an beide Seiten
            let fein = 0.5 / (0.5 / fein - 1e-6).ceil().max(1.0);
            let m = (halb / fein) as i64;
            (-m..=m).map(|k| k as f64 * fein).collect()
        }
    }
}

/// Rechnet den Schnitt; NaN, wo es keinen Wert gibt. None nach Abbruch.
pub fn schneide(v: &Volumen, faktoren: Option<&[f64]>, s: &Schnitt, abbruch: &AtomicBool) -> Option<Vec<f32>> {
    // Cubic knows no factor per slice; only CT gets here
    debug_assert!(!s.kubisch || faktoren.is_none());
    let s = &Schnitt { kubisch: s.kubisch && faktoren.is_none(), ..*s };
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
    let tiefen = tiefen(v, s);
    let punkt = |x: usize, y: usize| -> f32 {
        let i: V3 = std::array::from_fn(|k| null[k] + dx[k] * x as f64 + dy[k] * y as f64);
        let (mut summe, mut zahl, mut grenze) = (0.0, 0u32, f64::NAN);
        for t in &tiefen {
            let p = std::array::from_fn(|k| i[k] + dn[k] * t);
            let w = if s.kubisch { probe_kubisch(v, p) } else { probe(v, faktoren, p) };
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

    #[test]
    fn einzelwert_ist_der_bildpunkt_des_ganzen_schnitts() {
        let v = volumen([14, 12, 9], axial(), |p| (p[0] * 1.3).sin() * 300.0 + p[1] * p[2]);
        let mitte = v.gitter.ort(v.masse.map(|n| (n / 2) as f64));
        // Wie beim PET: eigener Faktor je Schicht
        let je: Vec<f64> = (0..9).map(|z| 0.5 + 0.1 * z as f64).collect();
        for (e, dicke, faktoren) in [(Ebene::Axial, 0.0, None), (Ebene::Koronar, 5.0, None), (Ebene::Sagittal, 3.0, None), (Ebene::Koronar, 0.0, Some(&je[..])), (Ebene::Sagittal, 3.0, Some(&je[..]))] {
            let s = Schnitt { dicke, fassung: 4, ..Schnitt::durch(&v, e.achsen(), mitte, raster(&v, e.achsen())) };
            let alle = schneide(&v, faktoren, &s, &AtomicBool::new(false)).unwrap();
            for (n, w) in alle.iter().enumerate().step_by(7) {
                let eins = einzelwert(&v, faktoren, &s, (n % s.masse[0]) as f64, (n / s.masse[0]) as f64);
                assert!(eins.map_or(!w.is_finite(), |x| (x - w).abs() < 0.01), "{e:?} {n}: {eins:?} {w}");
            }
            assert_eq!(einzelwert(&v, None, &s, -1.0, 0.0), None);
            // Das veränderte Bild zeigt überall 999: Der Messwert darf davon nichts wissen
            let falsch = vec![999f32; alle.len()];
            let n = (0..alle.len()).find(|n| alle[*n].is_finite()).unwrap();
            let w = messwert(&v, faktoren, &s, &falsch, n % s.masse[0], n / s.masse[0]).unwrap();
            assert!((w - alle[n]).abs() < 0.01, "{w} statt {}", alle[n]);
            assert_eq!(messwert(&v, faktoren, &Schnitt { fassung: 0, ..s }, &falsch, n % s.masse[0], n / s.masse[0]), Some(999.0));
        }
    }
    use crate::volumen::Gitter;

    #[test]
    fn kubisch_nur_im_bild_nie_im_messwert() {
        // A bright slice next to dark ones, 4 mm apart: 0 0 160 0 0 HU. By hand halfway above it: linear 80, Keys 9/16 · 160 = 90
        let v = volumen([8, 8, 5], axial(), |p| if (p[2] - 108.0).abs() < 1.0 { 160.0 } else { 0.0 });
        let e = Ebene::Koronar;
        let s = Schnitt { kubisch: true, ..Schnitt::durch(&v, e.achsen(), v.gitter.ort([4.0, 4.0, 2.0]), [1.0, 1.0]) };
        let bild = schnitt(&v, None, &s);
        for (z, soll, linear) in [(110.0, 90.0, 80.0), (106.0, 90.0, 80.0), (108.0, 160.0, 160.0), (104.0, 0.0, 0.0)] {
            // Column 3; rows run towards the feet
            let ([x, y], _) = s.punkt_von([-17.0, s.ort[1], z]);
            let n = y.round() as usize * s.masse[0] + x.round() as usize;
            let p = s.ort_von(x.round(), y.round());
            // The grid need not hit the height exactly, so ask for the exact place
            let genau = Schnitt { ort: [p[0], p[1], z], masse: [1, 1], ..s };
            assert!((schnitt(&v, None, &genau)[0] - soll).abs() < 1e-3, "{z}");
            assert!((einzelwert(&v, None, &genau, 0.0, 0.0).unwrap() - linear).abs() < 1e-3, "{z}");
            // Never take the value from the altered image
            let w = messwert(&v, None, &s, &bild, n % s.masse[0], n / s.masse[0]).unwrap();
            assert_eq!(Some(w), einzelwert(&v, None, &s, (n % s.masse[0]) as f64, (n / s.masse[0]) as f64));
        }
        // Same places without a value, and nowhere beyond the original range
        let gerade = schnitt(&v, None, &Schnitt { kubisch: false, ..s });
        assert!(bild.iter().zip(&gerade).all(|(a, b)| a.is_nan() == b.is_nan() && !(*a < 0.0 || *a > 160.0)));
        assert!(bild.iter().zip(&gerade).any(|(a, b)| (a - b).abs() > 1.0));
        // Oblique and thick: still finite, still within range
        let r = 0.5f64.sqrt();
        for (dicke, art) in [(0.0, Art::Mittel), (6.0, Art::Mittel), (6.0, Art::Max)] {
            let s = Schnitt { dicke, art, kubisch: true, ..Schnitt::durch(&v, [[1.0, 0.0, 0.0], [0.0, r, -r]], v.gitter.ort([4.0, 4.0, 2.0]), [0.7; 2]) };
            assert!(schnitt(&v, None, &s).iter().all(|w| w.is_nan() || (0.0..=160.0).contains(w)));
        }
    }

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
        Volumen { masse, werte, einheit: "HU".into(), gitter, bezug: "1".into(), bilder: (0..masse[2]).collect(), suv: None, hinweise: Vec::new(), tier: false, koerper: None, fassungen: Default::default() }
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
                    let s = Schnitt { dicke, art, ..Schnitt::durch(&v, achsen, mitte, [0.7; 2]) };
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
                let s = Schnitt::durch(&v, e.achsen(), ziel, [0.5; 2]);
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
        // Rampe quer zur Schicht: ±4 mm
        let v = volumen([40, 40, 20], axial(), |p| p[1]);
        let mitte = v.gitter.ort([20.0, 20.0, 10.0]);
        let wert = |dicke, art| {
            let s = Schnitt { dicke, art, ..Schnitt::durch(&v, Ebene::Koronar.achsen(), mitte, [1.0; 2]) };
            schnitt(&v, None, &s)[s.masse[0] * (s.masse[1] / 2) + 20] as f64
        };
        assert!((wert(8.0, Art::Mittel) - mitte[1]).abs() < 1e-4);
        assert!((wert(8.0, Art::Max) - (mitte[1] + 4.0)).abs() < 1e-4);
        assert!((wert(8.0, Art::Min) - (mitte[1] - 4.0)).abs() < 1e-4);
    }

    #[test]
    fn einzelner_heisser_punkt_bleibt_voll() {
        // PET-Raster, das nicht aufgeht; ein Bildpunkt mit 10 in Umgebung 1
        for schritt in [[4.0, 4.0, 3.0], [4.07, 4.07, 3.0], [2.0, 2.0, 5.0], [4.0, 4.0, 4.0]] {
            let g = Gitter { schritt, ..axial() };
            let ziel = g.ort([20.0, 18.0, 9.0]);
            let v = volumen([40, 40, 20], g, |p| if (0..3).all(|k| (p[k] - ziel[k]).abs() < 0.01) { 10.0 } else { 1.0 });
            for e in [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal] {
                for (dicke, art) in [(0.0, Art::Mittel), (3.0, Art::Max), (10.0, Art::Max), (20.0, Art::Max), (41.0, Art::Max), (80.0, Art::Max)] {
                    let s = Schnitt { dicke, art, ..Schnitt::durch(&v, e.achsen(), ziel, raster(&v, e.achsen())) };
                    let bild = schnitt(&v, None, &s);
                    let ([x, y], _) = s.punkt_von(ziel);
                    assert!((x - x.round()).abs() < 1e-6 && (y - y.round()).abs() < 1e-6, "{schritt:?} {e:?} {x} {y}");
                    let w = bild[y.round() as usize * s.masse[0] + x.round() as usize];
                    assert!((w - 10.0).abs() < 1e-4, "{schritt:?} {e:?} {dicke}: {w}");
                }
            }
        }
    }

    /// Um x gekippt
    fn gekippt(grad: f64, schritt: V3) -> Gitter {
        let (s, c) = grad.to_radians().sin_cos();
        Gitter { schritt, achsen: [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]], ..axial() }
    }

    #[test]
    fn fast_gerade_gilt_nur_ohne_merklichen_verlust() {
        for grad in [0.0, 0.0001, 0.001, 0.005, 0.0255] {
            let g = gekippt(grad, [1.0; 3]);
            let ziel = g.ort([100.0, 190.0, 20.0]);
            let v = volumen([200, 200, 40], g, |p| if (0..3).all(|k| (p[k] - ziel[k]).abs() < 0.01) { 10.0 } else { 0.0 });
            let e = Ebene::Axial.achsen();
            let hoch = |dicke| {
                let s = Schnitt { dicke, art: Art::Max, ..Schnitt::durch(&v, e, ziel, raster(&v, e)) };
                schnitt(&v, None, &s).into_iter().filter(|w| w.is_finite()).fold(0.0, f32::max)
            };
            let (duenn, dick) = (hoch(0.0), hoch(20.0));
            assert!(dick >= duenn - 1e-5, "{grad}: {duenn} {dick}");
            assert_eq!(gerade(&v, e), grad < 0.002, "{grad}");
            if gerade(&v, e) {
                assert!(duenn > 9.7, "{grad}: {duenn}");
            }
        }
    }

    #[test]
    fn schraege_mip_reicht_bis_an_beide_seiten() {
        let v = volumen([40, 40, 20], gekippt(30.0, [4.0; 3]), |_| 1.0);
        let mitte = v.gitter.ort([20.0, 20.0, 10.0]);
        for dicke in [3.0, 5.0, 10.0, 20.0, 80.0] {
            let s = Schnitt { dicke, art: Art::Max, ..Schnitt::durch(&v, Ebene::Axial.achsen(), mitte, [4.0; 2]) };
            let t = tiefen(&v, &s);
            assert!((t[0] + dicke / 2.0).abs() < 1e-9 && (t[t.len() - 1] - dicke / 2.0).abs() < 1e-9, "{dicke}: {t:?}");
        }
    }

    #[test]
    fn feine_schichten_verfeinern_das_axiale_bild_nicht() {
        let v = volumen([64, 64, 30], Gitter { schritt: [0.7, 0.7, 0.5], ..axial() }, |_| 1.0);
        let e = Ebene::Axial.achsen();
        assert_eq!(Schnitt::durch(&v, e, [0.0; 3], raster(&v, e)).masse, [64, 64]);
    }

    #[test]
    fn kreuz_erreicht_den_rand_der_gedrehten_aufnahme() {
        let v = volumen([40, 40, 20], gedreht(), |_| 1.0);
        for k in 0..3 {
            let achse = std::array::from_fn(|j| if j == k { 1.0 } else { 0.0 });
            let (a, b) = spanne(&v, achse);
            let e = [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal].map(Ebene::achsen);
            let start = kreuzpunkt(&v, v.gitter.ort([20.0, 20.0, 10.0]), &e);
            for (weit, ziel) in [(-1e4, a), (1e4, b)] {
                let mut p = start;
                p[k] += weit;
                let q = kreuzpunkt(&v, p, &e);
                assert!((0..3).all(|j| (q[j] - if j == k { ziel } else { start[j] }).abs() < 1e-9), "{k} {q:?}");
            }
        }
    }

    #[test]
    fn ebenen_drehen() {
        let mut e = [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal].map(Ebene::achsen);
        // Im axialen Bild 30° im Uhrzeigersinn: rechts im Bild (Patient links) wandert nach unten (hinten)
        drehe_andere(&mut e, 0, 30f64.to_radians());
        let (s, c) = (0.5, 0.75f64.sqrt());
        let nah = |a: V3, b: V3| assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-12), "{a:?} {b:?}");
        nah(e[0][0], [1.0, 0.0, 0.0]);
        nah(e[1][0], [c, s, 0.0]);
        nah(e[1][1], [0.0, 0.0, -1.0]);
        nah(e[2][0], [-s, c, 0.0]);
        let (name, grad, umgekehrt) = Ebene::naechste(e[1]);
        assert!(name == Ebene::Koronar && (grad - 30.0).abs() < 1e-9 && !umgekehrt);
        let mut hinten = [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal].map(Ebene::achsen);
        drehe_andere(&mut hinten, 0, 170f64.to_radians());
        let (name, grad, umgekehrt) = Ebene::naechste(hinten[1]);
        assert!(name == Ebene::Koronar && (grad - 10.0).abs() < 1e-9 && umgekehrt);
        assert!(!Ebene::naechste(hinten[0]).2 && Ebene::naechste(hinten[2]).2);
        // Viele kleine Drehungen: alles bleibt senkrecht, der Drehsinn der Bilder erhalten
        for k in 0..5000 {
            drehe_andere(&mut e, k % 3, 0.013 * (k % 7) as f64);
        }
        let n = e.map(|a| kreuz(a[0], a[1]));
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            assert!(skalar(n[a], n[b]).abs() < 1e-9);
        }
        for a in e {
            assert!(skalar(a[0], a[1]).abs() < 1e-12 && (skalar(a[0], a[0]) - 1.0).abs() < 1e-12);
        }
        // Reihenfolge der Normalen: gespiegelt würde das Vorzeichen wechseln
        let anfang = [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal].map(|e| kreuz(e.achsen()[0], e.achsen()[1]));
        let spat = |n: [V3; 3]| skalar(kreuz(n[0], n[1]), n[2]);
        assert!((spat(n) - spat(anfang)).abs() < 1e-9);
    }

    #[test]
    fn schraege_ebene_trifft_beide_ziele() {
        // Linearer Verlauf: Auch schräg stimmt jeder Wert mit seinem Ort überein
        let v = volumen([40, 40, 20], axial(), |p| 3.0 * p[0] - 2.0 * p[1] + 0.5 * p[2]);
        let mut e = [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal].map(Ebene::achsen);
        drehe_andere(&mut e, 1, -0.4);
        drehe_andere(&mut e, 2, 0.3);
        let mitte = v.gitter.ort([20.0, 20.0, 10.0]);
        for a in e {
            let s = Schnitt::durch(&v, a, kreuzpunkt(&v, mitte, &e), raster(&v, a));
            assert!(!echt(&v, &s) && s.punkt_von(mitte).1.abs() < 1e-9);
            let b = schnitt(&v, None, &s);
            let mut da = 0;
            for y in 0..s.masse[1] {
                for x in 0..s.masse[0] {
                    let p = s.ort_von(x as f64, y as f64);
                    let i = v.gitter.index(p);
                    // Der äußere halbe Bildpunkt wiederholt den Randwert
                    if (0..3).all(|k| i[k] >= 0.0 && i[k] <= v.masse[k] as f64 - 1.0) {
                        let soll = 3.0 * p[0] - 2.0 * p[1] + 0.5 * p[2];
                        assert!((b[y * s.masse[0] + x] as f64 - soll).abs() < 1e-2);
                        da += 1;
                    }
                }
            }
            assert!(da > 300, "{da}");
        }
    }

    #[test]
    fn dickere_mip_findet_nie_weniger() {
        // Schmaler Herd neben der Ebene, auch in einem gedrehten Volumen
        for g in [axial(), gedreht()] {
            let m = g.ort([20.3, 19.6, 9.4]);
            let v = volumen([40, 40, 20], g, |p| (-(0..3).map(|k| (p[k] - m[k]).powi(2)).sum::<f64>() / 18.0).exp());
            for e in [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal] {
                let mitte = v.gitter.ort([17.0, 16.0, 8.0]);
                let mut vor: Option<Vec<f32>> = None;
                for d in 1..30 {
                    let s = Schnitt { dicke: d as f64, art: Art::Max, ..Schnitt::durch(&v, e.achsen(), mitte, raster(&v, e.achsen())) };
                    let b = schnitt(&v, None, &s);
                    if let Some(a) = &vor {
                        assert!(a.iter().zip(&b).all(|(a, b)| a.is_nan() || *b >= a - 1e-6), "{e:?} {d}");
                    }
                    vor = Some(b);
                }
            }
        }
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
        let s = Schnitt::durch(&v, Ebene::Koronar.achsen(), v.gitter.ort([0.0, 1.0, 0.0]), [1.0; 2]);
        assert_eq!(s.masse, [4, 16]);
        assert!(schneide(&v, None, &s, &AtomicBool::new(true)).is_none());
    }
}
