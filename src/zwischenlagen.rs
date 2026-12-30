//! Bild zwischen zwei dicken CT-Schichten, nur für die Anzeige koronarer, sagittaler und schräger Schnitte. Prototyp, noch
//! ohne Anschluss an die Oberfläche. Zwei Stufen:
//!
//! 1. `kubisch`: aus vier Schichten übereinander, nie über die beiden Nachbarwerte hinaus.
//! 2. `suche` und `Zwischenlagen::wert`: zusätzlich entlang der Strukturen. Zu jedem Punkt in der Mitte zwischen zwei Schichten
//!    wird der Versatz gesucht, bei dem beide zueinander passen; schräge Kanten werden so glatt statt stufig. Grundgedanke:
//!    Penney u. a., Registration-based interpolation, IEEE TMI 2004;23(7):922–926. Eigene Umsetzung ohne fremden Code, mit
//!    Blockvergleich statt B-Splines.
//!
//! Zugesichert und getestet:
//! - Auf den Schichten der Aufnahme bleibt jeder Wert, wie er ist.
//! - Jeder Wert dazwischen liegt zwischen Werten der beiden Nachbarschichten. Hellere oder dunklere können nicht entstehen.
//! - Der Versatz ändert sich so langsam (`STEIL`), dass die Zuordnung umkehrbar ist: Sie lässt keinen Punkt einer Schicht aus.
//!
//! Was in der Nachbarschicht kein Gegenstück hat, wird samt Umgebung ohne Versatz gemischt (`ohne_gegenstueck`).
//!
//! Nicht möglich: was in der Schichtdicke schon gemittelt ist, wieder zu trennen. Gefahr von Stufe 2: Zwei verschiedene
//! Herde in benachbarten Schichten können wie ein schräger Strang aussehen, und Herde unter etwa 5 mm können schwächer
//! erscheinen als beim geraden Mischen (Messung: `examples/zwischenlagen.rs`). Messwerte kommen immer aus dem Original.
use crate::geometrie::V3;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Größte Änderung des halben Versatzes je Rasterschritt, für jede Richtung und jeden Anteil. Alle vier Ableitungen
/// zusammen bleiben damit unter 1/2, und die Zuordnung ist auf jeder Höhe zwischen den Schichten umkehrbar.
const STEIL: f32 = 0.25;
/// Dieser und die folgenden Werte sind am künstlichen Phantom in `examples/zwischenlagen.rs` abgestimmt.
/// Größere Unterschiede in HU zählen nicht mehr: Knochen und Luft würden sonst alles bestimmen
const HOECHSTENS: f32 = 300.0;
/// Was ein Versatz mindestens an Übereinstimmung bringen muss, in HU je mm. Ohne klaren Gewinn bleibt es beim geraden Mischen
const PREIS: f32 = 4.0;
/// Unterschied in HU, ab dem ein Paar als nicht zusammengehörig gilt, wenn der Versatz ihn nicht wenigstens auf den Teil `REST` senkt
const UNERKLAERT: f32 = 8.0;
const REST: f32 = 0.5;
/// So viele Rasterpunkte ringsum wird dann auch gerade gemischt
const SAUM: usize = 2;
/// Umgebung für den Vergleich in Rasterpunkten nach jeder Seite
const FLECK: usize = 2;

/// Halber Versatz zwischen je zwei Schichten, auf einem groben Raster
pub struct Zwischenlagen {
    masse: [usize; 3],
    /// Bildpunkte je Rasterschritt
    grob: usize,
    raster: [usize; 2],
    /// In Bildpunkten: Zum Punkt m der Mitte gehören m − Versatz in der unteren und m + Versatz in der oberen Schicht.
    /// Als Drittes der Anteil des geraden Mischens
    versatz: Vec<[f32; 3]>,
}

/// Warum sich ein Volumen nicht eignet. Geprüft ist das Verfahren mit Abständen von 3 und 5 mm
pub fn geeignet(einheit: &str, masse: [usize; 3], schritt: V3) -> Result<(), &'static str> {
    if einheit != "HU" {
        return Err("Zwischenbilder gibt es nur für CT in HU");
    }
    if masse[2] < 2 || masse[0] < 16 || masse[1] < 16 {
        return Err("Zu wenige Schichten oder Bildpunkte für Zwischenbilder");
    }
    if !schritt.iter().all(|s| s.is_finite() && *s > 0.0) || (schritt[0] / schritt[1] - 1.0).abs() > 0.01 {
        return Err("Für Zwischenbilder müssen die Bildpunkte quadratisch sein");
    }
    if schritt[2] > 5.5 {
        return Err("Über 5 mm Schichtabstand sind Zwischenbilder nicht geprüft");
    }
    if schritt[2] < 2.0 || schritt[2] < 1.5 * schritt[0] {
        return Err("Die Schichten liegen schon dicht genug");
    }
    Ok(())
}

/// Sucht den Versatz zwischen allen Schichten. Eignung vorher mit `geeignet` prüfen. None nach Abbruch.
/// `fortschritt` bekommt (fertig, gesamt) und läuft in Arbeitsfäden.
pub fn suche(masse: [usize; 3], schritt: V3, werte: &[f32], abbruch: &AtomicBool, fortschritt: impl Fn(usize, usize) + Sync) -> Option<Zwischenlagen> {
    let [b, h, n] = masse;
    assert!(b > 0 && h > 0 && werte.len() == b * h * n);
    // Bildpunkte bis 1,3 mm paarweise zusammengefasst: ein Viertel der Arbeit und weniger Rauschen
    let grob = if schritt[0] < 1.3 { 2 } else { 1 };
    let raster = [b.div_ceil(grob), h.div_ceil(grob)];
    let je = raster[0] * raster[1];
    let mut versatz = vec![[0f32; 3]; je * n.saturating_sub(1)];
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let fertig = AtomicUsize::new(0);
    let offen = std::sync::Mutex::new(versatz.chunks_mut(je).enumerate());
    let bild = |z: usize| verkleinert(&werte[z * b * h..(z + 1) * b * h], [b, h], grob);
    std::thread::scope(|s| {
        for _ in 0..faeden {
            s.spawn(|| {
                while !abbruch.load(Ordering::Relaxed) {
                    let Some((z, ziel)) = offen.lock().unwrap_or_else(|e| e.into_inner()).next() else { break };
                    paar(raster, schritt[0] * grob as f64, schritt[2], &bild(z), &bild(z + 1), ziel);
                    ziel.iter_mut().for_each(|v| *v = [v[0] * grob as f32, v[1] * grob as f32, v[2]]);
                    fortschritt(fertig.fetch_add(1, Ordering::Relaxed) + 1, n - 1);
                }
            });
        }
    });
    (!abbruch.load(Ordering::Relaxed)).then_some(Zwischenlagen { masse, grob, raster, versatz })
}

/// Mittel je `grob` × `grob` Punkte, danach leicht geglättet. Fehlende Werte gelten als Luft
fn verkleinert(bild: &[f32], [b, h]: [usize; 2], grob: usize) -> Vec<f32> {
    let (rb, rh) = (b.div_ceil(grob), h.div_ceil(grob));
    let mut klein = Vec::with_capacity(rb * rh);
    for y in 0..rh {
        for x in 0..rb {
            let mut summe = 0.0;
            for (j, i) in (0..grob).flat_map(|j| (0..grob).map(move |i| (j, i))) {
                let w = bild[(y * grob + j).min(h - 1) * b + (x * grob + i).min(b - 1)];
                summe += if w.is_finite() { w } else { -1000.0 };
            }
            klein.push(summe / (grob * grob) as f32);
        }
    }
    let glatt = |ein: &[f32], dx: usize, dy: usize| -> Vec<f32> {
        (0..rb * rh)
            .map(|i| {
                let (x, y) = (i % rb, i / rb);
                let davor = ein[y.saturating_sub(dy) * rb + x.saturating_sub(dx)];
                (davor + 2.0 * ein[i] + ein[(y + dy).min(rh - 1) * rb + (x + dx).min(rb - 1)]) / 4.0
            })
            .collect()
    };
    glatt(&glatt(&klein, 1, 0), 0, 1)
}

/// Mittel über ±r Punkte in beide Richtungen; am Rand zählt der letzte Punkt mehrfach
fn kasten(bild: &mut [f32], [b, h]: [usize; 2], r: usize, zeile: &mut Vec<f32>) {
    let teil = 1.0 / (2 * r + 1) as f32;
    let mut lauf = |n: usize, anfang: usize, schritt: usize| {
        zeile.clear();
        zeile.extend((0..n).map(|i| bild[anfang + i * schritt]));
        let an = |i: isize| zeile[i.clamp(0, n as isize - 1) as usize];
        // f64, damit sich beim Weiterschieben keine Rundungsreste sammeln
        let mut summe: f64 = (-(r as isize)..=r as isize).map(|i| an(i) as f64).sum();
        for i in 0..n {
            bild[anfang + i * schritt] = summe as f32 * teil;
            summe += (an((i + r + 1) as isize) - an(i as isize - r as isize)) as f64;
        }
    };
    (0..h).for_each(|y| lauf(b, y * b, 1));
    (0..b).for_each(|x| lauf(h, x, b));
}

/// Halber Versatz in Rasterschritten zwischen zwei Schichten
fn paar(raster: [usize; 2], mm: f64, abstand: f64, unten: &[f32], oben: &[f32], ziel: &mut [[f32; 3]]) {
    let [b, h] = raster;
    // Bis zum anderthalbfachen Schichtabstand, also Flächen bis 56 Grad gegen die Achse des Patienten
    let weit = 1.5 * abstand / mm;
    // Halbe Rasterschritte für den halben Versatz, also ganze für den ganzen
    let r = weit.floor() as isize;
    let wahl: Vec<[isize; 2]> = (-r..=r).flat_map(|y| (-r..=r).map(move |x| [x, y])).filter(|[x, y]| ((x * x + y * y) as f64) <= weit * weit).collect();
    let null = wahl.iter().position(|w| *w == [0, 0]).unwrap_or(0);
    // Zwischen zwei Rasterpunkten das Mittel. Index in halben Schritten, am Rand festgehalten
    let probe = |bild: &[f32], x: isize, y: isize| {
        let (x, y) = (x.clamp(0, 2 * (b as isize - 1)) as usize, y.clamp(0, 2 * (h as isize - 1)) as usize);
        let (l, o, re, u) = (x / 2, y / 2 * b, x.div_ceil(2), y.div_ceil(2) * b);
        (bild[o + l] + bild[o + re] + bild[u + l] + bild[u + re]) / 4.0
    };
    let mut zeile = Vec::new();
    let kosten: Vec<Vec<f32>> = wahl
        .iter()
        .map(|&[vx, vy]| {
            let mut k = Vec::with_capacity(b * h);
            for y in 0..h as isize {
                for x in 0..b as isize {
                    k.push((probe(oben, 2 * x + vx, 2 * y + vy) - probe(unten, 2 * x - vx, 2 * y - vy)).abs().min(HOECHSTENS));
                }
            }
            kasten(&mut k, raster, FLECK, &mut zeile);
            let preis = PREIS * ((vx * vx + vy * vy) as f64).sqrt() as f32 * mm as f32;
            k.iter_mut().for_each(|k| *k += preis);
            k
        })
        .collect();
    // Erst jeder Punkt für sich, dann zunehmend im Einklang mit der Umgebung. Dort zählt, wer viel gewonnen hat
    let mut mittel: Option<[Vec<f32>; 2]> = None;
    for zwang in [0.0, 2.0, 6.0, 15.0] {
        let mut feld = [vec![0f32; b * h], vec![0f32; b * h]];
        let mut gewicht = vec![0f32; b * h];
        for i in 0..b * h {
            let m = mittel.as_ref().map(|m| [m[0][i], m[1][i]]);
            let (mut best, mut wert) = (null, f32::INFINITY);
            for (k, w) in wahl.iter().enumerate() {
                let fern = m.map_or(0.0, |m| (w[0] as f32 - m[0]).powi(2) + (w[1] as f32 - m[1]).powi(2));
                let e = kosten[k][i] + zwang * fern;
                if e < wert {
                    (best, wert) = (k, e);
                }
            }
            let g = (kosten[null][i] - kosten[best][i]).max(0.0) + 0.5;
            gewicht[i] = g;
            feld[0][i] = wahl[best][0] as f32 * g;
            feld[1][i] = wahl[best][1] as f32 * g;
        }
        for f in feld.iter_mut().chain([&mut gewicht]) {
            kasten(f, raster, FLECK, &mut zeile);
            kasten(f, raster, FLECK, &mut zeile);
        }
        feld.iter_mut().for_each(|f| f.iter_mut().zip(&gewicht).for_each(|(f, g)| *f /= g));
        mittel = Some(feld);
    }
    let Some(mut feld) = mittel else { return };
    for f in &mut feld {
        // Von halben in ganze Rasterschritte
        f.iter_mut().for_each(|x| *x /= 2.0);
        begrenze(f, raster);
    }
    let gerade = ohne_gegenstueck(raster, unten, oben, &feld, &mut zeile);
    for (i, z) in ziel.iter_mut().enumerate() {
        *z = [feld[0][i], feld[1][i], gerade[i]];
    }
}

/// Anteil des Mischens ohne Versatz. Was nur in einer der beiden Schichten vorkommt, etwa ein kleiner Herd, hat kein Gegenstück;
/// der Vergleich ringsum weicht ihm aus, und er erschiene zusammengedrückt oder verschoben. Dort und auf seinem ganzen Weg
/// zählt deshalb nur das gerade Mischen
fn ohne_gegenstueck(raster: [usize; 2], unten: &[f32], oben: &[f32], feld: &[Vec<f32>; 2], zeile: &mut Vec<f32>) -> Vec<f32> {
    let [b, h] = raster;
    let mut gerade = vec![0f32; b * h];
    let platz = |x: f32, y: f32| y.round().clamp(0.0, (h - 1) as f32) as usize * b + x.round().clamp(0.0, (b - 1) as f32) as usize;
    for i in 0..b * h {
        let v = [feld[0][i], feld[1][i]];
        if v[0].abs().max(v[1].abs()) < 0.1 {
            continue;
        }
        let (x, y) = ((i % b) as f32, (i / b) as f32);
        let (u, o) = (platz(x - v[0], y - v[1]), platz(x + v[0], y + v[1]));
        // Von beiden Seiten: der ähnlichste Wert am Ziel, einen Rasterpunkt Spielraum
        let fremd = |hier: &[f32], p: usize, dort: &[f32], q: usize| {
            let nah = (0..9).map(|k| ((q / b + k / 3).saturating_sub(1).min(h - 1)) * b + (q % b + k % 3).saturating_sub(1).min(b - 1));
            let (tief, hoch) = nah.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, c), q| (a.min(dort[q]), c.max(dort[q])));
            let rest = (tief - hier[p]).max(hier[p] - hoch).max(0.0);
            rest > UNERKLAERT.max(REST * (hier[p] - dort[p]).abs())
        };
        if fremd(unten, u, oben, o) || fremd(oben, o, unten, u) {
            for s in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                gerade[platz(x + s * v[0], y + s * v[1])] = 1.0;
            }
        }
    }
    // Umgebung dazu, mit weichem Übergang
    kasten(&mut gerade, raster, SAUM, zeile);
    // Ohne nennenswerten Versatz auch gerade: Dort gelingt es aus vier Schichten besser als aus zweien
    gerade.iter_mut().enumerate().for_each(|(i, g)| *g = if *g > 1e-3 || feld[0][i].abs().max(feld[1][i].abs()) < 0.25 { 1.0 } else { 0.0 });
    kasten(&mut gerade, raster, 1, zeile);
    gerade
}

/// Verkleinert Beträge, bis sich benachbarte Punkte höchstens um `STEIL` unterscheiden
fn begrenze(feld: &mut [f32], [b, h]: [usize; 2]) {
    let mut teile = [1.0, -1.0].map(|s| feld.iter().map(|x| (x * s).max(0.0)).collect::<Vec<f32>>());
    for t in &mut teile {
        // Zwei Durchgänge reichen: kürzeste Wege in Schritten nach rechts, links, unten, oben
        for i in 0..b * h {
            if i % b > 0 {
                t[i] = t[i].min(t[i - 1] + STEIL);
            }
            if i >= b {
                t[i] = t[i].min(t[i - b] + STEIL);
            }
        }
        for i in (0..b * h).rev() {
            if i % b + 1 < b {
                t[i] = t[i].min(t[i + 1] + STEIL);
            }
            if i + b < b * h {
                t[i] = t[i].min(t[i + b] + STEIL);
            }
        }
    }
    feld.iter_mut().enumerate().for_each(|(i, f)| *f = teile[0][i] - teile[1][i]);
}

impl Zwischenlagen {
    /// Halber Versatz und Anteil des geraden Mischens an einem Ort der Mitte zwischen Schicht z und z + 1
    fn versatz(&self, z: usize, x: f64, y: f64) -> [f64; 3] {
        let [b, h] = self.raster;
        let lage = |p: f64, n: usize| {
            // Ein Rasterpunkt liegt in der Mitte seiner Bildpunkte
            let g = ((p + 0.5) / self.grob as f64 - 0.5).clamp(0.0, (n - 1) as f64);
            let u = g as usize;
            (u, (u + 1).min(n - 1), g - u as f64)
        };
        let ((l, r, fx), (o, u, fy)) = (lage(x, b), lage(y, h));
        let f = &self.versatz[z * b * h..(z + 1) * b * h];
        std::array::from_fn(|k| {
            let zeile = |y: usize| f[y * b + l][k] as f64 * (1.0 - fx) + f[y * b + r][k] as f64 * fx;
            zeile(o) * (1.0 - fy) + zeile(u) * fy
        })
    }

    /// Stellen in der unteren und oberen Schicht, die zu diesem Ort gehören, Anteil der oberen und Anteil des geraden Mischens
    fn stellen(&self, i: V3) -> (usize, [[f64; 2]; 2], f64, f64) {
        let z = (i[2] as usize).min(self.masse[2] - 2);
        let t = i[2] - z as f64;
        // Der Weg ist gerade und geht durch m in der Mitte. Konvergiert, weil sich der Versatz nur langsam ändert
        let mut v = [0.0; 3];
        // Der Fehler halbiert sich mindestens je Schritt; meist reichen zwei oder drei
        for _ in 0..16 {
            let neu = self.versatz(z, i[0] + (1.0 - 2.0 * t) * v[0], i[1] + (1.0 - 2.0 * t) * v[1]);
            let rest = (neu[0] - v[0]).abs().max((neu[1] - v[1]).abs());
            v = neu;
            if rest < 1e-3 {
                break;
            }
        }
        let s = |f: f64| [i[0] + f * v[0], i[1] + f * v[1]];
        (z, [s(-2.0 * t), s(2.0 * (1.0 - t))], t, self.versatz(z, i[0], i[1])[2])
    }

    /// Wert an einem Index des Volumens; NaN außerhalb und neben fehlenden Werten. `werte` sind die, aus denen gesucht wurde,
    /// oder eine andere Fassung mit denselben Maßen
    pub fn wert(&self, werte: &[f32], i: V3) -> f64 {
        let [b, h, n] = self.masse;
        // So auch bei NaN abgelehnt; der halbe Bildpunkt am Rand gehört noch dazu
        if !(0..3).all(|k| i[k] >= -0.5 - 1e-6 && i[k] <= self.masse[k] as f64 - 0.5 + 1e-6) || werte.len() != b * h * n {
            return f64::NAN;
        }
        let i: V3 = std::array::from_fn(|k| i[k].clamp(0.0, self.masse[k] as f64 - 1.0));
        let (z, orte, t, gerade) = self.stellen(i);
        let mut summe = 0.0;
        for (k, (ort, g)) in orte.into_iter().zip([1.0 - t, t]).enumerate() {
            // Rechenreste sollen keinen Nachbarn hereinziehen, auch keinen fehlenden Wert
            if g > 1e-6 {
                let bild = &werte[(z + k) * b * h..(z + k + 1) * b * h];
                if gerade < 1.0 - 1e-6 {
                    summe += g * (1.0 - gerade) * flaeche(bild, [b, h], ort);
                }
            }
        }
        if gerade > 1e-6 { summe + gerade * kubisch(werte, self.masse, [i[0], i[1]], z, t) } else { summe }
    }
}

/// Ohne Versatz zwischen Schicht z und z + 1, auf dem Anteil t. Kubisch aus vier Schichten nach Keys, IEEE Trans ASSP
/// 1981;29(6):1153–1160, mit a = −1/2, aber nie über die beiden Nachbarwerte hinaus: Ein Überschwingen wäre ein Wert, den es
/// nicht gibt. Am Ende der Aufnahme und neben fehlenden Werten gerade gemischt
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

/// Zwischen vier Bildpunkten einer Schicht gerechnet, am Rand festgehalten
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

    const B: usize = 64;
    const H: usize = 48;
    const MM: V3 = [0.8, 0.8, 5.0];

    fn rechne(masse: [usize; 3], werte: &[f32]) -> Zwischenlagen {
        suche(masse, MM, werte, &AtomicBool::new(false), |_, _| ()).unwrap()
    }
    /// Schichten aus einer Formel in Bildpunkten
    fn volumen(n: usize, f: impl Fn(f64, f64, usize) -> f64) -> Vec<f32> {
        (0..n * B * H).map(|i| f((i % B) as f64, (i / B % H) as f64, i / (B * H)) as f32).collect()
    }
    /// Unregelmäßige, aber feste Werte ohne Zusammenhang zwischen den Schichten: der ungünstigste Fall
    fn wirr(n: usize) -> Vec<f32> {
        let mut s = 12345u32;
        (0..n * B * H)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                (s >> 20) as f32 / 2.0 - 1000.0
            })
            .collect()
    }

    #[test]
    fn schichten_der_aufnahme_bleiben_genau() {
        let w = wirr(3);
        let l = rechne([B, H, 3], &w);
        for (i, soll) in w.iter().enumerate() {
            let ist = l.wert(&w, [(i % B) as f64, (i / B % H) as f64, (i / (B * H)) as f64]);
            assert!((ist - *soll as f64).abs() < 1e-3, "{ist} statt {soll}");
        }
    }

    #[test]
    fn schraege_kante_wandert_gleichmaessig() {
        // Kante bei x = 24 in Schicht 0 und 30 in Schicht 1, also 6 Punkte = 4,8 mm auf 5 mm. Auf halber Höhe gehört sie
        // nach 27, auf einem Viertel nach 25,5. Gerades Mischen ergäbe zwischen 24 und 30 eine Stufe mit dem halben Wert
        let kante = |x: f64, ort: f64| -900.0 + 950.0 * (x - ort + 0.5).clamp(0.0, 1.0);
        let w = volumen(2, |x, _, z| kante(x, [24.0, 30.0][z]));
        let l = rechne([B, H, 2], &w);
        for (t, soll) in [(0.25, 25.5), (0.5, 27.0), (0.75, 28.5)] {
            let zeile: Vec<f64> = (0..B).map(|x| l.wert(&w, [x as f64, 24.0, t])).collect();
            let x = zeile.iter().position(|w| *w > -425.0).unwrap();
            let ort = x as f64 - (zeile[x] + 425.0) / (zeile[x] - zeile[x - 1]);
            assert!((ort - soll).abs() < 0.6, "Kante bei {ort} statt {soll}");
            // Keine Stufe: höchstens drei Punkte liegen zwischen den beiden Geweben
            let uebergang = zeile.iter().filter(|w| (-850.0..0.0).contains(*w)).count();
            assert!(uebergang <= 3, "{uebergang} Punkte im Übergang");
        }
    }

    #[test]
    fn nichts_entsteht_auch_nicht_aus_wirren_bildern() {
        // Grenzen je Schicht unabhängig bestimmt: kleinster und größter Wert im erreichbaren Umkreis beider Schichten
        let w = wirr(2);
        let l = rechne([B, H, 2], &w);
        let weit = (1.5 * MM[2] / MM[0] + 2.0).ceil() as usize;
        for (y, x) in (0..H).step_by(5).flat_map(|y| (0..B).step_by(5).map(move |x| (y, x))) {
            for t in [0.1, 0.5, 0.8] {
                let grenze = |z: usize| {
                    let nah = (y.saturating_sub(weit)..(y + weit + 1).min(H)).flat_map(|y| (x.saturating_sub(weit)..(x + weit + 1).min(B)).map(move |x| (y, x)));
                    nah.map(|(y, x)| w[(z * H + y) * B + x] as f64).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), w| (a.min(w), b.max(w)))
                };
                let (a, b) = (grenze(0), grenze(1));
                let ist = l.wert(&w, [x as f64, y as f64, t]);
                assert!(ist >= a.0.min(b.0) - 1e-3 && ist <= a.1.max(b.1) + 1e-3);
            }
        }
    }

    #[test]
    fn zuordnung_ist_umkehrbar() {
        // Nachbarn dürfen sich auf dem Weg nie überholen, sonst fehlte dazwischen etwas. Ungünstigster Fall: ein wirres Feld
        // mit bis zu 5 Rasterpunkten Versatz nach allen Seiten, nur von `begrenze` gezähmt
        let raster = [B / 2, H / 2];
        let je = raster[0] * raster[1];
        let mut felder: Vec<Vec<f32>> = wirr(1)[..2 * je].chunks(je).map(|f| f.iter().map(|w| (w + 1000.0) / 204.8 - 5.0).collect()).collect();
        // Dazu eine Fläche mit gleichem Versatz, damit nicht alles auf null schrumpft
        felder.iter_mut().for_each(|f| (0..je).filter(|i| i % raster[0] > 12).for_each(|i| f[i] = 4.0));
        felder.iter_mut().for_each(|f| begrenze(f, raster));
        let l = Zwischenlagen { masse: [B, H, 2], grob: 2, raster, versatz: (0..je).map(|i| [2.0 * felder[0][i], 2.0 * felder[1][i], 0.0]).collect() };
        assert!(l.versatz.iter().any(|v| v[0] > 4.0), "ohne Versatz prüft der Test nichts");
        for t in [0.05, 0.25, 0.5, 0.75, 0.95] {
            for (y, x) in (0..H - 1).flat_map(|y| (0..B - 1).map(move |x| (y as f64, x as f64))) {
                let s = |x: f64, y: f64| l.stellen([x, y, t]).1;
                // Kleine Schritte, denn über ganze Bildpunkte darf sich das Bild auch ohne Falte stark verdrehen
                let (o, r, u) = (s(x, y), s(x + 0.1, y), s(x, y + 0.1));
                for k in 0..2 {
                    let (dx, dy) = ([r[k][0] - o[k][0], r[k][1] - o[k][1]], [u[k][0] - o[k][0], u[k][1] - o[k][1]]);
                    assert!(dx[0] * dy[1] - dx[1] * dy[0] > 0.0, "gefaltet bei {x}, {y}, {t}");
                    // Mit Ableitungen bis 1/2: Orte in der Mitte rücken höchstens auf 1/1,5 zusammen, von dort höchstens auf 1/2
                    assert!(dx[0].hypot(dx[1]) > 0.033 && dy[0].hypot(dy[1]) > 0.033, "zusammengedrückt bei {x}, {y}, {t}");
                }
            }
        }
    }

    #[test]
    fn herd_in_nur_einer_schicht_bleibt_und_verblasst_wie_beim_geraden_mischen() {
        // Scheibe mit 3 Punkten Halbmesser und +100 HU nur in Schicht 1, daneben eine schräg laufende Kante. Bei geradem
        // Mischen ist die Spitze 100 · (1 − |z − 1|)
        let herd = |x: f64, y: f64| if (x - 24.0).powi(2) + (y - 24.0).powi(2) <= 9.0 { 140.0 } else { 40.0 };
        let w = volumen(3, |x, y, z| if x > 36.0 + 4.0 * z as f64 { -850.0 } else if z == 1 { herd(x, y) } else { 40.0 });
        let l = rechne([B, H, 3], &w);
        for z in [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75] {
            let bild = (0..B * H).map(|i| (i % B, i / B)).filter(|(x, _)| *x < 34).map(|(x, y)| l.wert(&w, [x as f64, y as f64, z]) - 40.0);
            let (spitze, menge) = bild.fold((0f64, 0.0), |(s, m), w| (s.max(w), m + w.max(0.0)));
            let anteil = 1.0 - (z - 1.0f64).abs();
            assert!((spitze - 100.0 * anteil).abs() < 5.0, "Spitze {spitze} bei {z}");
            // 29 Punkte hat die Scheibe
            assert!((menge / (2900.0 * anteil) - 1.0).abs() < 0.25, "Menge {menge} bei {z}");
        }
    }

    #[test]
    fn ohne_versatz_kubisch_aber_begrenzt() {
        // Von Hand: Gewichte auf halber Höhe −1/16, 9/16, 9/16, −1/16
        let w = |s: [f32; 4]| s.iter().flat_map(|s| [*s; 4]).collect::<Vec<f32>>();
        let k = |s: [f32; 4], z: usize, t: f64| kubisch(&w(s), [2, 2, 4], [0.5, 0.5], z, t);
        assert!((k([0.0, 0.0, 160.0, 160.0], 1, 0.5) - 80.0).abs() < 1e-6);
        assert!((k([0.0, 0.0, 160.0, 0.0], 1, 0.5) - 90.0).abs() < 1e-6);
        // Ohne Grenze wären es 170 · 9/8 = 191,25: heller als beide Nachbarn
        assert_eq!(k([0.0, 170.0, 170.0, 0.0], 1, 0.5), 170.0);
        // Am Ende der Aufnahme und neben einem fehlenden Wert gerade
        assert!((k([0.0, 100.0, 0.0, 0.0], 0, 0.5) - 50.0).abs() < 1e-6);
        assert!((k([f32::NAN, 100.0, 0.0, 0.0], 1, 0.25) - 75.0).abs() < 1e-6);
        assert!(k([0.0, f32::NAN, 0.0, 0.0], 1, 0.5).is_nan());
    }

    #[test]
    fn fehlende_werte_und_rand() {
        let mut w = volumen(2, |_, _, _| 40.0);
        w[10 * B + 10] = f32::NAN;
        let l = rechne([B, H, 2], &w);
        assert!(l.wert(&w, [10.0, 10.0, 0.5]).is_nan());
        assert_eq!(l.wert(&w, [10.0, 10.0, 1.0]), 40.0);
        assert_eq!(l.wert(&w, [30.0, 30.0, 0.5]), 40.0);
        assert_eq!(l.wert(&w, [-0.5, 47.5, 1.5]), 40.0);
        for i in [[-0.6, 0.0, 0.0], [0.0, 47.6, 0.0], [0.0, 0.0, 1.6], [f64::NAN, 0.0, 0.0]] {
            assert!(l.wert(&w, i).is_nan());
        }
        assert!(l.wert(&w[1..], [0.0; 3]).is_nan(), "fremde Maße");
    }

    #[test]
    fn eignung_und_abbruch() {
        let m = [512, 512, 60];
        assert!(geeignet("HU", m, [0.8, 0.8, 3.0]).is_ok() && geeignet("HU", m, [0.98, 0.98, 5.0]).is_ok());
        for (e, m, s) in [("BQML", m, [0.8, 0.8, 5.0]), ("HU", [512, 512, 1], [0.8, 0.8, 5.0]), ("HU", m, [0.8, 0.8, 1.0]), ("HU", m, [0.8, 0.8, 8.0]), ("HU", m, [0.8, 1.6, 5.0]), ("HU", m, [0.8, 0.8, f64::NAN])] {
            assert!(geeignet(e, m, s).is_err());
        }
        assert!(suche([B, H, 2], MM, &wirr(2), &AtomicBool::new(true), |_, _| ()).is_none());
    }
}
