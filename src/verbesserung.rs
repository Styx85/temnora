//! CT für die Anzeige verbessern: `verbessere` mindert Rauschen und Streifen, `schaerfe` hebt Kanten an. Das Original bleibt, wie es ist: Messwerte, VOI und SUV
//! kommen nie aus diesem Ergebnis.
//!
//! Rauschminderung: nicht-lokale Mittel (Buades, Coll, Morel, <https://www.ipol.im/pub/art/2011/bcm_nlm/>), Stärke nach dem
//! örtlichen Rauschen wie bei Li u. a., Med Phys 2014, <https://doi.org/10.1118/1.4851635>. Eigene Umsetzung ohne fremden
//! Code. Anders als dort kommt das örtliche Rauschen aus der Differenz benachbarter Schichten: Streifen durch zu wenige
//! Photonen sehen in jeder Schicht anders aus und zählen so als Rauschen, durchgehende Anatomie nicht.
//!
//! Jeder Wert ist ein gewichtetes Mittel echter Werte aus der nächsten Umgebung (`Art::weit`). Werte, die dort nicht
//! vorkommen, können nicht entstehen. Schwache kleine Herde können aber blasser werden.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Vergleichsfläche: so viele Punkte nach jeder Seite, in der Schicht
const FLECK: usize = 2;
/// Kachel der Rauschmessung in Punkten
const KACHEL: usize = 16;
/// Weichteile und Fett; nur dort ist die Differenz zweier Schichten vor allem Rauschen
const WEICH: std::ops::RangeInclusive<f32> = -200.0..=200.0;
/// Darunter ist Luft neben dem Körper oder in den Atemwegen
const LUFT: f32 = -900.0;
/// Steht für fehlende Werte: keinem echten Wert ähnlich
const FEHLT: f32 = -1e6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Staerke {
    #[default]
    Leicht,
    Stark,
}

/// Einstellung des Filters
#[derive(Debug, Clone, Copy)]
struct Art {
    /// Wie viel Unterschied über das Rauschen hinaus noch mitgemittelt wird, in Teilen der Rauschvarianz
    spielraum: f32,
    /// Suchbereich in Punkten nach jeder Seite: Zeile, Spalte, Schicht
    weit: [usize; 3],
    /// Nur jeder wievielte Punkt davon verglichen wird
    sprung: [usize; 3],
    /// Anteil des geglätteten Bildes; der Rest ist Original
    anteil: f32,
}

impl Staerke {
    fn art(self, schritt: [f64; 3]) -> Art {
        // Weiter gesucht wird das Bild am Phantom glatter, kleine schwache Herde verlieren aber mehr (Test `tabelle`).
        // Entlang der Zeile weniger: Dort laufen die Streifen, und ihre Werte gleichen sich nicht aus
        // Bei feineren Voxeln mit Lücken: Benachbarte Punkte rauschen dort ohnehin ähnlich, und der Aufwand bliebe sonst
        // nicht gleich, sondern wüchse mit jeder Richtung
        let (mm, hoechstens) = ([2.5, 5.0, 5.0], [2, 4, 2]);
        let punkte: [f64; 3] = std::array::from_fn(|k| (mm[k] / schritt[k]).round().max(1.0));
        let sprung = std::array::from_fn(|k| ((punkte[k] / hoechstens[k] as f64 - 0.01).round() as usize).max(1));
        let weit = std::array::from_fn(|k| (punkte[k] as usize).min(hoechstens[k]));
        match self {
            Staerke::Leicht => Art { spielraum: 0.5, weit, sprung, anteil: 0.6 },
            Staerke::Stark => Art { spielraum: 0.5, weit, sprung, anteil: 1.0 },
        }
    }
}

/// Warum sich ein Volumen nicht eignet
pub fn geeignet(einheit: &str, masse: [usize; 3]) -> Result<(), &'static str> {
    if einheit != "HU" {
        return Err("Rauschminderung gibt es nur für CT in HU");
    }
    if masse[2] < 3 || masse[0] < KACHEL || masse[1] < KACHEL {
        return Err("Zu wenige Schichten oder Bildpunkte, um das Rauschen zu messen");
    }
    Ok(())
}

/// Örtliches Rauschen (Standardabweichung) je Kachel einer Schicht
struct Rauschen {
    breite: usize,
    hoehe: usize,
    s: Vec<f32>,
}

impl Rauschen {
    fn miss(masse: [usize; 3], werte: &[f32], z: usize) -> Self {
        let [b, h, n] = masse;
        let bild = |z: usize| &werte[z * b * h..(z + 1) * b * h];
        // Am Ende des Volumens die Schicht daneben: Dort fehlt ein Nachbar
        let m = z.clamp(1, n - 2);
        let (davor, mitte, danach) = (bild(m - 1), bild(m), bild(m + 1));
        let (breite, hoehe) = (b.div_ceil(KACHEL), h.div_ceil(KACHEL));
        let mut s = vec![f32::NAN; breite * hoehe];
        let mut d = Vec::with_capacity(4 * KACHEL * KACHEL);
        for (k, s) in s.iter_mut().enumerate() {
            // Doppelt so groß wie die Kachel, damit einzelne Kanten nicht zählen
            let grenzen = |i: usize, ende: usize| ((i * KACHEL).saturating_sub(KACHEL / 2), ((i + 1) * KACHEL + KACHEL / 2).min(ende));
            let ((x0, x1), (y0, y1)) = (grenzen(k % breite, b), grenzen(k / breite, h));
            d.clear();
            for y in y0..y1 {
                for i in y * b + x0..y * b + x1 {
                    let (u, w, o) = (davor[i], mitte[i], danach[i]);
                    if [u, w, o].iter().all(|w| WEICH.contains(w)) {
                        d.push((w - (u + o) / 2.0).abs());
                    }
                }
            }
            if d.len() >= KACHEL * KACHEL {
                let mitte = d.len() / 2;
                let median = *d.select_nth_unstable_by(mitte, f32::total_cmp).1;
                // 1,4826: Median der Beträge zu Standardabweichung bei Normalverteilung; die Differenz hat Varianz 1 + 2/4
                *s = median * 1.4826 / 1.5f32.sqrt();
            }
        }
        // Lunge, Knochen, Rand: der kleinste gemessene Wert der Schicht, also eher zu wenig glätten
        let klein = s.iter().copied().filter(|s| s.is_finite()).fold(f32::INFINITY, f32::min);
        let klein = if klein.is_finite() { klein } else { 0.0 };
        s.iter_mut().filter(|s| !s.is_finite()).for_each(|s| *s = klein);
        Rauschen { breite, hoehe, s }
    }

    /// Varianz an jedem Punkt, zwischen den Kachelmitten gerade verbunden
    fn varianz(&self, b: usize, h: usize) -> Vec<f32> {
        let lage = |i: usize, n: usize| {
            let p = ((i as f32 + 0.5) / KACHEL as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let u = (p as usize).min(n.saturating_sub(2));
            (u, (u + 1).min(n - 1), p - u as f32)
        };
        let spalten: Vec<_> = (0..b).map(|x| lage(x, self.breite)).collect();
        let mut v = Vec::with_capacity(b * h);
        for y in 0..h {
            let (o, u, f) = lage(y, self.hoehe);
            for &(l, r, g) in &spalten {
                let zeile = |y: usize| self.s[y * self.breite + l] * (1.0 - g) + self.s[y * self.breite + r] * g;
                let s = zeile(o) * (1.0 - f) + zeile(u) * f;
                v.push(s * s);
            }
        }
        v
    }
}

/// Summe über ein Fenster von ±FLECK in einer Zeile; außerhalb zählt der Rand
fn zeilensumme(ein: &[f32], aus: &mut [f32]) {
    let n = ein.len();
    let innen = FLECK..n.saturating_sub(FLECK).max(FLECK);
    for x in (0..n).filter(|x| !innen.contains(x)) {
        aus[x] = (0..=2 * FLECK).map(|k| ein[(x + k).saturating_sub(FLECK).min(n - 1)]).sum();
    }
    if innen.is_empty() {
        return;
    }
    let aus = &mut aus[innen];
    aus.fill(0.0);
    for k in 0..=2 * FLECK {
        aus.iter_mut().zip(&ein[k..]).for_each(|(a, e)| *a += e);
    }
}

/// Kleinster Bereich mit dem ganzen Körper: Spalten und Zeilen. Luft ringsum zu glätten kostet nur Zeit
fn koerper(bild: &[f32], b: usize, h: usize) -> [std::ops::Range<usize>; 2] {
    let (mut x, mut y) = (b..0, h..0);
    for (j, zeile) in bild.chunks(b).enumerate() {
        if let Some(l) = zeile.iter().position(|w| *w > LUFT) {
            let r = zeile.iter().rposition(|w| *w > LUFT).unwrap_or(l);
            (x, y) = (x.start.min(l)..x.end.max(r + 1), y.start.min(j)..j + 1);
        }
    }
    let rand = |r: std::ops::Range<usize>, n: usize| r.start.saturating_sub(FLECK)..(r.end + FLECK).min(n);
    if x.is_empty() { [0..0, 0..0] } else { [rand(x, b), rand(y, h)] }
}

/// Eine Schicht glätten; `aus` enthält schon das Original
fn schicht(masse: [usize; 3], werte: &[f32], rauschen: &[Rauschen], z: usize, art: Art, aus: &mut [f32]) {
    let [b, h, n] = masse;
    let sauber = |z: usize| -> Vec<f32> { werte[z * b * h..(z + 1) * b * h].iter().map(|w| if w.is_finite() { *w } else { FEHLT }).collect() };
    let (hier, v0) = (sauber(z), rauschen[z].varianz(b, h));
    let [kx, ky] = koerper(&hier, b, h);
    let anzahl = ((2 * FLECK + 1) * (2 * FLECK + 1)) as f32;
    let (mut summe, mut gewicht) = (vec![0f32; b * h], vec![0f32; b * h]);
    let (mut roh, mut zeilen) = (vec![0f32; b], vec![0f32; b * h]);
    let [vx, vy, vz] = std::array::from_fn(|k| {
        let (w, s) = (art.weit[k] as isize, art.sprung[k] as isize);
        (-w..=w).map(move |i| i * s)
    });
    for dz in vz {
        let Some(zq) = z.checked_add_signed(dz).filter(|z| *z < n) else { continue };
        let (dort, v1) = (sauber(zq), rauschen[zq].varianz(b, h));
        // Punkte des Körpers, deren Gegenüber im Bild liegt
        let bereich = |k: &std::ops::Range<usize>, d: isize, n: usize| k.start.max((-d).max(0) as usize)..k.end.min((n as isize - d.max(0)).max(0) as usize);
        for dy in vy.clone() {
            let ys = bereich(&ky, dy, h);
            for dx in vx.clone() {
                let xs = bereich(&kx, dx, b);
                if xs.is_empty() || ys.is_empty() {
                    continue;
                }
                let breite = xs.len();
                let quelle = |y: usize| {
                    let q = ((y as isize + dy) * b as isize + xs.start as isize + dx) as usize;
                    q..q + breite
                };
                for y in ys.clone() {
                    for ((r, a), c) in roh.iter_mut().zip(&hier[y * b + xs.start..y * b + xs.end]).zip(&dort[quelle(y)]) {
                        *r = (a - c) * (a - c);
                    }
                    zeilensumme(&roh[..breite], &mut zeilen[y * b..y * b + breite]);
                }
                for y in ys.clone() {
                    let r = &mut roh[..breite];
                    r.fill(0.0);
                    for k in 0..=2 * FLECK {
                        let q = (y + k).saturating_sub(FLECK).clamp(ys.start, ys.end - 1) * b;
                        r.iter_mut().zip(&zeilen[q..q + breite]).for_each(|(r, s)| *r += s);
                    }
                    let (p, q) = (y * b + xs.start..y * b + xs.end, quelle(y));
                    let ziel = summe[p.clone()].iter_mut().zip(&mut gewicht[p.clone()]);
                    let v = v0[p].iter().zip(&v1[q.clone()]);
                    for (((d, (v0, v1)), c), (s, g)) in r.iter().zip(v).zip(&dort[q]).zip(ziel) {
                        // Zwei gleiche Flecken unterscheiden sich im Mittel um die Summe ihrer Varianzen
                        let var = v0 + v1 + 1e-6;
                        let zuviel = d / anzahl - var;
                        let zuviel = if zuviel > 0.0 { zuviel } else { 0.0 };
                        let w = 1.0 - zuviel / (art.spielraum * var);
                        let w = if w > 0.0 { w * w } else { 0.0 };
                        *s += w * c;
                        *g += w;
                    }
                }
            }
        }
    }
    // Ohne Gewicht (außerhalb des Körpers) und wo ein Wert fehlt, bleibt das Original
    for (((a, s), g), w) in aus.iter_mut().zip(&summe).zip(&gewicht).zip(&hier) {
        if *g > 0.0 && *w != FEHLT {
            *a += art.anteil * (s / g - *a);
        }
    }
}

/// Nachbarn für `glaette_schnell`: Spalte, Zeile, Schicht
const NAH: [[isize; 3]; 16] = [
    [-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, -2, 0], [0, 2, 0], [-1, -1, 0], [1, 1, 0], [-1, 1, 0], [1, -1, 0],
    [0, 0, -1], [0, 0, 1], [0, -1, -1], [0, 1, -1], [0, -1, 1], [0, 1, 1],
];

/// Grobe Rauschminderung, bis `verbessere` fertig ist: Mittel aus den direkten Nachbarn, die sich höchstens um das örtliche
/// Rauschen unterscheiden. Kanten bleiben, Streifen und Flecken über mehrere Punkte auch.
pub fn glaette_schnell(masse: [usize; 3], werte: &[f32], staerke: Staerke, abbruch: &AtomicBool) -> Option<Vec<f32>> {
    let [b, h, n] = masse;
    let anteil = if staerke == Staerke::Leicht { 0.6 } else { 1.0 };
    let mut aus = werte.to_vec();
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let offen = std::sync::Mutex::new(aus.chunks_mut(b * h).enumerate());
    std::thread::scope(|s| {
        for _ in 0..faeden {
            s.spawn(|| {
                let (mut summe, mut gewicht) = (vec![0f32; b], vec![0f32; b]);
                while !abbruch.load(Ordering::Relaxed) {
                    let Some((z, aus)) = offen.lock().unwrap_or_else(|e| e.into_inner()).next() else { break };
                    // Differenz zweier Punkte: doppelte Varianz; ab dem Dreifachen ihrer Streuung zählt ein Nachbar nicht mehr
                    let grenze: Vec<f32> = Rauschen::miss(masse, werte, z).varianz(b, h).into_iter().map(|v| 1.0 / (18.0 * v + 1e-6)).collect();
                    for y in 2..h.saturating_sub(2) {
                        let zeile = |z: usize, y: usize| &werte[(z * h + y) * b..(z * h + y + 1) * b];
                        let (hier, g) = (&zeile(z, y)[1..b - 1], &grenze[y * b + 1..(y + 1) * b - 1]);
                        summe.fill(0.0);
                        gewicht.fill(1.0);
                        for [dx, dy, dz] in NAH {
                            let Some(zq) = z.checked_add_signed(dz).filter(|z| *z < n) else { continue };
                            let dort = &zeile(zq, y.wrapping_add_signed(dy))[1usize.wrapping_add_signed(dx)..];
                            for (((s, w), (a, q)), g) in summe.iter_mut().zip(&mut gewicht).zip(hier.iter().zip(dort)).zip(g) {
                                let d = q - a;
                                let k = 1.0 - d * d * g;
                                // Ohne Wert ist der Vergleich falsch, der Nachbar zählt dann nicht
                                let k = if k > 0.0 { k } else { 0.0 };
                                *s += if k > 0.0 { k * d } else { 0.0 };
                                *w += k;
                            }
                        }
                        for ((a, s), w) in aus[y * b + 1..(y + 1) * b - 1].iter_mut().zip(&summe).zip(&gewicht) {
                            *a += anteil * s / w;
                        }
                    }
                }
            });
        }
    });
    (!abbruch.load(Ordering::Relaxed)).then_some(aus)
}

/// Geglättete Fassung nur für die Anzeige. `schritt` ist der Abstand der Punkte in mm. None nach Abbruch. Ob sich das Volumen eignet, vorher mit `geeignet` prüfen.
/// `fortschritt` bekommt (fertig, gesamt) und läuft in Arbeitsfäden.
pub fn verbessere(
    masse: [usize; 3],
    schritt: [f64; 3],
    werte: &[f32],
    staerke: Staerke,
    abbruch: &AtomicBool,
    fortschritt: impl Fn(usize, usize) + Sync,
) -> Option<Vec<f32>> {
    glaette(masse, werte, staerke.art(schritt), abbruch, fortschritt)
}

fn glaette(masse: [usize; 3], werte: &[f32], art: Art, abbruch: &AtomicBool, fortschritt: impl Fn(usize, usize) + Sync) -> Option<Vec<f32>> {
    let [b, h, n] = masse;
    let mut aus = werte.to_vec();
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let mut rauschen: Vec<Option<Rauschen>> = (0..n).map(|_| None).collect();
    std::thread::scope(|s| {
        for (teil, r) in rauschen.chunks_mut(n.div_ceil(faeden)).enumerate() {
            s.spawn(move || {
                for (k, r) in r.iter_mut().enumerate() {
                    if !abbruch.load(Ordering::Relaxed) {
                        *r = Some(Rauschen::miss(masse, werte, teil * n.div_ceil(faeden) + k));
                    }
                }
            });
        }
    });
    // Nach Abbruch fehlen welche
    let rauschen: Vec<Rauschen> = rauschen.into_iter().collect::<Option<_>>()?;
    let fertig = AtomicUsize::new(0);
    let offen = std::sync::Mutex::new(aus.chunks_mut(b * h).enumerate());
    std::thread::scope(|s| {
        for _ in 0..faeden {
            s.spawn(|| {
                while !abbruch.load(Ordering::Relaxed) {
                    let Some((z, aus)) = offen.lock().unwrap_or_else(|e| e.into_inner()).next() else { break };
                    schicht(masse, werte, &rauschen, z, art, aus);
                    fortschritt(fertig.fetch_add(1, Ordering::Relaxed) + 1, n);
                }
            });
        }
    });
    (!abbruch.load(Ordering::Relaxed)).then_some(aus)
}

/// Kantenanhebung wie bei einem schärferen Rekonstruktionskern, für Knochenfenster aus Weichteilserien
const KANTE_MM: f64 = 1.0;
const KANTE_STAERKE: f32 = 3.0;
/// Überschwingen über die Werte der direkten Nachbarn: höchstens dieser Teil ihrer Spanne und höchstens so viele HU. Diese
/// Grenze bestimmt, wie kräftig es wirkt; mehr Stärke allein ändert an Bälkchen nichts
const SAUM: (f32, f32) = (0.7, 200.0);
/// Nach unten neben Weichteil: Mehr zöge im Weichteilfenster eine schwarze Linie um den Knochen
const SAUM_DUNKEL: (f32, f32) = (0.3, 100.0);
/// Nur wo Knochen oder Kalk dabei ist: ab dem ersten Wert in der direkten Nachbarschaft beginnend, ab dem zweiten ganz.
/// Sonst bekämen Haut, Pleura und Luftwege einen hellen Saum, der im Weichteil- und Lungenfenster wie ein Befund aussieht
const KNOCHEN: [f32; 2] = [150.0, 250.0];

/// Hebt Kanten an Knochen und Kalk in jeder Schicht an (Unscharfmaskierung auf den HU-Werten), nur für die Anzeige. `original` liefert das
/// örtliche Rauschen; `werte` sind dieselben Schichten, auf Wunsch vorher mit `verbessere` geglättet; ohne das wird Rauschen neben Knochen mit angehoben. Einzelheiten in der
/// Höhe des Rauschens bleiben, wie sie sind. Säume sind begrenzt, denn sie täuschen Befunde vor. Feiner als der Kern der
/// Aufnahme und ihr Bildpunkt wird es nicht: Was dort fehlt, bringt nur eine neue Rekonstruktion. None nach Abbruch.
pub fn schaerfe(masse: [usize; 3], schritt: [f64; 3], original: &[f32], werte: &[f32], abbruch: &AtomicBool) -> Option<Vec<f32>> {
    let [b, h, n] = masse;
    let mut aus = werte.to_vec();
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let offen = std::sync::Mutex::new(aus.chunks_mut(b * h).enumerate());
    std::thread::scope(|s| {
        for _ in 0..faeden {
            s.spawn(|| {
                while !abbruch.load(Ordering::Relaxed) {
                    let Some((z, aus)) = offen.lock().unwrap_or_else(|e| e.into_inner()).next() else { break };
                    schaerfe_schicht([b, h], schritt, &werte[z * b * h..(z + 1) * b * h], &Rauschen::miss([b, h, n], original, z).varianz(b, h), aus);
                }
            });
        }
    });
    (!abbruch.load(Ordering::Relaxed)).then_some(aus)
}

fn schaerfe_schicht([b, h]: [usize; 2], schritt: [f64; 3], bild: &[f32], varianz: &[f32], aus: &mut [f32]) {
    // Gauß in mm; unter 0,6 Punkten bliebe vom Filter nichts übrig
    let kern = |schritt: f64| -> Vec<f32> {
        let s = (KANTE_MM / schritt).max(0.6);
        let r = (3.0 * s).ceil() as i64;
        let k: Vec<f64> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * s * s)).exp()).collect();
        let summe: f64 = k.iter().sum();
        k.iter().map(|k| (k / summe) as f32).collect()
    };
    let (kx, ky) = (kern(schritt[0]), kern(schritt[1]));
    let nah = |i: usize, k: usize, r: usize, n: usize| (i + k).saturating_sub(r).min(n - 1);
    let mut zeilen = vec![0f32; b * h];
    for y in 0..h {
        for x in 0..b {
            zeilen[y * b + x] = kx.iter().enumerate().map(|(k, g)| g * bild[y * b + nah(x, k, kx.len() / 2, b)]).sum();
        }
    }
    for y in 0..h {
        for x in 0..b {
            let i = y * b + x;
            let glatt: f32 = ky.iter().enumerate().map(|(k, g)| g * zeilen[nah(y, k, ky.len() / 2, h) * b + x]).sum();
            let d = bild[i] - glatt;
            // Neben fehlenden Werten ist auch die Glättung keiner: Punkt unverändert lassen
            if !d.is_finite() {
                continue;
            }
            let (mut klein, mut gross) = (f32::INFINITY, f32::NEG_INFINITY);
            for k in 0..9 {
                let w = bild[nah(y, k / 3, 1, h) * b + nah(x, k % 3, 1, b)];
                (klein, gross) = (klein.min(w), gross.max(w));
            }
            let anteil = |w: f32| ((w - KNOCHEN[0]) / (KNOCHEN[1] - KNOCHEN[0])).clamp(0.0, 1.0);
            let knochen = anteil(gross);
            if knochen == 0.0 {
                continue;
            }
            let saum = |(teil, hu): (f32, f32)| (teil * (gross - klein)).min(hu);
            let (hell, dunkel) = (saum(SAUM), saum(SAUM_DUNKEL));
            // Mitten im Knochen darf es auch zwischen den Bälkchen dunkler werden
            let dunkel = dunkel + anteil(klein) * (hell - dunkel);
            let echt = d * d / (d * d + varianz[i] + 1e-6);
            aus[i] = (bild[i] + KANTE_STAERKE * knochen * echt * d).clamp(klein - dunkel, gross + hell);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    const MASSE: [usize; 3] = [240, 96, 7];
    const B: usize = MASSE[0];
    const H: usize = MASSE[1];
    /// Bildpunkt in mm
    const MM: f64 = 1.17;
    const SCHRITT: [f64; 3] = [MM, MM, 5.0];
    /// Schwächung von Wasser je mm bei etwa 70 keV
    const WASSER: f64 = 0.0193;

    /// Ellipse in Bildpunkten ab der Bildmitte: Mitte, Halbachsen, HU zusätzlich zum Untergrund, Schichten
    #[derive(Clone, Copy)]
    struct Form(f64, f64, f64, f64, f64, [usize; 2]);
    const ALLE: [usize; 2] = [0, MASSE[2]];

    /// Quer liegender Schultergürtel: breiter flacher Körper mit zwei Oberarmköpfen, einem Fettstreifen und Luftröhre
    fn schultern() -> Vec<Form> {
        vec![
            Form(0.0, 0.0, 112.0, 40.0, 1040.0, ALLE),
            Form(-80.0, 0.0, 12.0, 12.0, 700.0, ALLE),
            Form(80.0, 0.0, 12.0, 12.0, 700.0, ALLE),
            Form(0.0, -26.0, 50.0, 4.0, -140.0, ALLE),
            Form(0.0, 14.0, 7.0, 7.0, -1040.0, ALLE),
        ]
    }

    struct Zufall(u64);
    impl Zufall {
        fn gleich(&mut self) -> f64 {
            // SplitMix64 (Vigna, gemeinfrei)
            self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        }
        fn normal(&mut self) -> f64 {
            (-2.0 * (1.0 - self.gleich()).ln()).sqrt() * (std::f64::consts::TAU * self.gleich()).cos()
        }
    }

    /// Aufnahme mit parallelen Strahlen und gefilterter Rückprojektion. `photonen` je Strahl; ohne: rauschfrei.
    /// Quer durch beide Schultern kommen am wenigsten Photonen an, daraus entstehen von selbst die typischen Streifen.
    fn aufnahme(formen: &[Form], photonen: Option<f64>, saat: u64) -> Vec<f32> {
        aufnahme_mit(formen, photonen, saat, 1)
    }

    /// `weich`: wie oft der Rampenfilter geglättet wird; 0 ist ein scharfer Kern
    fn aufnahme_mit(formen: &[Form], photonen: Option<f64>, saat: u64, weich: usize) -> Vec<f32> {
        const WINKEL: usize = 180;
        const D: usize = 260;
        let mut zufall = Zufall(saat);
        // Rampe nach Kak und Slaney, Kap. 3, Gl. 61, leicht geglättet wie bei einem Weichteilkern
        let rampe = |n: i64| match n {
            0 => 0.25,
            n if n % 2 == 0 => 0.0,
            n => -1.0 / (std::f64::consts::PI * n as f64).powi(2),
        };
        // Mit Überstand, damit am Ende des Kerns nichts fehlt
        let rand = weich as i64;
        let mut kern: Vec<f64> = (-rand..D as i64 + rand).map(rampe).collect();
        for _ in 0..weich {
            kern = kern.windows(3).map(|w| 0.5 * w[1] + 0.25 * (w[0] + w[2])).collect();
        }
        let mut aus = vec![0f32; B * H * MASSE[2]];
        for (z, bild) in aus.chunks_mut(B * H).enumerate() {
            let mut mu = vec![0f64; B * H];
            for w in 0..WINKEL {
                let (s, c) = (w as f64 * std::f64::consts::PI / WINKEL as f64).sin_cos();
                let p: Vec<f64> = (0..D)
                    .map(|d| {
                        let t = d as f64 - D as f64 / 2.0;
                        let summe: f64 = formen
                            .iter()
                            .filter(|f| (f.5[0]..f.5[1]).contains(&z))
                            .map(|f| {
                                let q = (f.2 * c).powi(2) + (f.3 * s).powi(2);
                                let t = t - f.0 * c - f.1 * s;
                                f.4 / 1000.0 * WASSER * MM * 2.0 * f.2 * f.3 * (q - t * t).max(0.0).sqrt() / q
                            })
                            .sum();
                        let Some(n0) = photonen else { return summe };
                        // Zählrauschen als Normalverteilung mit Varianz = Mittel, dazu 5 Photonen Rauschen der Elektronik
                        let n = n0 * (-summe).exp();
                        -((n + (n + 25.0).sqrt() * zufall.normal()).max(1.0) / n0).ln()
                    })
                    .collect();
                let q: Vec<f64> = (0..D).map(|i| p.iter().enumerate().map(|(j, p)| p * kern[i.abs_diff(j)]).sum()).collect();
                for (i, m) in mu.iter_mut().enumerate() {
                    let t = ((i % B) as f64 - B as f64 / 2.0) * c + ((i / B) as f64 - H as f64 / 2.0) * s + D as f64 / 2.0;
                    let k = t as usize;
                    *m += (q[k] * (1.0 - t.fract()) + q[k + 1] * t.fract()) * std::f64::consts::PI / WINKEL as f64;
                }
            }
            bild.iter_mut().zip(&mu).for_each(|(b, m)| *b = ((m / MM / WASSER - 1.0) * 1000.0) as f32);
        }
        aus
    }

    /// (rauschfrei, Low-Dose, geglättet leicht, geglättet stark) des Schultergürtels ohne Herd
    fn fall() -> &'static [Vec<f32>; 4] {
        static F: OnceLock<[Vec<f32>; 4]> = OnceLock::new();
        F.get_or_init(|| {
            let v = aufnahme(&schultern(), Some(PHOTONEN), 1);
            [aufnahme(&schultern(), None, 0), v.clone(), glatt(&v, Staerke::Leicht), glatt(&v, Staerke::Stark)]
        })
    }
    /// Ergibt zwischen den Schultern etwa 70 HU Rauschen
    const PHOTONEN: f64 = 9000.0;

    fn glatt(v: &[f32], s: Staerke) -> Vec<f32> {
        verbessere([B, H, v.len() / B / H], SCHRITT, v, s, &AtomicBool::new(false), |_, _| {}).unwrap()
    }
    /// Werte in einer Ellipse, Lage wie bei `Form`, in den Schichten z
    fn stelle(v: &[f32], m: (f64, f64), r: (f64, f64), z: std::ops::Range<usize>) -> Vec<f64> {
        z.flat_map(|z| (0..B * H).map(move |i| (z, i)))
            .filter(|(_, i)| ((*i % B) as f64 - 120.0 - m.0).powi(2) / r.0.powi(2) + ((*i / B) as f64 - 48.0 - m.1).powi(2) / r.1.powi(2) <= 1.0)
            .map(|(z, i)| v[z * B * H + i] as f64)
            .collect()
    }
    fn mittel(v: &[f64]) -> f64 {
        v.iter().sum::<f64>() / v.len() as f64
    }
    fn streuung(v: &[f64]) -> f64 {
        let m = mittel(v);
        (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    }
    /// Gleichmäßiges Gewebe zwischen den Schultern
    const MUSKEL: ((f64, f64), (f64, f64)) = ((-40.0, 0.0), (20.0, 14.0));

    /// Feste Zufallswerte statt Aufnahme, Untergrund nach `f`
    fn verrauscht(masse: [usize; 3], sigma: f64, f: impl Fn(usize, usize, usize) -> f64) -> Vec<f32> {
        let mut r = Zufall(7);
        let [b, h, n] = masse;
        (0..b * h * n).map(|i| (f(i % b, i / b % h, i / b / h) + sigma * r.normal()) as f32).collect()
    }

    #[test]
    fn rauschen_sinkt_und_hu_bleiben() {
        let [klar, roh, leicht, stark] = fall();
        // Zwischen den Schultern mit starken Streifen und am ruhigeren Rand
        for (ort, r) in [MUSKEL, ((0.0, 33.0), (30.0, 3.0))] {
            let [k, o, l, s] = [klar, roh, leicht, stark].map(|v| stelle(v, ort, r, 0..7));
            assert!(streuung(&l) < 0.8 * streuung(&o) && streuung(&s) < 0.65 * streuung(&o), "{} {} {}", streuung(&o), streuung(&l), streuung(&s));
            // Gegen das Original: Dessen eigene Abweichung vom rauschfreien Bild stammt aus der Aufnahme
            assert!((mittel(&l) - mittel(&o)).abs() < 2.0 && (mittel(&s) - mittel(&o)).abs() < 2.0);
            assert!((mittel(&s) - mittel(&k)).abs() < 8.0);
        }
    }

    #[test]
    fn knochenkanten_bleiben_scharf() {
        let [klar, roh, _, stark] = fall();
        // Rand des Oberarmkopfs: Abweichung vom rauschfreien Bild darf nicht wachsen
        let rand = |v: &[f32]| -> f64 {
            let a = |r: f64| -> Vec<f64> { stelle(v, (80.0, 0.0), (r, r), 0..7).iter().zip(stelle(klar, (80.0, 0.0), (r, r), 0..7)).map(|(a, b)| (a - b).powi(2)).collect() };
            let (aussen, innen) = (a(14.0), a(10.0));
            ((aussen.iter().sum::<f64>() - innen.iter().sum::<f64>()) / (aussen.len() - innen.len()) as f64).sqrt()
        };
        assert!(rand(stark) < rand(roh), "{} {}", rand(stark), rand(roh));
        // Eine Stufe von 300 HU bei 20 HU Rauschen bleibt genau an ihrer Stelle und so steil wie vorher
        let v = verrauscht([48, 48, 5], 20.0, |x, _, _| if x < 24 { 0.0 } else { 300.0 });
        let g = verbessere([48, 48, 5], SCHRITT, &v, Staerke::Stark, &AtomicBool::new(false), |_, _| {}).unwrap();
        let spalte = |x: usize| mittel(&(0..48 * 5).map(|k| g[k * 48 + x] as f64).collect::<Vec<_>>());
        assert!(spalte(23).abs() < 6.0 && (spalte(24) - 300.0).abs() < 6.0, "{} {}", spalte(23), spalte(24));
    }

    #[test]
    fn herde_bleiben_sichtbar() {
        // Weichteilherde bei 20 HU Rauschen: Halbmesser 3 Punkte in nur einer Schicht mit +100, 5 Punkte in dreien mit ±40
        let herd = |mx: usize, my: usize, r: f64, z: [usize; 2]| move |x: usize, y: usize, k: usize| (x as f64 - mx as f64).hypot(y as f64 - my as f64) <= r && (z[0]..z[1]).contains(&k);
        let herde = [(herd(16, 16, 3.0, [3, 4]), 100.0), (herd(48, 16, 5.0, [2, 5]), 40.0), (herd(48, 48, 5.0, [2, 5]), -40.0)];
        let masse = [64, 64, 7];
        let v = verrauscht(masse, 20.0, |x, y, z| 50.0 + herde.iter().map(|(f, hu)| if f(x, y, z) { *hu } else { 0.0 }).sum::<f64>());
        for (s, rest) in [(Staerke::Leicht, 0.8), (Staerke::Stark, 0.7)] {
            let g = verbessere(masse, SCHRITT, &v, s, &AtomicBool::new(false), |_, _| {}).unwrap();
            for (f, hu) in &herde {
                let w: Vec<f64> = (0..g.len()).filter(|i| f(i % 64, i / 64 % 64, i / 4096)).map(|i| g[i] as f64).collect();
                let k = (mittel(&w) - 50.0) / hu;
                assert!(k > rest && k < 1.15, "{s:?} {hu}: {k}");
            }
        }
    }

    #[test]
    fn nichts_neues() {
        let [klar, roh, leicht, stark] = fall();
        for v in [leicht, stark] {
            for z in 0..MASSE[2] {
                for y in 0..H {
                    for x in 0..B {
                        // Jeder Wert liegt zwischen Werten, die es im Suchbereich schon gab
                        let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
                        for k in z.saturating_sub(1)..(z + 2).min(MASSE[2]) {
                            for j in y.saturating_sub(4)..(y + 5).min(H) {
                                for w in &roh[(k * H + j) * B + x.saturating_sub(2)..(k * H + j) * B + (x + 3).min(B)] {
                                    (a, b) = (a.min(*w), b.max(*w));
                                }
                            }
                        }
                        let w = v[(z * H + y) * B + x];
                        assert!(w >= a - 0.01 && w <= b + 0.01, "{x} {y} {z}: {w} statt {a} bis {b}");
                    }
                }
            }
            // Flecken in Herdgröße, die es nicht gibt, werden im gleichmäßigen Muskel nicht stärker
            let fleck = |v: &[f32]| -> f64 {
                let mut hoch = 0f64;
                for z in 0..MASSE[2] {
                    for x in (-55..=-25).step_by(5) {
                        let ort = (x as f64, 0.0);
                        hoch = hoch.max((mittel(&stelle(v, ort, (3.0, 3.0), z..z + 1)) - mittel(&stelle(klar, ort, (3.0, 3.0), z..z + 1))).abs());
                    }
                }
                hoch
            };
            assert!(fleck(v) <= fleck(roh), "{} {}", fleck(v), fleck(roh));
        }
    }

    /// Körper mit einem Knochen aus Rinde, Mark und fünf Bälkchen, dazu ein glatter Muskel
    fn knochen() -> Vec<Form> {
        let mut f = vec![Form(0.0, 0.0, 60.0, 40.0, 1040.0, ALLE), Form(0.0, 0.0, 22.0, 22.0, 900.0, ALLE), Form(0.0, 0.0, 18.0, 18.0, -800.0, ALLE)];
        f.extend((-2..=2).map(|k| Form(k as f64 * 5.0, 0.0, 1.2, 11.0, 500.0, ALLE)));
        f
    }

    #[test]
    fn knochenkern_aus_weichteilkern() {
        // Dieselben Rohdaten, einmal weich (Gauß mit etwa 1,2 mm) und einmal scharf gerechnet
        let bild = |n: Option<f64>, weich| aufnahme_mit(&knochen(), n, 5, weich);
        let (weich, scharf) = (bild(None, 2), bild(None, 0));
        let ab = |v: &[f32], original: &[f32]| schaerfe(MASSE, SCHRITT, original, v, &AtomicBool::new(false)).unwrap();
        let fern = |v: &[f32]| streuung(&stelle(v, (0.0, 0.0), (26.0, 26.0), 2..5).iter().zip(stelle(&scharf, (0.0, 0.0), (26.0, 26.0), 2..5)).map(|(a, b)| a - b).collect::<Vec<_>>());
        // Bälkchen gegen die Lücken dazwischen
        let balken = |v: &[f32]| {
            let m = |x: f64| mittel(&stelle(v, (x, 0.0), (0.6, 6.0), 2..5));
            mittel(&[m(-5.0), m(0.0), m(5.0)]) - mittel(&[m(-2.5), m(2.5)])
        };
        let hart = ab(&weich, &weich);
        println!("Abstand zum scharfen Bild {:.0} -> {:.0} HU; Bälkchen weich {:.0}, angehoben {:.0}, scharf {:.0}", fern(&weich), fern(&hart), balken(&weich), balken(&hart), balken(&scharf));
        assert!(fern(&hart) < 0.8 * fern(&weich) && balken(&hart) > 1.3 * balken(&weich) && balken(&hart) < balken(&scharf));
        // Mit Rauschen: ruhiger als der scharfe Kern, Muskel nicht unruhiger als das weiche Original
        let (weich, scharf) = (bild(Some(20000.0), 2), bild(Some(20000.0), 0));
        let hart = ab(&glatt(&weich, Staerke::Leicht), &weich);
        let ohne = ab(&weich, &weich);
        let muskel = |v: &[f32]| streuung(&stelle(v, (0.0, 31.0), (20.0, 5.0), 0..7));
        println!("Muskel: weich {:.0}, nur angehoben {:.0}, gemindert und angehoben {:.0}, scharfer Kern {:.0}; Bälkchen {:.0} -> {:.0}", muskel(&weich), muskel(&ohne), muskel(&hart), muskel(&scharf), balken(&weich), balken(&hart));
        assert!(muskel(&hart) <= muskel(&weich) && muskel(&hart) < 0.5 * muskel(&scharf));
        assert!(balken(&hart) > 1.2 * balken(&weich));
    }

    #[test]
    fn saeume_begrenzt_und_flaechen_gleich() {
        // Weiche Stufe Muskel zu Knochen ohne Rauschen
        let masse = [48, 48, 5];
        let v = verrauscht(masse, 0.0, |x, _, _| 40.0 + 860.0 / (1.0 + (-(x as f64 - 24.0) / 1.2).exp()));
        let g = schaerfe(masse, SCHRITT, &v, &v, &AtomicBool::new(false)).unwrap();
        let (a, b) = g.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), w| (a.min(*w), b.max(*w)));
        assert!(a >= 40.0 - SAUM_DUNKEL.1 && b <= 900.0 + SAUM.1, "{a} {b}");
        assert!(g[25] - g[22] > 1.1 * (v[25] - v[22]) && (g[2] - v[2]).abs() < 0.1 && (g[45] - v[45]).abs() < 0.1);
        let mut v = v;
        v[100] = f32::NAN;
        let g = schaerfe(masse, SCHRITT, &v, &v, &AtomicBool::new(false)).unwrap();
        assert!(g.iter().enumerate().all(|(i, w)| w.is_nan() == (i == 100)));
        assert!(schaerfe(masse, SCHRITT, &v, &v, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn ohne_rauschen_bleibt_das_bild() {
        let masse = [48, 48, 5];
        let v: Vec<f32> = verrauscht(masse, 0.0, |x, y, _| if (x / 6 + y / 6) % 2 == 0 { 60.0 } else { 20.0 });
        let g = verbessere(masse, SCHRITT, &v, Staerke::Stark, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert!(v.iter().zip(&g).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    fn fehlende_werte_abbruch_und_ablehnung() {
        let masse = [48, 48, 5];
        let mut v = verrauscht(masse, 20.0, |_, _, _| 40.0);
        let luecke = (2 * 48 + 20) * 48 + 20;
        v[luecke] = f32::NAN;
        let g = verbessere(masse, SCHRITT, &v, Staerke::Stark, &AtomicBool::new(false), |_, _| {}).unwrap();
        // Die Lücke bleibt und färbt nicht ab
        assert!(g[luecke].is_nan() && g.iter().enumerate().all(|(i, w)| i == luecke || (w - 40.0).abs() < 100.0));
        assert!(verbessere(masse, SCHRITT, &v, Staerke::Stark, &AtomicBool::new(true), |_, _| {}).is_none());
        assert!(geeignet("HU", masse).is_ok() && geeignet("HU", [48, 48, 2]).is_err() && geeignet("BQML", masse).is_err());
    }

    #[test]
    #[ignore = "Tabelle für die Beurteilung, mit --release --nocapture"]
    fn tabelle() {
        let [klar, roh, leicht, stark] = fall();
        for (n, v) in [("roh", roh), ("leicht", leicht), ("stark", stark)] {
            let w = stelle(v, MUSKEL.0, MUSKEL.1, 0..7);
            let u = stelle(v, (0.0, 33.0), (30.0, 3.0), 0..7);
            println!("{n:7} Mitte {:6.1} ± {:5.1}  Rand {:6.1} ± {:4.1}", mittel(&w), streuung(&w), mittel(&u), streuung(&u));
        }
        println!("rauschfrei {:.1}", mittel(&stelle(klar, MUSKEL.0, MUSKEL.1, 0..7)));
        // Vergleich: Filter in mehreren Einstellungen und einfache Mittelung
        type Weg = Box<dyn Fn(&[f32]) -> Vec<f32>>;
        let nlm = |spielraum, weit, anteil| -> Weg { Box::new(move |v| glaette(MASSE, v, Art { spielraum, weit, sprung: [1; 3], anteil }, &AtomicBool::new(false), |_, _| {}).unwrap()) };
        // Kasten aus ±y Zeilen und ±z Schichten, wie eine dicke koronare oder axiale Schicht
        let kasten = |ky: isize, kz: isize| -> Weg {
            Box::new(move |v| {
                (0..v.len() as isize)
                    .map(|i| {
                        let (z, y, x) = (i / (B * H) as isize, i / B as isize % H as isize, i % B as isize);
                        let w: Vec<f32> = (-kz..=kz)
                            .flat_map(|dz| (-ky..=ky).map(move |dy| (z + dz, y + dy)))
                            .filter(|(z, y)| (0..MASSE[2] as isize).contains(z) && (0..H as isize).contains(y))
                            .map(|(z, y)| v[((z * H as isize + y) * B as isize + x) as usize])
                            .collect();
                        w.iter().sum::<f32>() / w.len() as f32
                    })
                    .collect()
            })
        };
        let wege: Vec<(&str, Weg)> = vec![
            ("roh", kasten(0, 0)),
            ("0.5 4/4/2 1.0", nlm(0.5, [4, 4, 2], 1.0)),
            ("0.5 4/4/2 0.7", nlm(0.5, [4, 4, 2], 0.7)),
            ("0.5 2/4/1 1.0", nlm(0.5, [2, 4, 1], 1.0)),
            ("0.5 2/4/1 0.6", nlm(0.5, [2, 4, 1], 0.6)),
            ("1.5 4/4/2 1.0", nlm(1.5, [4, 4, 2], 1.0)),
            ("koronar 3 mm", kasten(1, 0)),
            ("3 mm + leicht", Box::new(move |v| kasten(1, 0)(&glatt(v, Staerke::Leicht)))),
            ("3 mm + stark", Box::new(move |v| kasten(1, 0)(&glatt(v, Staerke::Stark)))),
            ("koronar 5 mm", kasten(2, 0)),
            ("koronar 10 mm", kasten(4, 0)),
            ("axial 3 Sch.", kasten(0, 1)),
        ];
        let photonen = std::env::var("PHOTONEN").ok().and_then(|p| p.parse().ok()).unwrap_or(PHOTONEN);
        let herde = [(3.0, 1, 100.0), (4.5, 2, 40.0), (4.5, 2, 80.0), (7.0, 3, 30.0)];
        const N: u64 = 8;
        // Je Weg und Fall: Kontrast an zwei Stellen in N Aufnahmen
        let mess = |v: &[f32], r: f64, s: usize| -> [f64; 2] {
            [-40.0, 40.0].map(|x| mittel(&stelle(v, (x, 0.0), (r - 0.5, r - 0.5), 2..2 + s)) - mittel(&stelle(v, (x, 0.0), (r + 9.0, r + 9.0), 2..2 + s)))
        };
        let leer: Vec<Vec<f32>> = (0..N).map(|n| aufnahme(&schultern(), Some(photonen), 100 + n)).collect();
        let voll: Vec<Vec<Vec<f32>>> = herde
            .iter()
            .map(|&(r, s, hu)| {
                let mut f = schultern();
                f.extend([-40.0, 40.0].map(|x| Form(x, 0.0, r, r, hu, [2, 2 + s])));
                // Gleiche Zufallszahlen mit und ohne Herd: Der Unterschied ist nur der Herd
                (0..N).map(|n| aufnahme(&f, Some(photonen), 100 + n)).collect()
            })
            .collect();
        println!("Weg | Rauschen | je Herd (Halbmesser, Schichten, HU) {herde:?}: verbliebener Kontrast, Erkennbarkeit d'");
        for (name, weg) in &wege {
            let l: Vec<Vec<f32>> = leer.iter().map(|v| weg(v)).collect();
            print!("{name:14} {:5.1}", streuung(&stelle(&l[0], MUSKEL.0, MUSKEL.1, 0..7)));
            for (&(r, s, hu), v) in herde.iter().zip(&voll) {
                let ohne: Vec<f64> = l.iter().flat_map(|v| mess(v, r, s)).collect();
                let mit: Vec<f64> = v.iter().flat_map(|v| mess(&weg(v), r, s)).collect();
                let k = mittel(&mit) - mittel(&ohne);
                print!(" | {:4.0} % {:4.1}", 100.0 * k / hu, k / ((streuung(&mit).powi(2) + streuung(&ohne).powi(2)) / 2.0).sqrt());
            }
            println!();
        }
    }

    #[test]
    #[ignore = "Zahlen für die Beurteilung, mit --release --nocapture"]
    fn schaerfen_ohne_glaetten() {
        let masse = [512, 512, 60];
        for sigma in [15.0, 30.0, 60.0] {
            let v = verrauscht([64, 64, 5], sigma, |x, _, _| if x < 32 { 40.0 } else { 700.0 });
            let g = schaerfe([64, 64, 5], SCHRITT, &v, &v, &AtomicBool::new(false)).unwrap();
            let teil = |v: &[f32], x0: usize| -> Vec<f64> { (0..v.len()).filter(|i| (x0..x0 + 20).contains(&(i % 64))).map(|i| v[i] as f64).collect() };
            println!("Rauschen {sigma}: Muskel {:.1} -> {:.1}, Knochen {:.1} -> {:.1}", streuung(&teil(&v, 6)), streuung(&teil(&g, 6)), streuung(&teil(&v, 38)), streuung(&teil(&g, 38)));
        }
        let v = verrauscht(masse, 20.0, |x, _, _| if x % 40 < 30 { 40.0 } else { 700.0 });
        let t = std::time::Instant::now();
        schaerfe(masse, SCHRITT, &v, &v, &AtomicBool::new(false)).unwrap();
        println!("Kanten, 60 Schichten zu 512 x 512 in {:?}", t.elapsed());
        let t = std::time::Instant::now();
        glaette_schnell(masse, &v, Staerke::Leicht, &AtomicBool::new(false)).unwrap();
        println!("Vorschau in {:?}", t.elapsed());
        let t = std::time::Instant::now();
        verbessere(masse, SCHRITT, &v, Staerke::Leicht, &AtomicBool::new(false), |_, _| {}).unwrap();
        println!("Genau in {:?}", t.elapsed());
    }

    #[test]
    fn vorschau_mindert_rauschen_und_laesst_kanten() {
        let masse = [64, 64, 5];
        let mut v = verrauscht(masse, 20.0, |x, _, _| if x < 32 { 40.0 } else { 700.0 });
        v[2 * 64 * 64 + 20 * 64 + 15] = f32::NAN;
        let g = glaette_schnell(masse, &v, Staerke::Stark, &AtomicBool::new(false)).unwrap();
        let teil = |v: &[f32], x: std::ops::Range<usize>| -> Vec<f64> { (0..v.len()).filter(|i| x.contains(&(i % 64)) && (4..60).contains(&(i / 64 % 64)) && v[*i].is_finite()).map(|i| v[i] as f64).collect() };
        for x in [4..28, 36..60] {
            let (a, b) = (teil(&v, x.clone()), teil(&g, x));
            assert!(streuung(&b) < 0.6 * streuung(&a) && (mittel(&a) - mittel(&b)).abs() < 1.0, "{} {}", streuung(&a), streuung(&b));
        }
        // Direkt an der Kante mischt sich nichts, und wo kein Wert war, entsteht keiner
        assert!((mittel(&teil(&g, 31..32)) - 40.0).abs() < 5.0 && (mittel(&teil(&g, 32..33)) - 700.0).abs() < 5.0);
        assert_eq!(g.iter().filter(|w| !w.is_finite()).count(), 1);
        assert!(glaette_schnell(masse, &v, Staerke::Leicht, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn suche_bleibt_bei_feinen_voxeln_gleich_gross() {
        for schritt in [[1.17, 1.17, 5.0], [0.98, 0.98, 3.0], [0.69, 0.69, 1.0], [0.4, 0.4, 0.5]] {
            let a = Staerke::Leicht.art(schritt);
            assert!(a.weit.iter().map(|w| 2 * w + 1).product::<usize>() <= 225, "{schritt:?}");
            for (k, mm) in [2.5, 5.0, 5.0].into_iter().enumerate() {
                let bis = (a.weit[k] * a.sprung[k]) as f64 * schritt[k];
                assert!((0.7 * mm..=1.3 * mm).contains(&bis), "{schritt:?} Achse {k}: {bis} statt {mm} mm");
            }
        }
        let a = Staerke::Leicht.art(SCHRITT);
        assert_eq!((a.weit, a.sprung), ([2, 4, 1], [1; 3]), "5-mm-Serien wie abgestimmt");
    }

    #[test]
    fn suchweg_groesser_als_das_bild() {
        let v: Vec<f32> = (0..32 * 32 * 3).map(|i| 40.0 + (i * 7919 % 41) as f32).collect();
        for mm in [0.1, 0.05] {
            assert!(geeignet("HU", [32, 32, 3]).is_ok());
            let g = verbessere([32, 32, 3], [mm, mm, mm], &v, Staerke::Leicht, &AtomicBool::new(false), |_, _| {}).unwrap();
            assert!(g.len() == v.len() && g.iter().all(|w| (40.0..=80.0).contains(w)));
        }
    }

    #[test]
    fn haut_und_luftwege_bekommen_keinen_saum() {
        let masse = [32, 32, 3];
        let bild = |links: f32, rechts: f32| -> Vec<f32> { (0..masse.iter().product::<usize>()).map(|i| if i % 32 < 16 { links } else { rechts }).collect() };
        let scharf = |v: &[f32]| schaerfe(masse, SCHRITT, v, v, &AtomicBool::new(false)).unwrap();
        for (a, b) in [(-1000.0, 40.0), (-850.0, 60.0), (-100.0, 50.0), (40.0, 140.0)] {
            let v = bild(a, b);
            assert_eq!(scharf(&v), v, "{a} neben {b} HU bleibt");
        }
        let v = bild(40.0, 700.0);
        assert_ne!(scharf(&v), v, "Knochen wird geschärft");
    }
}
