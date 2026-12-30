//! Misst, wie gut Bilder zwischen dicken CT-Schichten gelingen: Dünne Schichten werden zu 3 und 5 mm gemittelt, zurück-
//! gerechnet und mit der bekannten Wahrheit verglichen. Verfahren: gerade gemischt (linear, so rechnet `mpr.rs`), kubisch
//! (Keys 1981, a = -0,5), formbasiert (Grevera und Udupa 1996, stufenweise Abstandskarten), `zwischenlagen.rs` (neu) und
//! daraus nur der kubische Teil ohne Überschwingen (begrenzt).
//!
//! Aufruf: zwischenlagen [ZIELORDNER]                 künstliches Phantom, auf Wunsch mit Bildern
//!         zwischenlagen ORDNER ENDE_DER_SERIENKENNUNG [ZIELORDNER]   dünne CT-Serie; gibt nur Verhältnisse zu linear aus
//! Ein Zielordner bekommt Bilddaten: nur einen eigenen, geschützten nehmen und danach leeren.
use anyhow::{Context, Result, ensure};
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use temnora::{modell, volumen::Volumen, zwischenlagen};

/// Künstliches Volumen: 0,8 mm Bildpunkte, 1 mm Schichten
const MASSE: [usize; 3] = [200, 160, 75];
const MM: [f64; 3] = [0.8, 0.8, 1.0];
const NAMEN: [&str; 5] = ["linear", "kubisch", "formbasiert", "neu", "begrenzt"];

#[derive(Clone, Copy)]
struct Herd {
    ort: [f64; 3],
    r: f64,
    hu: f64,
}

/// Ort in mm zu einem Punkt, Mitte des Volumens bei null
fn ort(x: f64, y: f64, z: f64) -> [f64; 3] {
    let p = [x, y, z];
    std::array::from_fn(|k| (p[k] - (MASSE[k] as f64 - 1.0) / 2.0) * MM[k])
}

/// Abstand von einer schrägen Achse durch `p`; `winkel` gegen die Körperachse in Grad, `dreh` ihre Richtung in der Schicht
fn achse(q: [f64; 3], p: [f64; 3], winkel: f64, dreh: f64) -> f64 {
    let (s, c) = winkel.to_radians().sin_cos();
    let (sd, cd) = dreh.to_radians().sin_cos();
    let a = [s * cd, s * sd, c];
    let d: [f64; 3] = std::array::from_fn(|k| q[k] - p[k]);
    let l: f64 = (0..3).map(|k| d[k] * a[k]).sum();
    (0..3).map(|k| (d[k] - l * a[k]).powi(2)).sum::<f64>().sqrt()
}

/// HU ohne Herde: links Lunge mit Gefäßen, rechts Weichteile und Fett, dazu schräge Rippen und dünne Knochenplatten
fn anatomie(q: [f64; 3]) -> f64 {
    let [x, y, z] = q;
    // Rippen: 1,2 mm Rinde um Mark
    for (p, w, d) in [([-30.0, -48.0, 0.0], 60.0, 0.0), ([0.0, 50.0, 10.0], 50.0, 180.0), ([45.0, -45.0, -12.0], 65.0, 20.0)] {
        let r = achse(q, p, w, d);
        if r < 5.0 {
            return if r > 3.8 { 900.0 } else { 200.0 };
        }
    }
    // Dünne Platte, 1,5 mm, unter 45 Grad wie Schädelbasis oder Beckenschaufel
    if (x > 40.0) && ((x - 58.0 - z) / 2f64.sqrt()).abs() < 0.75 && y.abs() < 25.0 {
        return 1000.0;
    }
    // Zwerchfellkuppel: darunter Leber
    if (x + 42.0).powi(2) + y * y + (z + 55.0).powi(2) < 55.0f64.powi(2) {
        return 60.0;
    }
    if x < 0.0 {
        let gefaess = [([-20.0, -20.0, 0.0], 30.0, 90.0, 2.0), ([-50.0, 20.0, 10.0], 45.0, 0.0, 1.5), ([-40.0, -25.0, 15.0], 60.0, 200.0, 1.2), ([-15.0, 25.0, 5.0], 45.0, 120.0, 2.5)];
        return if gefaess.iter().any(|(p, w, d, r)| achse(q, *p, *w, *d) < *r) { 40.0 } else { -850.0 };
    }
    // Schräge Grenze zwischen Muskel und Fett
    if y > 12.0 + 0.7 * z { -100.0 } else { 45.0 }
}

struct Zufall(u64);
impl Zufall {
    fn gleich(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        (-2.0 * (1.0 - self.gleich()).ln()).sqrt() * (std::f64::consts::TAU * self.gleich()).cos()
    }
}

/// Mittel über jeden Punkt aus 3 × 3 × 4 Stellen, ohne Rauschen. `leer` ist das Phantom ohne Herde, falls schon gerechnet
fn phantom(herde: &[Herd], leer: Option<&[f32]>) -> Vec<f32> {
    let [b, h, n] = MASSE;
    let mut v = Vec::with_capacity(b * h * n);
    for (z, y, x) in (0..n).flat_map(|z| (0..h).flat_map(move |y| (0..b).map(move |x| (z, y, x)))) {
        let mitte = ort(x as f64, y as f64, z as f64);
        let nah: Vec<&Herd> = herde.iter().filter(|h| (0..3).all(|k| (h.ort[k] - mitte[k]).abs() < h.r + 1.0)).collect();
        if let (Some(l), true) = (leer, nah.is_empty()) {
            v.push(l[(z * h + y) * b + x]);
            continue;
        }
        let mut s = 0.0;
        for k in 0..36 {
            let q = ort(x as f64 + (k % 3) as f64 / 3.0 - 1.0 / 3.0, y as f64 + (k / 3 % 3) as f64 / 3.0 - 1.0 / 3.0, z as f64 + (k / 9) as f64 / 4.0 - 0.375);
            s += nah.iter().find(|h| (0..3).map(|k| (h.ort[k] - q[k]).powi(2)).sum::<f64>() < h.r * h.r).map_or_else(|| anatomie(q), |h| h.hu);
        }
        v.push((s / 36.0) as f32);
    }
    v
}

/// Je `k` dünne Schichten gemittelt, ohne Überlappung
fn dick(v: &[f32], je: usize, k: usize) -> Vec<f32> {
    v.chunks_exact(je * k).flat_map(|c| (0..je).map(|i| (0..k).map(|z| c[z * je + i]).sum::<f32>() / k as f32).collect::<Vec<_>>()).collect()
}

/// Was eine dicke Schicht genau an dieser Stelle gemessen hätte: das Beste, was ein Zwischenbild erreichen kann
fn dick_ueberall(v: &[f32], je: usize, k: usize) -> Vec<f32> {
    let n = v.len() / je;
    let mitte = |z: usize| z.clamp(k / 2, n - 1 - k / 2);
    (0..n).flat_map(|z| (0..je).map(move |i| (mitte(z), i))).map(|(z, i)| (z - k / 2..=z + k / 2).map(|z| v[z * je + i]).sum::<f32>() / k as f32).collect()
}

/// Vorzeichenbehafteter Abstand zum Rand der Fläche über `stufe`, innen positiv, höchstens 30 Punkte
fn abstand(bild: &[f32], b: usize, stufe: f32) -> Vec<f32> {
    let h = bild.len() / b;
    let mut d = [true, false].map(|innen| bild.iter().map(|w| if (*w > stufe) == innen { 30.0 } else { 0.0 }).collect::<Vec<f32>>());
    for d in &mut d {
        for i in (0..b * h).chain((0..b * h).rev()) {
            let (x, y) = ((i % b) as isize, (i / b) as isize);
            for (dx, dy, w) in [(-1, 0, 1.0), (1, 0, 1.0), (0, -1, 1.0), (0, 1, 1.0), (-1, -1, 1.414), (1, 1, 1.414), (-1, 1, 1.414), (1, -1, 1.414)] {
                let (x, y) = (x + dx, y + dy);
                if x >= 0 && y >= 0 && x < b as isize && y < h as isize {
                    d[i] = d[i].min(d[y as usize * b + x as usize] + w);
                }
            }
        }
    }
    d[0].iter().zip(&d[1]).map(|(i, a)| if *i > 0.0 { i - 0.5 } else { 0.5 - a }).collect()
}

/// Alle dünnen Schichten aus den dicken zurückgerechnet, je Verfahren
fn zurueck(masse: [usize; 3], mm: [f64; 3], grob: &[f32], k: usize, n_fein: usize, welche: &[usize]) -> Vec<Vec<f32>> {
    let [b, h, n] = masse;
    let je = b * h;
    let lage = |z: usize| ((z as f64 - (k as f64 - 1.0) / 2.0) / k as f64).clamp(0.0, n as f64 - 1.0);
    let schicht = |z: isize| &grob[z.clamp(0, n as isize - 1) as usize * je..][..je];
    welche
        .iter()
        .map(|art| match art {
            0 | 1 => (0..n_fein)
                .flat_map(|z| {
                    let p = lage(z);
                    let (u, t) = (p as isize, (p - p.floor()) as f32);
                    let g = if *art == 0 {
                        [0.0, 1.0 - t, t, 0.0]
                    } else {
                        [-0.5 * t + t * t - 0.5 * t.powi(3), 1.0 - 2.5 * t * t + 1.5 * t.powi(3), 0.5 * t + 2.0 * t * t - 1.5 * t.powi(3), -0.5 * t * t + 0.5 * t.powi(3)]
                    };
                    (0..je).map(|i| (0..4).map(|j| g[j] * schicht(u + j as isize - 1)[i]).sum()).collect::<Vec<f32>>()
                })
                .collect(),
            2 => {
                // Stufen von 30 HU; jede liefert ihren Anteil, wo der gemischte Abstand innen liegt
                let mut v = vec![-1000f32; je * n_fein];
                for stufe in (0..72).map(|s| -985.0 + 30.0 * s as f32) {
                    let karten: Vec<Vec<f32>> = grob.chunks_exact(je).map(|s| abstand(s, b, stufe)).collect();
                    for (z, v) in v.chunks_exact_mut(je).enumerate() {
                        let p = lage(z);
                        let (u, t) = (p as usize, (p - p.floor()) as f32);
                        let (a, c) = (&karten[u], &karten[(u + 1).min(n - 1)]);
                        v.iter_mut().zip(a.iter().zip(c)).for_each(|(v, (a, c))| *v += 30.0 * (a * (1.0 - t) + c * t + 0.5).clamp(0.0, 1.0));
                    }
                }
                v
            }
            4 => (0..n_fein)
                .flat_map(|z| (0..je).map(move |i| (z, i)))
                .map(|(z, i)| {
                    let u = (lage(z) as usize).min(n - 2);
                    zwischenlagen::kubisch(grob, masse, [(i % b) as f64, (i / b) as f64], u, lage(z) - u as f64) as f32
                })
                .collect(),
            _ => {
                let l = zwischenlagen::suche(masse, [mm[0], mm[1], mm[2] * k as f64], grob, &AtomicBool::new(false), |_, _| ()).unwrap();
                (0..n_fein).flat_map(|z| (0..je).map(move |i| (z, i))).map(|(z, i)| l.wert(grob, [(i % b) as f64, (i / b) as f64, lage(z)]) as f32).collect()
            }
        })
        .collect()
}

fn fehler(a: &[f32], b: &[f32], wo: &[bool]) -> f64 {
    let (s, n) = a.iter().zip(b).zip(wo).filter(|(_, w)| **w).fold((0.0, 0u64), |(s, n), ((a, b), _)| (s + (*a as f64 - *b as f64).powi(2), n + 1));
    (s / n.max(1) as f64).sqrt()
}

/// Kugeln an zufälligen Orten mit Abstand zueinander: in Lunge und Muskel, viele nahe an schrägen Strukturen
fn streue(z: &mut Zufall, r: f64) -> Vec<Herd> {
    let mut l: Vec<Herd> = Vec::new();
    for _ in 0..4000 {
        let q = [z.gleich() * 140.0 - 70.0, z.gleich() * 110.0 - 55.0, z.gleich() * 50.0 - 25.0];
        // Ganz in einem Gewebe, damit der Kontrast bekannt ist
        let rand: Vec<f64> = (0..26).map(|k| if k < 13 { k } else { k + 1 }).map(|k: i32| [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1]).map(|d| {
            let f = (r + 0.8) / (d.iter().map(|d| (d * d) as f64).sum::<f64>()).sqrt();
            anatomie(std::array::from_fn(|i| q[i] + d[i] as f64 * f))
        }).collect();
        let hu = match rand[0] {
            -850.0 => 40.0,
            45.0 => 125.0,
            _ => continue,
        };
        if rand.iter().all(|w| *w == rand[0]) && l.iter().all(|h| (0..3).map(|k| (h.ort[k] - q[k]).powi(2)).sum::<f64>() > (2.0 * r + 12.0).powi(2)) {
            l.push(Herd { ort: q, r, hu });
        }
    }
    l
}

fn mittel(l: &[f64]) -> f64 {
    l.iter().sum::<f64>() / l.len().max(1) as f64
}
fn stelle(l: &[f64], anteil: f64) -> f64 {
    let mut l = l.to_vec();
    l.sort_by(f64::total_cmp);
    l.get(((l.len() as f64 - 1.0) * anteil).round() as usize).copied().unwrap_or(f64::NAN)
}

fn pgm(ziel: &str, name: &str, b: usize, werte: &[f32], von: f32, bis: f32) -> Result<()> {
    let mut d = format!("P5 {b} {} 255\n", werte.len() / b).into_bytes();
    d.extend(werte.iter().map(|w| (((w - von) / (bis - von)).clamp(0.0, 1.0) * 255.0) as u8));
    Ok(std::fs::write(format!("{ziel}/{name}.pgm"), d)?)
}
fn koronar(v: &[f32], [b, h, _]: [usize; 3], y: usize) -> Vec<f32> {
    v.chunks_exact(b * h).rev().flat_map(|s| s[y * b..(y + 1) * b].to_vec()).collect()
}
fn geschuetzt(ziel: &str) -> Result<()> {
    #[cfg(unix)]
    ensure!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(ziel)?.permissions()) & 0o077 == 0, "Der Zielordner ist für andere lesbar");
    Ok(())
}

/// Zwei getrennte Herde (Ø 5 mm) in der Lunge, jeder nur in einer von zwei Nachbarschichten: Wie hell ist es auf halber
/// Höhe genau zwischen ihnen? Kein Verfahren kann das von einem schrägen Gefäß unterscheiden
fn getrennte_herde() {
    let m = [64, 64, 4];
    println!("Zwei getrennte Herde in Nachbarschichten, 5 mm: Helligkeit mitten dazwischen in % ihrer Stärke");
    for weg in [4.0f64, 6.0, 8.0, 10.0] {
        let grob: Vec<f32> = (0..64 * 64 * 4)
            .map(|i| {
                let (x, y, z) = ((i % 64) as f64 * 0.8, (i / 64 % 64) as f64 * 0.8, i / 4096);
                let mitte = match z {
                    1 => 25.6 - weg / 2.0,
                    2 => 25.6 + weg / 2.0,
                    _ => 1e3,
                };
                if (x - mitte).hypot(y - 25.6) < 2.5 { 40.0 } else { -850.0 }
            })
            .collect();
        let l = zwischenlagen::suche(m, [0.8, 0.8, 5.0], &grob, &AtomicBool::new(false), |_, _| ()).unwrap();
        let gerade = (grob[(64 + 32) * 64 + 32] + grob[(128 + 32) * 64 + 32]) / 2.0;
        println!("  {weg} mm versetzt: linear {:.0}, neu {:.0}", (gerade + 850.0) / 8.9, (l.wert(&grob, [32.0, 32.0, 1.5]) + 850.0) / 8.9);
    }
}

fn kuenstlich(ziel: Option<&str>) -> Result<()> {
    getrennte_herde();
    let [b, h, n] = MASSE;
    let je = b * h;
    let leer = phantom(&[], None);
    let mut z = Zufall(77);
    let rauschen: Vec<f32> = (0..je * n).map(|_| 30.0 * z.normal() as f32).collect();
    let mit = |v: &[f32]| -> Vec<f32> { v.iter().zip(&rauschen).map(|(v, r)| v + r).collect() };
    for k in [3usize, 5] {
        let m = [b, h, n / k];
        let soll = dick_ueberall(&leer, je, k);
        // Kanten in Schichtrichtung: dort, wo sich das Sollbild über eine dicke Schicht um mehr als 50 HU ändert. Ohne Enden
        let kante: Vec<bool> = (0..je * n).map(|i| (k..n - k).contains(&(i / je)) && (soll[i + je * (k / 2 + 1)] - soll[i - je * (k / 2 + 1)]).abs() > 50.0).collect();
        let knochen: Vec<bool> = (0..je * n).map(|i| (k..n - k).contains(&(i / je)) && leer[i] > 500.0).collect();
        let ruhig: Vec<bool> = (0..je * n).map(|i| (k..n - k).contains(&(i / je)) && !kante[i]).collect();
        let laut: Vec<f32> = leer.iter().zip(&rauschen).map(|(v, r)| v + 3.0 * r).collect();
        let laut = zurueck(m, MM, &dick(&laut, je, k), k, n, &[0, 3]);
        println!("\n{k} mm, dreifaches Rauschen: Fehler an Kanten (Soll dick) linear {:.1}, neu {:.1} HU; sonst {:.1} und {:.1}", fehler(&laut[0], &soll, &kante), fehler(&laut[1], &soll, &kante), fehler(&laut[0], &soll, &ruhig), fehler(&laut[1], &soll, &ruhig));
        let alle = zurueck(m, MM, &dick(&mit(&leer), je, k), k, n, &[0, 1, 2, 3, 4]);
        println!("\n{k} mm: mittlerer quadratischer Fehler in HU");
        println!("{:12} {:>16} {:>16} {:>16} {:>14}", "", "Kanten, Soll dick", "Kanten, Soll dünn", "Knochen, dick", "sonst, dick");
        for (name, v) in NAMEN.iter().zip(&alle) {
            println!("{name:12} {:16.1} {:16.1} {:16.1} {:14.1}", fehler(v, &soll, &kante), fehler(v, &leer, &kante), fehler(v, &soll, &knochen), fehler(v, &soll, &ruhig));
        }
        println!("{:12} {:16.1} {:16.1}", "dick überall", 0.0, fehler(&soll, &leer, &kante));
        if let Some(ziel) = ziel {
            for y in [20, 80, 142] {
                for (name, v) in NAMEN.iter().zip(&alle).chain([(&"soll", &soll), (&"duenn", &leer)]) {
                    pgm(ziel, &format!("{k}mm-y{y}-{name}"), b, &koronar(v, MASSE, y), -1000.0, 700.0)?;
                }
            }
        }
        let weg = zurueck(m, MM, &dick(&leer, je, k), k, n, &[0, 1, 2, 3, 4]);
        for r in [1.5, 2.5, 4.0] {
            let mut werte: Vec<Herdwerte> = (0..5).map(|_| Herdwerte::default()).collect();
            for saat in 11..=13u64 {
                let herde = streue(&mut Zufall(saat * 1000 + (r * 10.0) as u64), r);
                let voll = phantom(&herde, Some(&leer));
                let soll_mit = dick_ueberall(&voll, je, k);
                // Ohne Rauschen, damit nur das Verfahren zählt. Formbasiert ist langsam und steht nach einer Saat fest
                let welche: &[usize] = if saat == 11 { &[0, 1, 2, 3, 4] } else { &[0, 1, 3, 4] };
                let da = zurueck(m, MM, &dick(&voll, je, k), k, n, welche);
                let gerade = da[0].clone();
                for (a, da) in welche.iter().zip(&da) {
                    herde.iter().for_each(|h| werte[*a].miss(h, k, [&soll, &soll_mit], [&weg[*a], da, &gerade]));
                }
            }
            println!("Herde Ø {} mm: Zahl | sichtbar im Kern %: Mittel / schwächstes Zwanzigstel / kleinster | unter halb (davon Lunge) | Geist daneben %: Mittel / stärkstes Zwanzigstel / größter | doppelt", 2.0 * r);
            for (name, w) in NAMEN.iter().zip(&werte) {
                let (a, g) = (&w.kern, &w.geist);
                let lunge: Vec<f64> = a.iter().zip(&w.lunge).filter(|(_, l)| **l).map(|(a, _)| *a).collect();
                println!(
                    "{name:12} {:4} | {:4.0} / {:3.0} / {:3.0} | {:3} ({:2}) | {:4.0} / {:3.0} / {:3.0} | {:3}",
                    a.len(), mittel(a), stelle(a, 0.05), stelle(a, 0.0), a.iter().filter(|a| **a < 50.0).count(), lunge.iter().filter(|a| **a < 50.0).count(), mittel(g), stelle(g, 0.95), stelle(g, 1.0), w.doppelt
                );
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Herdwerte {
    kern: Vec<f64>,
    lunge: Vec<bool>,
    geist: Vec<f64>,
    doppelt: usize,
}

impl Herdwerte {
    /// Kern: wo der Herd im Sollbild mindestens halb so stark ist wie an seiner stärksten Stelle; dort sein Anteil im
    /// gerechneten Bild. Geist: Helles bis 5 mm daneben, das weder ohne den Herd noch beim geraden Mischen da ist, in Teilen
    /// seiner Stärke.
    /// Doppelt: Entlang der Körperachse zwei Gipfel mit einem Tal darunter von weniger als 70 %
    fn miss(&mut self, herd: &Herd, k: usize, [soll, soll_mit]: [&[f32]; 2], [weg, da, gerade]: [&[f32]; 3]) {
        let [b, h, _] = MASSE;
        let c: [f64; 3] = std::array::from_fn(|i| herd.ort[i] / MM[i] + (MASSE[i] as f64 - 1.0) / 2.0);
        let w = [((herd.r + 5.0) / MM[0]) as usize, ((herd.r + 5.0) / MM[1]) as usize, herd.r as usize + k + 1];
        let kasten: [std::ops::Range<usize>; 3] = std::array::from_fn(|i| (c[i] as usize).saturating_sub(w[i])..(c[i] as usize + w[i] + 1).min(MASSE[i]));
        let punkte: Vec<Vec<usize>> = kasten[2].clone().map(|z| kasten[1].clone().flat_map(|y| kasten[0].clone().map(move |x| (z * h + y) * b + x)).collect()).collect();
        let stark = |i: usize| (soll_mit[i] - soll[i]) as f64;
        let hoechste = punkte.iter().flatten().map(|i| stark(*i)).fold(0.0, f64::max);
        let kern: Vec<usize> = punkte.iter().flatten().copied().filter(|i| stark(*i) >= 0.5 * hoechste).collect();
        self.kern.push(kern.iter().map(|i| (da[*i] - soll[*i]) as f64).sum::<f64>() / kern.iter().map(|i| stark(*i)).sum::<f64>() * 100.0);
        self.lunge.push(herd.hu < 100.0);
        self.geist.push(punkte.iter().flatten().filter(|i| stark(**i) < 0.05 * hoechste).map(|i| (da[*i] - weg[*i].max(gerade[*i])) as f64).fold(0.0, f64::max) / hoechste * 100.0);
        // Nur in der Säule über dem Herd, sonst zählten Änderungen an Nachbarn
        let saeule: Vec<f64> = kasten[2].clone().map(|z| (0..9).map(|q| (z * h + c[1].round() as usize + q / 3 - 1) * b + c[0].round() as usize + q % 3 - 1).map(|i| (da[i] - soll[i]) as f64).sum::<f64>() / 9.0).collect();
        let gipfel = saeule.iter().copied().fold(0.0, f64::max);
        self.doppelt += (0..saeule.len()).any(|m| {
            let (o, u) = (saeule[..m].iter().copied().fold(0.0, f64::max), saeule[m..].iter().copied().fold(0.0, f64::max));
            saeule[m] < 0.7 * o.min(u) && o.min(u) > 0.3 * gipfel
        }) as usize;
    }
}

fn aus_serie(ordner: &str, kennung: &str, ziel: Option<&str>) -> Result<()> {
    let nie = AtomicBool::new(false);
    let (serien, _) = modell::lies_pfade(&[ordner.into()], &nie, |_, _| {});
    let s = serien.iter().find(|s| s.uid.ends_with(kennung)).context("Serie nicht gefunden")?;
    let v = Volumen::lade(s, &nie, |_, _| {})?;
    ensure!(v.einheit == "HU" && v.gitter.schritt[2] <= 1.5, "Gebraucht wird eine CT-Serie mit höchstens 1,5 mm Schichtabstand");
    let je = v.masse[0] * v.masse[1];
    for k in [3usize, 5] {
        let n = v.masse[2] / k;
        let werte = &v.werte[..n * k * je];
        let (m, grob) = ([v.masse[0], v.masse[1], n], dick(werte, je, k));
        let soll = dick_ueberall(werte, je, k);
        let kante: Vec<bool> = (0..werte.len()).map(|i| (k..n * k - k).contains(&(i / je)) && (soll[i + je * (k / 2 + 1)] - soll[i - je * (k / 2 + 1)]).abs() > 100.0).collect();
        let sonst: Vec<bool> = (0..werte.len()).map(|i| (k..n * k - k).contains(&(i / je)) && !kante[i] && soll[i] > -900.0).collect();
        let t = Instant::now();
        let l = zwischenlagen::suche(m, [v.gitter.schritt[0], v.gitter.schritt[1], v.gitter.schritt[2] * k as f64], &grob, &nie, |_, _| ()).context("abgebrochen")?;
        let zeit = t.elapsed().as_secs_f64();
        let alle = zurueck(m, v.gitter.schritt, &grob, k, n * k, &[0, 1, 3, 4]);
        // Ein Schnitt mit 512 × 512 Punkten in einem Faden, so wie ihn die MPR abtastet
        let dauer = |f: &dyn Fn([f64; 3]) -> f64| {
            let t = Instant::now();
            let s: f64 = (0..512 * 512).map(|i| f([(i % 512) as f64 * (m[0] - 1) as f64 / 511.0, m[1] as f64 / 2.0, (i / 512) as f64 * (n - 1) as f64 / 511.0])).sum();
            std::hint::black_box(s);
            t.elapsed().as_secs_f64() * 1000.0
        };
        let kub = dauer(&|i| {
            let z = (i[2] as usize).min(n - 2);
            zwischenlagen::kubisch(&grob, m, [i[0], i[1]], z, i[2] - z as f64)
        });
        println!("je {k} Schichten zusammengefasst: Suche {:.2} s je Zwischenraum; Schnitt 512 × 512: begrenzt {kub:.0} ms, neu {:.0} ms", zeit / (n - 1) as f64, dauer(&|i| l.wert(&grob, i)));
        for (name, w) in ["linear", "kubisch", "neu", "begrenzt"].iter().zip(&alle) {
            let r = |soll: &[f32], wo: &[bool]| fehler(w, soll, wo) / fehler(&alle[0], soll, wo) * 100.0;
            println!("{name:9} Fehler gegen linear: Kanten (Soll dick) {:.0} %, Kanten (Soll dünn) {:.0} %, sonst (Soll dick) {:.0} %", r(&soll, &kante), r(werte, &kante), r(&soll, &sonst));
        }
        if let Some(ziel) = ziel {
            for y in [m[1] * 45 / 100, m[1] * 60 / 100] {
                for (name, w) in ["linear", "kubisch", "neu", "begrenzt"].iter().zip(&alle).chain([(&"soll", &soll)]) {
                    pgm(ziel, &format!("{k}-y{y}-{name}"), m[0], &koronar(w, m, y), -1000.0, 700.0)?;
                }
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let ziel = match a[..] {
        [z] | [_, _, z] => Some(z),
        _ => None,
    };
    ziel.map(geschuetzt).transpose()?;
    match a[..] {
        [ordner, kennung] | [ordner, kennung, _] => aus_serie(ordner, kennung, ziel),
        _ => kuenstlich(ziel),
    }
}
