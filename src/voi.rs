//! Messen in einer Kugel im Volumen: Maximum, Mittelwert, SUVpeak, Volumen und TLG.
//!
//! Festlegungen: Ein Bildpunkt gehört dazu, wenn seine Mitte in der Kugel liegt; er zählt dann ganz. Volumen,
//! Mittelwert und TLG beziehen sich auf dieselben Punkte. SUVpeak ist das höchste Mittel einer 1-cm³-Kugel, deren Mitte
//! in einem Raster von höchstens 1 mm im abgegrenzten Gebiet gesucht wird. Ihre Randpunkte zählen anteilig, und jeder
//! davon muss zur gesetzten Kugel gehören: Nachbarn von außerhalb, etwa die Blase, zählen nie mit.
use crate::geometrie::V3;
use crate::volumen::Volumen;

/// Halbmesser einer Kugel mit 1 cm³ Inhalt in mm: (3000 / 4π)^(1/3)
pub const PEAK_RADIUS: f64 = 6.203_504_908_994;
/// Mehr Rechenschritte würden das Ergebnis merklich verzögern
const PEAK_GRENZE: usize = 1_000_000_000;
/// Größter Quader um die Kugel in Bildpunkten, samt Polster. Mit allen Hilfslisten höchstens etwa 700 MB
const QUADER_GRENZE: usize = 32 << 20;
/// So weit darf die 1-cm³-Kugel je Achse reichen, in Bildpunkten
const PEAK_REICHWEITE: usize = 64;
/// Spielraum in mm, damit Rundung nicht über Punkte genau auf dem Kugelrand entscheidet
const RAND: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kugel {
    /// Ort im Patienten in mm
    pub mitte: V3,
    pub radius: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Abgrenzung {
    /// Alles in der Kugel
    Alles,
    /// Isokontur: ab diesem Anteil (0 bis 1) vom Maximum in der Kugel
    Anteil(f64),
    /// Ab diesem SUV; nur wenn es einen gibt
    Suv(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Peak {
    pub wert: f64,
    pub ort: V3,
    /// Am Rand der Kugel, des Volumens oder an Füllwerten ist es merklich heißer (über 5 %): Der wahre Wert liegt womöglich höher
    pub am_rand: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Messung {
    /// true: alle Werte sind SUVbw; sonst gilt die Einheit des Volumens
    pub suv: bool,
    pub max: f64,
    pub max_ort: V3,
    pub min: f64,
    pub mittel: f64,
    pub punkte: usize,
    pub ml: f64,
    /// Mittlerer SUV mal Volumen; nur mit SUV
    pub tlg: Option<f64>,
    /// Err: warum es keinen gibt
    pub peak: Result<Peak, String>,
    /// Die Kugel ragt aus dem Volumen heraus
    pub abgeschnitten: bool,
    /// Getrennte Gebiete über der Schwelle; ohne Schwelle immer 1
    pub gebiete: usize,
    /// Punkte in der Kugel ohne Messwert (Füllwerte)
    pub ohne_wert: usize,
}

/// Mögliche Indizes einer Achse, deren Punkte im Abstand `r` um `c` liegen; dazu, ob das Volumen vorher endet
fn bereich(c: f64, r: f64, n: usize) -> (std::ops::Range<usize>, bool) {
    let (a, b) = ((c - r - RAND).ceil(), (c + r + RAND).floor());
    let von = a.clamp(0.0, n as f64) as usize;
    let bis = (b + 1.0).clamp(von as f64, n as f64) as usize;
    // Das Volumen reicht bis zum Rand der äußeren Bildpunkte
    (von..bis, c - r < -0.5 || c + r > n as f64 - 0.5)
}

pub fn messe(v: &Volumen, kugel: Kugel, art: Abgrenzung) -> Result<Messung, String> {
    let Kugel { mitte, radius } = kugel;
    if !(radius > 0.0 && radius.is_finite() && mitte.iter().all(|x| x.is_finite())) {
        return Err("Ungültige Kugel".into());
    }
    let faktoren = v.suv.as_ref().and_then(|s| s.as_ref().ok());
    if matches!(art, Abgrenzung::Suv(_)) && faktoren.is_none() {
        return Err("Eine SUV-Schwelle geht nur mit SUV".into());
    }
    let wert = |i: [usize; 3]| v.wert(i).map(|w| w * faktoren.map_or(1.0, |f| f[i[2]]));
    let (g, c) = (&v.gitter, v.gitter.index(mitte));
    let b: [_; 3] = std::array::from_fn(|a| bereich(c[a], radius / g.schritt[a], v.masse[a]));
    let n: [usize; 3] = std::array::from_fn(|a| b[a].0.len());
    // Polster für die 1-cm³-Kugel; zu feine Bildpunkte lehnt `peak` ab, bevor es über das Polster hinausgriffe
    let polster = g.schritt.map(|s| if faktoren.is_some() { peak_reichweite(s).min(PEAK_REICHWEITE) } else { 1 });
    if (0..3).try_fold(1usize, |p, a| p.checked_mul(n[a] + 2 * polster[a])).is_none_or(|p| p > QUADER_GRENZE) {
        return Err("Die Kugel ist zu groß".into());
    }
    // Quader um die Kugel; NaN, wo ein Punkt nicht zur Kugel gehört oder keinen Wert hat
    let mut q = Quader::neu(n, polster);
    let mut ohne_wert = 0;
    for z in b[2].0.clone() {
        for y in b[1].0.clone() {
            for x in b[0].0.clone() {
                let i = [x, y, z];
                let d2: f64 = (0..3).map(|a| ((i[a] as f64 - c[a]) * g.schritt[a]).powi(2)).sum();
                if d2 <= (radius + RAND).powi(2) {
                    match wert(i) {
                        Some(w) => {
                            let p = q.platz(std::array::from_fn(|a| i[a] - b[a].0.start));
                            q.werte[p] = w as f32;
                        }
                        None => ohne_wert += 1,
                    }
                }
            }
        }
    }
    let ort = |p: usize, versatz: V3| {
        let i = q.index(p);
        g.ort(std::array::from_fn(|a| (i[a] + b[a].0.start) as f64 + versatz[a]))
    };
    let punkte = || q.werte.iter().copied().enumerate().filter(|(_, w)| !w.is_nan());
    let (max_p, max) = punkte().reduce(|a, b| if b.1 > a.1 { b } else { a }).ok_or("In der Kugel liegt kein Messwert")?;
    let max = max as f64;
    let schwelle = match art {
        Abgrenzung::Alles => f64::NEG_INFINITY,
        Abgrenzung::Anteil(a) if !(a > 0.0 && a <= 1.0) => return Err("Der Anteil muss zwischen 0 und 100 % liegen".into()),
        Abgrenzung::Anteil(_) if v.einheit.starts_with("HU") => return Err("Ein Anteil vom Maximum hat bei HU keinen Sinn".into()),
        Abgrenzung::Anteil(_) if max <= 0.0 => return Err("Ohne positives Maximum gibt es keine Isokontur".into()),
        Abgrenzung::Anteil(a) => a * max,
        Abgrenzung::Suv(s) if !s.is_finite() => return Err("Ungültige Schwelle".into()),
        Abgrenzung::Suv(s) => s,
    };
    let gebiet: Vec<usize> = punkte().filter(|(_, w)| *w as f64 >= schwelle).map(|(p, _)| p).collect();
    if gebiet.is_empty() {
        return Err("Kein Messwert erreicht die Schwelle".into());
    }
    let werte = || gebiet.iter().map(|p| q.werte[*p] as f64);
    let mittel = werte().sum::<f64>() / gebiet.len() as f64;
    let ml = gebiet.len() as f64 * g.ml();
    Ok(Messung {
        suv: faktoren.is_some(),
        max,
        max_ort: ort(max_p, [0.0; 3]),
        min: werte().fold(f64::INFINITY, f64::min),
        mittel,
        punkte: gebiet.len(),
        ml,
        tlg: faktoren.map(|_| mittel * ml),
        peak: if faktoren.is_some() {
            peak(&q, g.schritt, &gebiet).map(|(wert, p, versatz, am_rand)| Peak { wert, ort: ort(p, versatz), am_rand })
        } else {
            Err("Kein SUV".into())
        },
        gebiete: if art == Abgrenzung::Alles { 1 } else { q.gebiete(&gebiet) },
        abgeschnitten: b.iter().any(|b| b.1),
        ohne_wert,
    })
}

/// Ausschnitt des Volumens mit einem Rand aus NaN, damit Nachbarn ohne Grenzprüfung erreichbar sind
struct Quader {
    masse: [usize; 3],
    polster: [usize; 3],
    werte: Vec<f32>,
}

impl Quader {
    fn neu(n: [usize; 3], polster: [usize; 3]) -> Self {
        let masse = std::array::from_fn(|a| n[a] + 2 * polster[a]);
        Quader { masse, polster, werte: vec![f32::NAN; masse.iter().product()] }
    }

    fn platz(&self, i: [usize; 3]) -> usize {
        let [x, y, z]: [usize; 3] = std::array::from_fn(|a| i[a] + self.polster[a]);
        (z * self.masse[1] + y) * self.masse[0] + x
    }

    fn index(&self, p: usize) -> [usize; 3] {
        let [b, h, _] = self.masse;
        let i = [p % b, p / b % h, p / b / h];
        std::array::from_fn(|a| i[a] - self.polster[a])
    }

    fn sprung(&self, d: [isize; 3]) -> isize {
        (d[2] * self.masse[1] as isize + d[1]) * self.masse[0] as isize + d[0]
    }

    /// Anzahl zusammenhängender Gebiete; auch Punkte, die sich nur an einer Ecke berühren, hängen zusammen
    fn gebiete(&self, punkte: &[usize]) -> usize {
        let mut offen = vec![false; self.werte.len()];
        punkte.iter().for_each(|p| offen[*p] = true);
        let nachbarn: Vec<isize> = (0..27).map(|k| self.sprung([k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1])).collect();
        let (mut anzahl, mut stapel) = (0, Vec::new());
        for p in punkte {
            if !std::mem::take(&mut offen[*p]) {
                continue;
            }
            anzahl += 1;
            stapel.push(*p);
            while let Some(p) = stapel.pop() {
                for n in &nachbarn {
                    let j = p.wrapping_add_signed(*n);
                    if std::mem::take(&mut offen[j]) {
                        stapel.push(j);
                    }
                }
            }
        }
        anzahl
    }
}

/// Bildpunkte, die eine 1-cm³-Kugel von ihrer Mitte aus höchstens erreicht
fn peak_reichweite(schritt: f64) -> usize {
    (PEAK_RADIUS / schritt + 1.0).ceil() as usize
}

/// Versatz und Anteil jedes Bildpunkts, der eine 1-cm³-Kugel berührt. Ihre Mitte liegt um `m` (in Bildpunkten) neben
/// der Mitte des Bildpunkts [0, 0, 0].
fn peak_kern(schritt: V3, m: V3) -> Vec<([isize; 3], f64)> {
    const TEILE: usize = 10;
    let n = schritt.map(|s| (PEAK_RADIUS / s + 1.0).floor() as isize);
    let mut kern = Vec::new();
    for z in -n[2]..=n[2] {
        for y in -n[1]..=n[1] {
            for x in -n[0]..=n[0] {
                let i = [x, y, z];
                let teil = |a: usize, k: usize| ((i[a] as f64 - m[a] + (k as f64 + 0.5) / TEILE as f64 - 0.5) * schritt[a]).powi(2);
                // Nächster und fernster Punkt des Quaders entscheiden die meisten Fälle ohne Unterteilung
                let weg = |a: usize, r: f64| (((i[a] as f64 - m[a]).abs() + r).max(0.0) * schritt[a]).powi(2);
                let quadrat = PEAK_RADIUS * PEAK_RADIUS;
                if (0..3).map(|a| weg(a, -0.5)).sum::<f64>() > quadrat {
                    continue;
                }
                if (0..3).map(|a| weg(a, 0.5)).sum::<f64>() <= quadrat {
                    kern.push((i, TEILE.pow(3) as f64));
                    continue;
                }
                let innen = (0..TEILE.pow(3))
                    .filter(|k| teil(0, k % TEILE) + teil(1, k / TEILE % TEILE) + teil(2, k / TEILE / TEILE) <= quadrat)
                    .count();
                if innen > 0 {
                    kern.push((i, innen as f64));
                }
            }
        }
    }
    let summe: f64 = kern.iter().map(|k| k.1).sum();
    kern.iter_mut().for_each(|k| k.1 /= summe);
    kern
}

/// Wert, Bildpunkt, Versatz der Mitte darin (in Bildpunkten) und ob es am Rand heißer ist
fn peak(q: &Quader, schritt: V3, gebiet: &[usize]) -> Result<(f64, usize, V3, bool), String> {
    if schritt.iter().any(|s| *s > 2.0 * PEAK_RADIUS) || schritt.iter().product::<f64>() > 1000.0 {
        return Err("Bildpunkte zu grob".into());
    }
    // Raster der Mitten: jeder Bildpunkt in Schritte von höchstens 1 mm geteilt, seine eigene Mitte immer dabei
    let teile = schritt.map(|s| (s - RAND).ceil().max(1.0) as usize);
    let lagen = |a: usize| {
        let n = teile[a];
        (0..n).map(move |k| k as f64 / n as f64).map(|x| if x > 0.5 { x - 1.0 } else { x })
    };
    let kerngroesse: f64 = schritt.iter().map(|s| 2.0 * PEAK_RADIUS / s + 1.0).product();
    let anzahl = teile.iter().product::<usize>();
    if kerngroesse > 2e4 || schritt.iter().any(|s| peak_reichweite(*s) > PEAK_REICHWEITE) {
        return Err("Bildpunkte zu fein".into());
    }
    if gebiet.len().saturating_mul(anzahl).saturating_mul(kerngroesse as usize) > PEAK_GRENZE {
        return Err("Gebiet zu groß".into());
    }
    let mut beste: Option<(f64, usize, V3)> = None;
    let mut verworfen = f64::NEG_INFINITY;
    for z in lagen(2) {
        for y in lagen(1) {
            for x in lagen(0) {
                let m = [x, y, z];
                let kern: Vec<(isize, f64)> = peak_kern(schritt, m).into_iter().map(|(i, g)| (q.sprung(i), g)).collect();
                for p in gebiet {
                    let (mut summe, mut anteil, mut ganz) = (0.0, 0.0, true);
                    for (d, g) in &kern {
                        let w = q.werte[p.wrapping_add_signed(*d)] as f64;
                        if w.is_nan() {
                            ganz = false;
                        } else {
                            summe += g * w;
                            anteil += g;
                        }
                    }
                    let w = summe / anteil;
                    if !ganz {
                        // Mittel über wenige Punkte schwanken zu stark, um etwas zu besagen
                        if anteil >= 0.75 {
                            verworfen = verworfen.max(w);
                        }
                    } else if beste.is_none_or(|b| w > b.0 + 1e-9 * b.0.abs()) {
                        beste = Some((w, *p, m));
                    }
                }
            }
        }
    }
    let (w, p, m) = beste.ok_or("Zu wenig Platz in der Kugel")?;
    Ok((w, p, m, verworfen > w + 0.05 * w.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_kugel_hat_einen_milliliter() {
        assert!((4.0 / 3.0 * std::f64::consts::PI * PEAK_RADIUS.powi(3) - 1000.0).abs() < 1e-6);
        for s in [[4.0, 4.0, 3.0], [2.0, 2.0, 2.0], [1.5, 1.5, 5.0]] {
            let kern = peak_kern(s, [0.0; 3]);
            assert!((kern.iter().map(|k| k.1).sum::<f64>() - 1.0).abs() < 1e-12);
            // Anteil der mittleren Schicht jeder Achse: Kugelschicht |x| <= s/2, also 3/2·(u - u³/3) mit u = s/2r
            for a in 0..3 {
                let u = (s[a] / 2.0 / PEAK_RADIUS).min(1.0);
                let mitte: f64 = kern.iter().filter(|k| k.0[a] == 0).map(|k| k.1).sum();
                assert!((mitte - 1.5 * (u - u.powi(3) / 3.0)).abs() < 0.01, "{s:?} {a}: {mitte}");
            }
        }
        // Mitte auf der Grenze zweier Punkte: beide gleich viel
        let kern = peak_kern([4.0; 3], [0.5, 0.0, 0.0]);
        let anteil = |x: isize| kern.iter().filter(|k| k.0[0] == x).map(|k| k.1).sum::<f64>();
        assert!((anteil(0) - anteil(1)).abs() < 1e-9 && (anteil(-1) - anteil(2)).abs() < 1e-9 && anteil(0) > 0.4);
    }
}
