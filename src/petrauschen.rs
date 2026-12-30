//! Rauschen im PET für die Anzeige mindern. Das Original bleibt, wie es ist: SUV, Messkugeln und Volumen kommen nie aus
//! diesem Ergebnis.
//!
//! Nicht-lokale Mittel in 3D (Buades, Coll, Morel, <https://www.ipol.im/pub/art/2011/bcm_nlm/>), eigene Umsetzung. Anders
//! als beim CT ist PET-Rauschen über mehrere Punkte verklumpt und wächst etwa mit der Anreicherung. Deshalb wird die relative
//! Streuung örtlich gemessen, und zwar über einen Abstand, in dem die Klumpen nicht mehr zusammenhängen.
//! Kleine Anreicherungen bleiben unverändert, wenn sie die Rauschspitzen ihrer Umgebung deutlich überragen (`Art::schutz`).
//! Der Vergleich mit der mittleren Streuung genügt nicht: Von Tausenden Spitzen lägen viele zufällig darüber, und im
//! beruhigten Bild sähen sie aus wie Herde.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Darunter ist Luft neben dem Körper (SUV)
const KOERPER: f32 = 0.2;
/// Abstand in mm, ab dem das Rauschen zweier Punkte als unabhängig gilt; etwa die doppelte Auflösung
const FERN: f64 = 12.0;
/// Kachel der Rauschmessung in mm
const KACHEL: f64 = 40.0;
/// Halbwertsbreite in mm, wo sich nichts Ähnliches findet
const GROB: f64 = 6.0;
/// Bei feinen Punkten mit Lücken suchen, etwa so weit auseinander (mm): Das Rauschen benachbarter Punkte hängt ohnehin
/// zusammen, und die Zeit wüchse sonst mit der sechsten Potenz
const LUECKE: f64 = 4.0;

/// Die Rechnung braucht zeitweise das Fünffache zusätzlich
const HOECHSTENS: usize = 512 << 20;

/// Ob sich die Aufnahme eignet: SUV in jeder Schicht, genug und nicht zu viele Punkte, üblicher Abstand
pub fn geeignet(suv: &Result<Vec<f64>, String>, masse: [usize; 3], schritt: [f64; 3]) -> Result<(), &'static str> {
    let Ok(f) = suv else { return Err("PET-Rauschen mindern geht nur mit SUV") };
    if f.len() != masse[2] || f.iter().any(|f| !f.is_normal() || *f < 0.0) {
        return Err("PET-Rauschen mindern geht nur mit SUV in jeder Schicht");
    }
    if masse[2] < 3 || masse[0] < 16 || masse[1] < 16 {
        return Err("Zu wenige Schichten oder Bildpunkte, um das Rauschen im PET zu messen");
    }
    if !schritt.iter().all(|s| (1.0..=10.0).contains(s)) {
        return Err("PET-Rauschen mindern geht nur bei 1 bis 10 mm Punktabstand");
    }
    if masse.iter().product::<usize>() > HOECHSTENS / size_of::<f32>() {
        return Err("PET zu groß, um das Rauschen zu mindern");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Art {
    /// Umkreis der Suche in mm
    pub weit: f64,
    /// Wie viel Unterschied über das Rauschen hinaus noch mitgemittelt wird, in Teilen der Rauschvarianz
    pub spielraum: f32,
    /// Anteil des geglätteten Bildes; der Rest ist Original
    pub anteil: f32,
    /// Wie weit ein Herd die übliche Rauschspitze überragen muss, um etwas und um ganz unverändert zu bleiben, in robusten
    /// Standardabweichungen der Spitzenhöhen ringsum
    pub schutz: Option<[f32; 2]>,
}

impl Art {
    pub const LEICHT: Art = Art { weit: 12.0, spielraum: 1.0, anteil: 0.6, schutz: Some([4.0, 7.0]) };
    pub const STARK: Art = Art { weit: 12.0, spielraum: 1.0, anteil: 1.0, schutz: Some([4.0, 7.0]) };
}

fn faeden() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().min(4))
}

/// Jede Schicht einmal rechnen, verteilt auf mehrere Fäden
fn je_schicht(aus: &mut [f32], je: usize, abbruch: &AtomicBool, f: impl Fn(usize, &mut [f32]) + Sync) {
    let offen = Mutex::new(aus.chunks_mut(je).enumerate());
    std::thread::scope(|s| {
        for _ in 0..faeden() {
            s.spawn(|| {
                while !abbruch.load(Ordering::Relaxed) {
                    let Some((z, aus)) = offen.lock().unwrap_or_else(|e| e.into_inner()).next() else { break };
                    f(z, aus);
                }
            });
        }
    });
}

/// Gewichtetes Mittel entlang der drei Achsen nacheinander; am Rand zählt der Randwert
fn falte(masse: [usize; 3], werte: &[f32], kerne: [&[f32]; 3], abbruch: &AtomicBool) -> Vec<f32> {
    let [b, h, n] = masse;
    let mut ein = werte.to_vec();
    for (achse, kern) in kerne.into_iter().enumerate() {
        let r = kern.len() / 2;
        let mut aus = vec![0f32; ein.len()];
        je_schicht(&mut aus, b * h, abbruch, |z, aus| {
            for (k, g) in kern.iter().enumerate() {
                let nah = |i: usize, n: usize| (i + k).saturating_sub(r).min(n - 1);
                for y in 0..h {
                    let ziel = &mut aus[y * b..(y + 1) * b];
                    let (zq, yq) = (if achse == 2 { nah(z, n) } else { z }, if achse == 1 { nah(y, h) } else { y });
                    let quelle = &ein[(zq * h + yq) * b..(zq * h + yq + 1) * b];
                    if achse == 0 {
                        ziel.iter_mut().enumerate().for_each(|(x, a)| *a += g * quelle[nah(x, b)]);
                    } else {
                        ziel.iter_mut().zip(quelle).for_each(|(a, q)| *a += g * q);
                    }
                }
            }
        });
        ein = aus;
    }
    ein
}

/// Gauß-Filter mit dieser Halbwertsbreite in mm
pub fn gauss(masse: [usize; 3], schritt: [f64; 3], werte: &[f32], fwhm: f64) -> Vec<f32> {
    gauss_bis(masse, schritt, werte, fwhm, &AtomicBool::new(false))
}

fn gauss_bis(masse: [usize; 3], schritt: [f64; 3], werte: &[f32], fwhm: f64, abbruch: &AtomicBool) -> Vec<f32> {
    let kerne: [Vec<f32>; 3] = schritt.map(|mm| {
        let s = fwhm / (8.0 * 2f64.ln()).sqrt() / mm;
        let r = (3.0 * s).ceil() as i64;
        let k: Vec<f64> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * s * s)).exp()).collect();
        let summe: f64 = k.iter().sum();
        k.iter().map(|k| (k / summe) as f32).collect()
    });
    falte(masse, werte, [&kerne[0], &kerne[1], &kerne[2]], abbruch)
}

/// Relative Streuung (Standardabweichung durch Mittel) auf einem groben Raster
struct Streuung {
    je: [usize; 3],
    n: [usize; 3],
    s: Vec<f32>,
}

impl Streuung {
    /// `werte` gegen das örtliche Mittel `mittel`
    fn miss(masse: [usize; 3], schritt: [f64; 3], werte: &[f32], mittel: &[f32], abbruch: &AtomicBool) -> Self {
        let [b, h, tiefe] = masse;
        let je: [usize; 3] = std::array::from_fn(|k| ((KACHEL / schritt[k]).round() as usize).clamp(4, masse[k].max(4)));
        let n: [usize; 3] = std::array::from_fn(|k| masse[k].div_ceil(je[k]));
        let fern: [usize; 3] = std::array::from_fn(|k| ((FERN / schritt[k]).ceil() as usize).max(1));
        let weiter = [1, b, b * h];
        let mut s = vec![f32::NAN; n.iter().product()];
        je_schicht(&mut s, n[0] * n[1], abbruch, |kz, s| {
            let mut d: [Vec<f32>; 3] = Default::default();
            for (k, s) in s.iter_mut().enumerate() {
                let kachel = [k % n[0], k / n[0], kz];
                // Doppelt so groß wie die Kachel, damit einzelne Organgrenzen nicht zählen
                let von_bis = |a: usize| ((kachel[a] * je[a]).saturating_sub(je[a] / 2), ((kachel[a] + 1) * je[a] + je[a] / 2).min(masse[a]));
                let ((x0, x1), (y0, y1), (z0, z1)) = (von_bis(0), von_bis(1), von_bis(2));
                d.iter_mut().for_each(Vec::clear);
                for z in z0..z1 {
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let i = (z * h + y) * b + x;
                            for (a, (p, m)) in [(x, b), (y, h), (z, tiefe)].into_iter().enumerate() {
                                let f = fern[a];
                                if p < f || p + f >= m {
                                    continue;
                                }
                                let (l, r) = (i - f * weiter[a], i + f * weiter[a]);
                                if [l, i, r].iter().all(|i| mittel[*i] > KOERPER) {
                                    d[a].push((werte[i] - (werte[l] + werte[r]) / 2.0).abs() * 4.0 / (2.0 * mittel[i] + mittel[l] + mittel[r]));
                                }
                            }
                        }
                    }
                }
                // Die ruhigste Richtung: Was in einer Richtung wechselt, ist eher Anatomie
                *s = d
                    .iter_mut()
                    .filter(|d| d.len() >= 100)
                    .map(|d| {
                        let m = d.len() / 2;
                        // Wie beim CT: Median der Beträge zu Standardabweichung, die Differenz hat Varianz 1 + 2/4
                        *d.select_nth_unstable_by(m, f32::total_cmp).1 * 1.4826 / 1.5f32.sqrt()
                    })
                    .fold(f32::NAN, f32::min);
            }
        });
        let mut da: Vec<f32> = s.iter().copied().filter(|s| s.is_finite()).collect();
        da.sort_by(f32::total_cmp);
        let ueblich = da.get(da.len() / 2).copied().unwrap_or(0.0);
        // Viele Organgrenzen in einer Kachel sehen aus wie Rauschen: nach oben begrenzen, also eher zu wenig glätten
        s.iter_mut().for_each(|s| *s = if s.is_finite() { s.min(2.5 * ueblich) } else { ueblich });
        Streuung { je, n, s }
    }

    /// An jedem Punkt, zwischen den Kachelmitten gerade verbunden
    fn an(&self, p: [usize; 3]) -> f32 {
        let l: [(usize, usize, f32); 3] = std::array::from_fn(|k| {
            let q = ((p[k] as f32 + 0.5) / self.je[k] as f32 - 0.5).clamp(0.0, (self.n[k] - 1) as f32);
            (q as usize, (q as usize + 1).min(self.n[k] - 1), q.fract())
        });
        (0..8)
            .map(|e| {
                let w = |k: usize| if e >> k & 1 == 0 { (l[k].0, 1.0 - l[k].2) } else { (l[k].1, l[k].2) };
                let ((x, a), (y, b), (z, c)) = (w(0), w(1), w(2));
                a * b * c * self.s[(z * self.n[1] + y) * self.n[0] + x]
            })
            .sum()
    }
}

const DRITTEL: [f32; 3] = [1.0 / 3.0; 3];

/// Wo Herde unverändert bleiben sollen: 0 gar nicht, 1 ganz. Ein Herd ist eine örtliche Spitze des Mittels aus 3 × 3 × 3
/// Punkten. Ihre Höhe über dem Median der Schale 12 bis 20 mm ringsum muss aus den Höhen der Spitzen im Umkreis herausfallen.
fn schutz(masse: [usize; 3], schritt: [f64; 3], nah: &[f32], [ab, ganz]: [f32; 2], abbruch: &AtomicBool) -> Vec<f32> {
    let [b, h, n] = masse;
    let mut p = vec![0f32; nah.len()];
    let kugel = |innen: f64, aussen: f64| -> Vec<([isize; 3], f64)> {
        let r = schritt.map(|s| (aussen / s) as isize);
        let mut v = Vec::new();
        for z in -r[2]..=r[2] {
            for y in -r[1]..=r[1] {
                for x in -r[0]..=r[0] {
                    let d = [x, y, z].iter().zip(schritt).map(|(i, s)| (*i as f64 * s).powi(2)).sum::<f64>().sqrt();
                    if d >= innen && d <= aussen {
                        v.push(([x, y, z], d));
                    }
                }
            }
        }
        v
    };
    let (nachbarn, schale, umkreis) = (kugel(0.1, schritt.iter().fold(8.0, |a, b| a.max(*b))), kugel(12.0, 20.0), kugel(0.0, 12.0));
    let ziel = |[x, y, z]: [usize; 3], d: [isize; 3]| {
        let x = x.checked_add_signed(d[0]).filter(|i| *i < b)?;
        let y = y.checked_add_signed(d[1]).filter(|i| *i < h)?;
        Some((z.checked_add_signed(d[2]).filter(|i| *i < n)? * h + y) * b + x)
    };
    // Alle Spitzen: Ort, Grund, Höhe in Teilen des Grundes
    let mut spitzen: Vec<(usize, f32, f32)> = Vec::new();
    let mut ring = Vec::new();
    for i in 0..nah.len() {
        let (m, ort) = (nah[i], [i % b, i / b % h, i / b / h]);
        if i % b == 0 && abbruch.load(Ordering::Relaxed) {
            return p;
        }
        if m.is_nan() || m <= KOERPER || nachbarn.iter().any(|(d, _)| ziel(ort, *d).is_some_and(|j| nah[j] > m)) {
            continue;
        }
        // Ringsum alles gleich ist keine Spitze
        if nachbarn.iter().filter_map(|(d, _)| ziel(ort, *d)).all(|j| nah[j] == m) {
            continue;
        }
        ring.clear();
        ring.extend(schale.iter().filter_map(|(d, _)| ziel(ort, *d)).map(|j| nah[j]).filter(|w| *w > KOERPER));
        if ring.len() >= 20 {
            let k = ring.len() / 2;
            let grund = *ring.select_nth_unstable_by(k, f32::total_cmp).1;
            spitzen.push((i, grund, m / grund - 1.0));
        }
    }
    let feld = |i: usize| {
        let p = [i % b, i / b % h, i / b / h];
        std::array::from_fn::<i32, 3, _>(|k| (p[k] as f64 * schritt[k] / KACHEL) as i32)
    };
    let mut felder: std::collections::HashMap<[i32; 3], Vec<f32>> = Default::default();
    spitzen.iter().for_each(|s| felder.entry(feld(s.0)).or_default().push(s.2));
    // Übliche Höhe und ihre robuste Streuung
    let ueblich = |mut l: Vec<f32>| {
        let k = l.len() / 2;
        let mitte = *l.select_nth_unstable_by(k, f32::total_cmp).1;
        l.iter_mut().for_each(|w| *w = (*w - mitte).abs());
        (mitte, *l.select_nth_unstable_by(k, f32::total_cmp).1 * 1.4826)
    };
    if spitzen.is_empty() {
        return p;
    }
    let ueberall = ueblich(spitzen.iter().map(|s| s.2).collect());
    let masse_je: std::collections::HashMap<[i32; 3], (f32, f32)> = felder
        .keys()
        .map(|f| {
            let ringsum: Vec<f32> = (0..27).filter_map(|k| felder.get(&[f[0] + k % 3 - 1, f[1] + k / 3 % 3 - 1, f[2] + k / 9 - 1])).flatten().copied().collect();
            // Wenige Spitzen sagen nichts über das Übliche
            (*f, if ringsum.len() >= 20 { ueblich(ringsum) } else { ueberall })
        })
        .collect();
    for (i, grund, hoehe) in spitzen {
        let (mitte, streuung) = masse_je[&feld(i)];
        let an = (((hoehe - mitte) / streuung.max(1e-3) - ab) / (ganz - ab)).clamp(0.0, 1.0);
        if an == 0.0 {
            continue;
        }
        let (m, ort) = (nah[i], [i % b, i / b % h, i / b / h]);
        for (d, _) in &umkreis {
            if let Some(j) = ziel(ort, *d) {
                // Ab der halben Höhe ganz, zum Grund hin auslaufend, damit kein Rand entsteht
                let t = (2.0 * (nah[j] - grund) / (m - grund)).clamp(0.0, 1.0);
                p[j] = p[j].max(an * t);
            }
        }
    }
    p
}

/// Fehlende Werte bekommen für die Rechnung das Mittel ihrer Nachbarn, sonst würden diese dunkler. Im Ergebnis fehlen sie wieder
fn ohne_luecken([b, h, n]: [usize; 3], suv: &[f32]) -> Vec<f32> {
    let mut aus = suv.to_vec();
    for i in (0..suv.len()).filter(|i| !suv[*i].is_finite()) {
        let (x, y, z) = (i % b, i / b % h, i / b / h);
        let nah = |k: usize, um: usize, n: usize| (k + um).checked_sub(1).filter(|k| *k < n);
        let da: Vec<f32> = (0..27).filter_map(|k| Some(suv[(nah(z, k / 9, n)? * h + nah(y, k / 3 % 3, h)?) * b + nah(x, k % 3, b)?])).filter(|w| w.is_finite()).collect();
        aus[i] = if da.is_empty() { 0.0 } else { da.iter().sum::<f32>() / da.len() as f32 };
    }
    aus
}

/// Rauschgeminderte Fassung nur für die Anzeige. `suv` sind SUV-Werte, `schritt` ist der Abstand der Punkte in mm.
/// None nach Abbruch. `fortschritt` bekommt die Zahl fertiger Schichten und läuft in Arbeitsfäden.
pub fn verbessere(masse: [usize; 3], schritt: [f64; 3], suv: &[f32], art: Art, abbruch: &AtomicBool, fortschritt: impl Fn(usize) + Sync) -> Option<Vec<f32>> {
    let [b, h, n] = masse;
    let mittel3 = |v: &[f32]| falte(masse, v, [&DRITTEL; 3], abbruch);
    let sauber = ohne_luecken(masse, suv);
    let nah = mittel3(&sauber);
    let streuung = Streuung::miss(masse, schritt, &sauber, &nah, abbruch);
    let mut varianz = vec![0f32; suv.len()];
    je_schicht(&mut varianz, b * h, abbruch, |z, v| {
        v.iter_mut().enumerate().for_each(|(i, v)| *v = (streuung.an([i % b, i / b, z]) * nah[z * b * h + i].max(0.0)).powi(2));
    });

    let luecke = schritt.map(|s| ((LUECKE / s).round() as isize).max(1));
    let r: [isize; 3] = std::array::from_fn(|k| (art.weit / schritt[k]) as isize / luecke[k]);
    let mut wege = Vec::new();
    for dz in -r[2]..=r[2] {
        for dy in -r[1]..=r[1] {
            for dx in -r[0]..=r[0] {
                let [dx, dy, dz] = [dx * luecke[0], dy * luecke[1], dz * luecke[2]];
                let d2: f64 = [dx, dy, dz].iter().zip(schritt).map(|(i, s)| (*i as f64 * s).powi(2)).sum();
                if d2 <= art.weit * art.weit {
                    wege.push([dx, dy, dz]);
                }
            }
        }
    }
    // Eine Rauschspitze findet kaum Ähnliches und bliebe stehen: Je weniger, desto mehr zählt das einfache Mittel
    let grob = gauss_bis(masse, schritt, &sauber, GROB, abbruch);
    let ersatz = wege.len() as f32 * 0.1;
    let mut aus = sauber.clone();
    let fertig = AtomicUsize::new(0);
    je_schicht(&mut aus, b * h, abbruch, |z, aus| {
        let (mut summe, mut gewicht) = (vec![0f32; b * h], vec![0f32; b * h]);
        let (mut roh, mut zeilen) = (vec![0f32; b * h], vec![0f32; b * h]);
        // Nur der Körper, mit einem Punkt Rand für die Vergleiche; Luft bleibt ohnehin Original
        let mut kasten = [[usize::MAX, 0]; 2];
        for i in (0..b * h).filter(|i| nah[z * b * h + i] > KOERPER) {
            for (k, p) in kasten.iter_mut().zip([i % b, i / b]) {
                *k = [k[0].min(p), k[1].max(p)];
            }
        }
        for [dx, dy, dz] in &wege {
            if kasten[0][0] == usize::MAX || abbruch.load(Ordering::Relaxed) {
                break;
            }
            let Some(zq) = z.checked_add_signed(*dz).filter(|z| *z < n) else { continue };
            let bereich = |d: isize, n: usize| (-d).max(0) as usize..(n as isize - d.max(0)).max(0) as usize;
            let im_kasten = |r: std::ops::Range<usize>, [von, bis]: [usize; 2]| r.start.max(von.saturating_sub(1))..r.end.min(bis + 2);
            let (xs, ys) = (im_kasten(bereich(*dx, b), kasten[0]), im_kasten(bereich(*dy, h), kasten[1]));
            if xs.is_empty() || ys.is_empty() {
                continue;
            }
            // Abstand der beiden Umgebungen aus 3 × 3 × 3 Punkten
            roh.fill(0.0);
            for t in -1isize..=1 {
                let rand = |z: usize| z.saturating_add_signed(t).min(n - 1);
                let (za, zb) = (rand(z), rand(zq));
                for y in ys.clone() {
                    let q = ((zb * h) as isize + y as isize + dy) as usize * b;
                    let (hier, dort) = (&sauber[(za * h + y) * b..][xs.clone()], &sauber[q..][(xs.start as isize + dx) as usize..(xs.end as isize + dx) as usize]);
                    roh[y * b..][xs.clone()].iter_mut().zip(hier.iter().zip(dort)).for_each(|(r, (a, c))| *r += (a - c) * (a - c));
                }
            }
            for y in ys.clone() {
                for x in xs.clone() {
                    zeilen[y * b + x] = roh[y * b + x.saturating_sub(1).max(xs.start)] + roh[y * b + x] + roh[y * b + (x + 1).min(xs.end - 1)];
                }
            }
            for y in ys.clone() {
                let (o, u) = (y.saturating_sub(1).max(ys.start) * b, (y + 1).min(ys.end - 1) * b);
                let q = ((zq * h) as isize + y as isize + dy) as usize * b;
                for x in xs.clone() {
                    let (i, j) = (y * b + x, q + (x as isize + dx) as usize);
                    let d = (zeilen[o + x] + zeilen[i] + zeilen[u + x]) / 27.0;
                    // Die kleinere Streuung gilt: Sonst würde neben einem Herd dessen größere alles erlauben
                    let var = 2.0 * varianz[z * b * h + i].min(varianz[j]) + 1e-9;
                    let w = (1.0 - (d - var).max(0.0) / (art.spielraum * var)).max(0.0);
                    summe[i] += w * w * sauber[j];
                    gewicht[i] += w * w;
                }
            }
        }
        for (i, a) in aus.iter_mut().enumerate() {
            if nah[z * b * h + i] > KOERPER {
                let fehlt = (ersatz - gewicht[i]).max(0.0);
                *a += art.anteil * ((summe[i] + fehlt * grob[z * b * h + i]) / (gewicht[i] + fehlt) - *a);
            }
        }
        fortschritt(fertig.fetch_add(1, Ordering::Relaxed) + 1);
    });
    drop((varianz, grob));
    if abbruch.load(Ordering::Relaxed) {
        return None;
    }
    stelle_her(masse, schritt, suv, &sauber, &nah, art, &mut aus, abbruch);
    (!abbruch.load(Ordering::Relaxed)).then_some(aus)
}

/// Schnelle Vorschau: einfach geglättet, mit demselben Schutz für Herde
pub fn vorschau(masse: [usize; 3], schritt: [f64; 3], suv: &[f32], art: Art, abbruch: &AtomicBool) -> Option<Vec<f32>> {
    let sauber = ohne_luecken(masse, suv);
    let nah = falte(masse, &sauber, [&DRITTEL; 3], abbruch);
    let mut aus = gauss_bis(masse, schritt, &sauber, GROB, abbruch);
    if abbruch.load(Ordering::Relaxed) {
        return None;
    }
    aus.iter_mut().zip(&sauber).zip(&nah).for_each(|((a, o), nah)| *a = if *nah > KOERPER { o + art.anteil * (*a - o) } else { *o });
    stelle_her(masse, schritt, suv, &sauber, &nah, art, &mut aus, abbruch);
    (!abbruch.load(Ordering::Relaxed)).then_some(aus)
}

/// Geschützte Herde und fehlende Werte wieder wie im Original
#[allow(clippy::too_many_arguments)]
fn stelle_her(masse: [usize; 3], schritt: [f64; 3], suv: &[f32], sauber: &[f32], nah: &[f32], art: Art, aus: &mut [f32], abbruch: &AtomicBool) {
    if let Some(grenzen) = art.schutz {
        let p = schutz(masse, schritt, nah, grenzen, abbruch);
        aus.iter_mut().zip(sauber).zip(&p).for_each(|((a, o), p)| *a += p * (o - *a));
    }
    aus.iter_mut().zip(suv).filter(|(_, o)| !o.is_finite()).for_each(|(a, o)| *a = *o);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASSE: [usize; 3] = [80, 64, 48];
    const MM: [f64; 3] = [4.0; 3];
    /// Auflösung der gedachten Aufnahme und Korn des Rauschens, Halbwertsbreite in mm
    const AUFLOESUNG: f64 = 6.0;

    fn zufall(saat: u64) -> impl FnMut() -> f64 {
        let mut s = saat;
        let mut gleich = move || {
            // SplitMix64 (Vigna, gemeinfrei)
            s = s.wrapping_add(0x9E3779B97F4A7C15);
            let mut z = s;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        };
        move || (-2.0 * (1.0 - gleich()).ln()).sqrt() * (std::f64::consts::TAU * gleich()).cos()
    }

    /// Mitten der Herde in Punkten, 40 mm auseinander: 7 × 3 × 2, je Durchmesser sechs an verschiedenen Stellen
    fn orte() -> Vec<([f64; 3], usize)> {
        (0..42).map(|i| ([10.3 + 10.0 * (i % 7) as f64, 16.4 + 15.0 * (i / 7 % 3) as f64, 15.2 + 17.0 * (i / 21) as f64], (i + i / 7 * 2) % 7)).collect()
    }
    /// Durchmesser in mm; 0 ist eine leere Stelle zum Vergleich
    const GROSS: [f64; 7] = [0.0, 6.0, 8.0, 10.0, 13.0, 17.0, 22.0];

    /// Gleichmäßiger Körper mit SUV 2 in Luft und Kugeln mit dem `kontrast`-Fachen; `streu`: relative Streuung des Rauschens
    fn phantom(kontrast: f64, streu: f64, saat: u64) -> Vec<f32> {
        let [b, h, n] = MASSE;
        let mut v = vec![0f32; b * h * n];
        for (i, w) in v.iter_mut().enumerate() {
            let p = [i % b, i / b % h, i / b / h].map(|x| x as f64);
            if p[0] < 3.0 || p[1] < 4.0 || p[0] > 76.0 || p[1] > 59.0 {
                continue;
            }
            *w = 2.0;
            for (m, g) in orte() {
                // Anteil des Punkts in der Kugel, aus 4 × 4 × 4 Teilpunkten
                let fern = (0..3).map(|k| ((p[k] - m[k]) * MM[k]).powi(2)).sum::<f64>().sqrt();
                if fern > GROSS[g] / 2.0 + 4.0 {
                    continue;
                }
                let innen = (0..64).filter(|t| (0..3).map(|k| ((p[k] - m[k] + ((t >> (2 * k) & 3) as f64 - 1.5) / 4.0) * MM[k]).powi(2)).sum::<f64>() < (GROSS[g] / 2.0).powi(2)).count();
                *w += (2.0 * (kontrast - 1.0) * innen as f64 / 64.0) as f32;
            }
        }
        let v = gauss(MASSE, MM, &v, AUFLOESUNG);
        let mut z = zufall(saat);
        let r = gauss(MASSE, MM, &(0..v.len()).map(|_| z() as f32).collect::<Vec<_>>(), AUFLOESUNG);
        let s = (r.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / r.len() as f64).sqrt();
        v.iter().zip(&r).map(|(v, r)| v * (1.0 + (streu / s) as f32 * r)).collect()
    }

    /// Höchster Wert im Herd, sein Mittel je Durchmesser
    fn spitzen(v: &[f32]) -> [f64; 7] {
        let [b, h, n] = MASSE;
        let mut s = [0.0; 7];
        for (m, g) in orte() {
            let r = (GROSS[g] / 2.0).max(4.0) + 1.0;
            let k = (r / 4.0) as usize + 1;
            let [x, y, z] = m.map(|m| m as usize);
            let mut gross = 0f32;
            for (z, y, x) in (z.saturating_sub(k)..=(z + k + 1).min(n - 1)).flat_map(|z| (y - k..=(y + k + 1).min(h - 1)).flat_map(move |y| (x - k..=(x + k + 1).min(b - 1)).map(move |x| (z, y, x)))) {
                if [x, y, z].iter().zip(m).map(|(x, m)| ((*x as f64 - m) * 4.0).powi(2)).sum::<f64>() < r * r {
                    gross = gross.max(v[(z * h + y) * b + x]);
                }
            }
            s[g] += gross as f64 / 6.0;
        }
        s
    }

    /// Streuung im gleichmäßigen Teil, fern von Herden und Rand, relativ zum Mittel
    fn unruhe(v: &[f32]) -> f64 {
        let [b, h, n] = MASSE;
        let w: Vec<f64> = (0..b * h * n)
            .filter(|i| {
                let p = [i % b, i / b % h, i / b / h].map(|x| x as f64);
                (8.0..72.0).contains(&p[0]) && (9.0..55.0).contains(&p[1]) && (4.0..44.0).contains(&p[2]) && orte().iter().all(|(m, g)| *g == 0 || (0..3).map(|k| ((p[k] - m[k]) * 4.0).powi(2)).sum::<f64>().sqrt() > GROSS[*g] / 2.0 + 10.0)
            })
            .map(|i| v[i] as f64)
            .collect();
        let m = w.iter().sum::<f64>() / w.len() as f64;
        (w.iter().map(|x| (x - m).powi(2)).sum::<f64>() / w.len() as f64).sqrt() / m
    }

    /// Rauschspitzen im gleichmäßigen Teil je Liter, die ihre Umgebung (Mittel über gut 40 mm) um 30 % überragen: sehen aus wie Herde
    fn scheinherde(v: &[f32]) -> f64 {
        let [b, h, n] = MASSE;
        let grund = falte(MASSE, v, [&[1.0 / 11.0; 11]; 3], &AtomicBool::new(false));
        let (mut zahl, mut punkte) = (0, 0);
        for i in 0..b * h * n {
            let p = [i % b, i / b % h, i / b / h];
            let innen = (8..72).contains(&p[0]) && (9..55).contains(&p[1]) && (4..44).contains(&p[2]);
            if !innen || orte().iter().any(|(m, g)| *g != 0 && (0..3).map(|k| ((p[k] as f64 - m[k]) * 4.0).powi(2)).sum::<f64>().sqrt() < GROSS[*g] / 2.0 + 10.0) {
                continue;
            }
            punkte += 1;
            let spitze = (0..27).all(|k| v[i + k % 3 + k / 3 % 3 * b + k / 9 * b * h - 1 - b - b * h] <= v[i]);
            zahl += (spitze && v[i] > 1.3 * grund[i]) as usize;
        }
        zahl as f64 / (punkte as f64 * 64e-6)
    }

    fn nlm(v: &[f32], art: Art) -> Vec<f32> {
        verbessere(MASSE, MM, v, art, &AtomicBool::new(false), |_| ()).unwrap()
    }

    #[test]
    fn rauschen_sinkt_und_herde_bleiben() {
        let v = phantom(4.0, 0.1, 5);
        for (art, rest) in [(Art::LEICHT, 0.65), (Art::STARK, 0.45)] {
            let g = nlm(&v, art);
            assert!(unruhe(&g) < rest * unruhe(&v), "{} statt {}", unruhe(&g), unruhe(&v));
            for (g, (neu, alt)) in GROSS.iter().zip(spitzen(&g).iter().zip(spitzen(&v))) {
                assert!(*g < 10.0 || *neu > 0.97 * alt, "{g} mm: {neu} statt {alt}");
            }
            assert!(scheinherde(&g) <= scheinherde(&v) / 5.0);
        }
    }

    #[test]
    fn fehlende_werte_luft_und_abbruch() {
        let mut v = phantom(4.0, 0.1, 6);
        let luecke = (24 * 64 + 30) * 80 + 40;
        v[luecke] = f32::NAN;
        let g = nlm(&v, Art::STARK);
        assert!(g.iter().enumerate().all(|(i, w)| w.is_nan() == (i == luecke)));
        // Eine Lücke in gleichmäßiger Fläche macht ihre Nachbarn nicht dunkler
        let mut eben = vec![2f32; v.len()];
        eben[luecke] = f32::NAN;
        for g in [nlm(&eben, Art::STARK), vorschau(MASSE, MM, &eben, Art::STARK, &AtomicBool::new(false)).unwrap()] {
            assert!(g.iter().enumerate().all(|(i, w)| i == luecke || (w - 2.0).abs() < 1e-4));
        }
        assert!(verbessere(MASSE, MM, &v, Art::STARK, &AtomicBool::new(true), |_| ()).is_none());
        let luft = vec![0f32; v.len()];
        assert_eq!(nlm(&luft, Art::STARK), luft);
    }

    #[test]
    fn vorschau_beruhigt_und_laesst_herde() {
        let v = phantom(4.0, 0.1, 7);
        let g = vorschau(MASSE, MM, &v, Art::STARK, &AtomicBool::new(false)).unwrap();
        assert!(unruhe(&g) < 0.8 * unruhe(&v));
        for (g, (neu, alt)) in GROSS.iter().zip(spitzen(&g).iter().zip(spitzen(&v))) {
            assert!(*g < 10.0 || *neu > 0.97 * alt, "{g} mm: {neu} statt {alt}");
        }
        assert!(vorschau(MASSE, MM, &v, Art::STARK, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn feine_punkte_mit_luecken() {
        // SUV 2 mit einer Kugel (10 mm, SUV 10) in 2-mm-Punkten, Rauschen mit 6 mm Korn
        let (masse, mm) = ([64, 64, 40], [2.036, 2.036, 2.027]);
        // 4 / 2,036 ist knapp unter 2: Auch dann gilt jede zweite Stelle
        let mitte = (20 * 64 + 32) * 64 + 32;
        let rein: Vec<f32> = (0..64 * 64 * 40).map(|i| if [i % 64, i / 64 % 64, i / 4096].iter().zip([32.0, 32.0, 20.0]).map(|(x, m)| ((*x as f64 - m) * 2.0).powi(2)).sum::<f64>() <= 25.0 { 10.0 } else { 2.0 }).collect();
        let mut z = zufall(3);
        let r = gauss(masse, mm, &(0..rein.len()).map(|_| z() as f32).collect::<Vec<_>>(), 6.0);
        let s = (r.iter().map(|x| x * x).sum::<f32>() / r.len() as f32).sqrt();
        let v: Vec<f32> = gauss(masse, mm, &rein, 6.0).iter().zip(&r).map(|(v, r)| v * (1.0 + 0.1 / s * r)).collect();
        let g = verbessere(masse, mm, &v, Art::STARK, &AtomicBool::new(false), |_| ()).unwrap();
        // Ein Quader fern der Kugel
        let streuung = |v: &[f32]| {
            let w: Vec<f32> = (0..16 * 40 * 24).map(|i| v[((8 + i / 640) * 64 + 12 + i / 16 % 40) * 64 + 4 + i % 16]).collect();
            let m = w.iter().sum::<f32>() / w.len() as f32;
            (m, (w.iter().map(|x| (x - m).powi(2)).sum::<f32>() / w.len() as f32).sqrt())
        };
        let ((ma, sa), (mn, sn)) = (streuung(&v), streuung(&g));
        assert!(sn < 0.7 * sa, "{sn} statt {sa}");
        assert!((mn - ma).abs() < 0.03, "{mn} statt {ma}");
        assert!(g[mitte] > 0.97 * v[mitte], "{} statt {}", g[mitte], v[mitte]);
    }

    #[test]
    fn nur_mit_suv_in_jeder_schicht() {
        let (m, mm) = ([100, 100, 3], [4.0, 4.0, 3.0]);
        assert!(geeignet(&Ok(vec![0.1; 3]), m, mm).is_ok());
        for f in [Err("fehlt".into()), Ok(vec![0.1; 2]), Ok(vec![0.1, 0.0, 0.1]), Ok(vec![0.1, f64::NAN, 0.1]), Ok(vec![0.1, -0.1, 0.1])] {
            assert!(geeignet(&f, m, mm).is_err());
        }
        assert!(geeignet(&Ok(vec![0.1; 2]), [100, 100, 2], mm).is_err() && geeignet(&Ok(vec![0.1; 3]), [15, 100, 3], mm).is_err());
        for mm in [[1e-6; 3], [4.0, 4.0, 50.0], [f64::NAN; 3]] {
            assert!(geeignet(&Ok(vec![0.1; 3]), m, mm).is_err());
        }
        assert!(geeignet(&Ok(vec![0.1; 1000]), [400, 400, 1000], mm).is_err());
    }

    #[test]
    fn gauss_hat_seine_breite() {
        // Punktquelle, auch bei nicht würfelförmigen Punkten
        let (masse, mm) = ([41, 41, 41], [2.0, 2.0, 3.0]);
        let mut v = vec![0f32; 41 * 41 * 41];
        v[(20 * 41 + 20) * 41 + 20] = 1000.0;
        let g = gauss(masse, mm, &v, 8.0);
        assert!((g.iter().sum::<f32>() - 1000.0).abs() < 0.1);
        for (k, weiter) in [1, 41, 41 * 41].into_iter().enumerate() {
            let varianz: f64 = (0..41).map(|i| (g[(20 * 41 + 20) * 41 + 20 - 20 * weiter + i * weiter] as f64, (i as f64 - 20.0) * mm[k])).map(|(w, x)| w * x * x).sum::<f64>()
                / (0..41).map(|i| g[(20 * 41 + 20) * 41 + 20 - 20 * weiter + i * weiter] as f64).sum::<f64>();
            assert!((varianz.sqrt() * (8.0 * 2f64.ln()).sqrt() - 8.0).abs() < 0.2, "Achse {k}");
        }
    }

    #[test]
    #[ignore = "Tabelle für die Beurteilung, mit --nocapture"]
    fn tabelle() {
        type Weg = Box<dyn Fn(&[f32]) -> Vec<f32>>;
        let mit = |weit, spielraum, anteil, schutz| -> Weg { Box::new(move |v| nlm(v, Art { weit, spielraum, anteil, schutz })) };
        let wege: Vec<(&str, Weg)> = vec![
            ("Original", Box::new(|v| v.to_vec())),
            ("Gauß 4 mm", Box::new(|v| gauss(MASSE, MM, v, 4.0))),
            ("Gauß 6 mm", Box::new(|v| gauss(MASSE, MM, v, 6.0))),
            ("leicht", mit(12.0, 1.0, 0.6, Some([4.0, 7.0]))),
            ("stark", mit(12.0, 1.0, 1.0, Some([4.0, 7.0]))),
            ("ungeschützt", mit(12.0, 1.0, 1.0, None)),
            ("Schutz 3-5", mit(12.0, 1.0, 1.0, Some([3.0, 5.0]))),
            ("Schutz 6-10", mit(12.0, 1.0, 1.0, Some([6.0, 10.0]))),
        ];
        for streu in [0.1, 0.2] {
            for kontrast in [2.0, 4.0] {
                let faelle: Vec<Vec<f32>> = (1..=2).map(|s| phantom(kontrast, streu, s)).collect();
                println!("\nRauschen {:.0} %, Herd {kontrast}:1, höchster Wert im Herd gegen Original in % für {GROSS:?} mm (0 = leer)", streu * 100.0);
                let alt: Vec<_> = faelle.iter().map(|v| spitzen(v)).collect();
                for (name, f) in &wege {
                    let neu: Vec<_> = faelle.iter().map(|v| f(v)).collect();
                    let rausch = neu.iter().map(|v| unruhe(v)).sum::<f64>() / 2.0;
                    let teile: Vec<String> = (0..7).map(|g| format!("{:4.0}", 100.0 * neu.iter().map(|v| spitzen(v)[g]).sum::<f64>() / alt.iter().map(|a| a[g]).sum::<f64>())).collect();
                    println!("{name:20} Streuung {:4.1} %, Scheinherde {:5.1}/l  {}", rausch * 100.0, neu.iter().map(|v| scheinherde(v)).sum::<f64>() / 2.0, teile.join(" "));
                }
            }
        }
    }
}
