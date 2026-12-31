//! Drehbare Maximumprojektion (MIP) aus Messwerten. Jeder Bildpunkt trägt den größten echten Messwert auf seiner Linie und
//! weiß, woher er stammt. Es wird nicht interpoliert: Das Maximum des Volumens steht bei jedem Winkel unverändert im Bild.
use crate::geometrie::{V3, skalar};
use crate::mpr::{Art, Schnitt, achse_bis};
use crate::volumen::Volumen;

/// Kein Messwert auf dieser Linie
pub const NICHTS: u32 = u32::MAX;

/// So weit darf eine Schicht über die ganze Aufnahme aus ihrer Bildzeile laufen, in Bildpunkten. Werte und Orte bleiben
/// davon unberührt, nur die Lage im Bild ist so genau.
const SCHIEF: f64 = 0.5;

pub struct Mip {
    pub werte: Vec<f32>,
    /// Zu jedem Bildpunkt die Stelle des Maximums in `Volumen::werte`
    pub stellen: Vec<u32>,
}

/// Richtung des Bilds nach rechts und unten. 0° von vorn, 90° von der linken Seite des Patienten, 180° von hinten,
/// 270° von rechts; der Kopf ist immer oben.
pub fn achsen(winkel: f64) -> [V3; 2] {
    let (s, c) = winkel.to_radians().sin_cos();
    [[c, s, 0.0], [0.0, 0.0, -1.0]]
}

/// Bild der Projektion durch die Mitte des Volumens. Es ist bei jedem Winkel gleich groß.
/// None: Die Schichten stehen nicht quer zur Längsachse, Zeilen und Schichten fielen nicht zusammen
pub fn bild(v: &Volumen, winkel: f64) -> Option<Schnitt> {
    let a = achse_bis(v, [0.0, 0.0, 1.0], SCHIEF)?;
    if v.werte.len() >= NICHTS as usize {
        return None;
    }
    let [b, c] = quer(a);
    let [rechts, unten] = achsen(winkel);
    let punkt = [v.gitter.schritt[b].max(v.gitter.schritt[c]), v.gitter.schritt[a]];
    let breite = (diagonale(v, a) / punkt[0]).ceil() as usize + 1;
    let masse = [breite, v.masse[a]];
    let mitte = v.gitter.ort(v.masse.map(|n| (n as f64 - 1.0) / 2.0));
    let weg = |k: usize| (masse[k] as f64 - 1.0) / 2.0 * punkt[k];
    let ort = std::array::from_fn(|k| mitte[k] - rechts[k] * weg(0) - unten[k] * weg(1));
    Some(Schnitt { ort, rechts, unten, punkt, masse, dicke: diagonale(v, a), art: Art::Max, fassung: 0, kubisch: false })
}

fn quer(a: usize) -> [usize; 2] {
    [(a + 1) % 3, (a + 2) % 3]
}

/// Größte Ausdehnung quer zur Achse
fn diagonale(v: &Volumen, a: usize) -> f64 {
    let [x, y] = quer(a).map(|k| v.masse[k] as f64 * v.gitter.schritt[k]);
    x.hypot(y)
}

/// `faktoren` je Schicht wirken vor dem Vergleich, denn sie können von Bett zu Bett verschieden sein
pub fn rechne(v: &Volumen, faktoren: Option<&[f64]>, s: &Schnitt) -> Option<Mip> {
    let a = achse_bis(v, s.unten, SCHIEF)?;
    let [b, c] = quer(a);
    let schritte = [1, v.masse[0], v.masse[0] * v.masse[1]];
    let null = s.punkt_von(v.gitter.ort).0;
    // Verschiebung im Bild je Punkt des Volumens, in Bildpunkten
    let je = |k: usize| skalar(v.gitter.achsen[k], s.rechts) * v.gitter.schritt[k] / s.punkt[0];
    // Jeder Punkt kommt in die nächste Spalte, liegt im Bild also bis zu einem halben Bildpunkt neben seinem Ort.
    // Der kleine Zuschlag hält Punkte genau zwischen zwei Spalten auf derselben Seite
    let spalten_b: Vec<f64> = (0..v.masse[b]).map(|i| null[0] + 0.5 + 1e-6 + je(b) * i as f64).collect();
    let spalten_c: Vec<f64> = (0..v.masse[c]).map(|i| je(c) * i as f64).collect();
    let abwaerts = skalar(v.gitter.achsen[a], s.unten) > 0.0;
    let [breite, hoehe] = s.masse;
    let (mut werte, mut stellen) = (vec![f32::NAN; breite * hoehe], vec![NICHTS; breite * hoehe]);
    if breite * hoehe == 0 || hoehe != v.masse[a] {
        return None;
    }
    let zeile = |y: usize, werte: &mut [f32], stellen: &mut [u32]| {
        let schicht = if abwaerts { y } else { hoehe - 1 - y };
        let ebene = schicht * schritte[a];
        // Bei leicht schiefer Aufnahme rückt jede Schicht etwas zur Seite
        let seite = je(a) * schicht as f64;
        for (j, vc) in spalten_c.iter().enumerate() {
            for (i, vb) in spalten_b.iter().enumerate() {
                let stelle = ebene + j * schritte[c] + i * schritte[b];
                let w = v.werte[stelle];
                if !w.is_finite() {
                    continue;
                }
                let w = (w as f64 * faktoren.map_or(1.0, |f| f[stelle / schritte[2]])) as f32;
                let x = (vb + vc + seite) as usize;
                // Bei gleichen Werten zählt der erste, NaN ist kleiner als alles
                if x < breite && !(w <= werte[x]) {
                    werte[x] = w;
                    stellen[x] = stelle as u32;
                }
            }
        }
    };
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let je_faden = hoehe.div_ceil(faeden);
    std::thread::scope(|sc| {
        for (teil, (w, s)) in werte.chunks_mut(je_faden * breite).zip(stellen.chunks_mut(je_faden * breite)).enumerate() {
            let zeile = &zeile;
            sc.spawn(move || {
                for (y, (w, s)) in w.chunks_mut(breite).zip(s.chunks_mut(breite)).enumerate() {
                    zeile(teil * je_faden + y, w, s);
                }
            });
        }
    });
    Some(Mip { werte, stellen })
}

/// Ort eines Punkts in `Volumen::werte`
pub fn ort(v: &Volumen, stelle: u32) -> Option<V3> {
    let (n, [b, h, _]) = (stelle as usize, v.masse);
    (n < v.werte.len()).then(|| v.gitter.ort([(n % b) as f64, (n / b % h) as f64, (n / (b * h)) as f64]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumen::Gitter;

    /// 40 × 30 × 12 Punkte zu 4 × 4 × 3 mm um (10; -20; 5), `f(index)` ist der Wert
    fn volumen(umgekehrt: bool, f: impl Fn([usize; 3]) -> f32) -> Volumen {
        let masse = [40, 30, 12];
        let achsen = match umgekehrt {
            false => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            true => [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
        };
        let schritt = [4.0, 4.0, 3.0];
        let m: V3 = [10.0, -20.0, 5.0];
        let ort = std::array::from_fn(|k| m[k] - (0..3).map(|a: usize| achsen[a][k] * schritt[a] * (masse[a] as f64 - 1.0) / 2.0).sum::<f64>());
        let werte = (0..12).flat_map(|z| (0..30).flat_map(move |y| (0..40).map(move |x| [x, y, z]))).map(f).collect();
        Volumen {
            masse,
            werte,
            einheit: "BQML".into(),
            gitter: Gitter { ort, achsen, schritt },
            bezug: "1".into(),
            bilder: (0..12).collect(),
            suv: None,
            hinweise: Vec::new(),
            tier: false, fassungen: Default::default(),
            koerper: None
        }
    }

    fn hoechster(s: &Schnitt, m: &Mip) -> (f32, usize, usize, u32) {
        let n = (0..m.werte.len()).filter(|n| m.werte[*n].is_finite()).max_by(|a, b| m.werte[*a].total_cmp(&m.werte[*b])).unwrap();
        (m.werte[n], n % s.masse[0], n / s.masse[0], m.stellen[n])
    }

    #[test]
    fn heisser_punkt_an_berechneter_stelle_und_seite() {
        for umgekehrt in [false, true] {
            let leer = volumen(umgekehrt, |_| 0.0);
            // Links (+x), vorn (−y), kopfwärts (+z) von der Mitte
            let ziel = leer.gitter.index([10.0 + 50.0, -20.0 - 30.0, 5.0 + 10.5]).map(|x| x.round() as usize);
            let p = leer.gitter.ort(ziel.map(|x| x as f64));
            let v = volumen(umgekehrt, |i| if i == ziel { 9.0 } else { 1.0 });
            let (dx, dy) = (p[0] - 10.0, p[1] + 20.0);
            // Von vorn ist links rechts im Bild; von links ist vorn links im Bild; dahinter jeweils gespiegelt
            for (winkel, quer) in [(0.0, dx), (90.0, dy), (180.0, -dx), (270.0, -dy)] {
                let s = bild(&v, winkel).unwrap();
                let (w, x, y, stelle) = hoechster(&s, &rechne(&v, None, &s).unwrap());
                assert_eq!(w, 9.0);
                assert_eq!(ort(&v, stelle), Some(p));
                let ist = (x as f64 - (s.masse[0] as f64 - 1.0) / 2.0) * s.punkt[0];
                assert!((ist - quer).abs() <= 2.0 + 1e-3, "{winkel}°: {ist} statt {quer}");
                let hoehe = ((s.masse[1] as f64 - 1.0) / 2.0 - y as f64) * s.punkt[1];
                assert!((hoehe - (p[2] - 5.0)).abs() < 1e-6, "{winkel}°: Höhe {hoehe}");
            }
        }
    }

    #[test]
    fn maximum_bleibt_bei_jedem_winkel_ohne_luecken() {
        let v = volumen(false, |[x, y, z]| ((x * 7919 + y * 104_729 + z * 1_299_709) % 1000) as f32);
        let groesster = v.werte.iter().copied().fold(0.0, f32::max);
        for winkel in (0..360).step_by(7) {
            let s = bild(&v, winkel as f64).unwrap();
            let m = rechne(&v, None, &s).unwrap();
            assert_eq!(hoechster(&s, &m).0, groesster, "{winkel}°");
            for z in m.werte.chunks(s.masse[0]) {
                let da: Vec<usize> = (0..z.len()).filter(|i| z[*i].is_finite()).collect();
                assert_eq!(da.len(), da[da.len() - 1] - da[0] + 1, "Lücke bei {winkel}°");
            }
            // Jeder Wert steht wirklich an der genannten Stelle, und die liegt auf der Linie des Bildpunkts
            for (n, (w, stelle)) in m.werte.iter().zip(&m.stellen).enumerate().filter(|x| *x.1.1 != NICHTS) {
                assert_eq!(*w, v.werte[*stelle as usize]);
                let p = s.punkt_von(ort(&v, *stelle).unwrap()).0;
                assert!((p[0] - (n % s.masse[0]) as f64).abs() < 0.51 && (p[1] - (n / s.masse[0]) as f64).abs() < 1e-6);
            }
        }
        // Von vorn: jede Spalte nachgerechnet
        let s = bild(&v, 0.0).unwrap();
        let m = rechne(&v, None, &s).unwrap();
        let erste = m.werte.iter().position(|w| w.is_finite()).unwrap();
        for x in 0..40 {
            let soll = (0..30).map(|y| v.werte[(11 * 30 + y) * 40 + x]).fold(0.0, f32::max);
            assert_eq!(m.werte[erste + x], soll);
        }
    }

    #[test]
    fn faktor_je_schicht_vor_dem_vergleich_und_fuellwerte() {
        // Rohwert unten im Volumen größer, mit Faktor aber kleiner. Die Schichten liegen hier hintereinander.
        let mut v = volumen(false, |[_, _, z]| if z < 6 { 100.0 } else { 60.0 });
        v.gitter.achsen = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
        let f: Vec<f64> = (0..12).map(|z| if z < 6 { 0.01 } else { 0.05 }).collect();
        let s = bild(&v, 0.0).unwrap();
        let m = rechne(&v, Some(&f), &s).unwrap();
        assert!(m.werte.iter().filter(|w| w.is_finite()).all(|w| *w == 3.0));
        assert!(m.stellen.iter().filter(|x| **x != NICHTS).all(|x| *x as usize / 1200 >= 6));
        // Füllwerte gewinnen nie, auch negative Werte zählen
        let v = volumen(false, |[x, _, _]| if x == 3 { -5.0 } else { f32::NAN });
        let s = bild(&v, 90.0).unwrap();
        let m = rechne(&v, None, &s).unwrap();
        assert!(m.werte.iter().filter(|w| w.is_finite()).all(|w| *w == -5.0) && m.werte.iter().any(|w| w.is_finite()));
    }

    /// Knapp unter der Grenze rückt jede Schicht zur Seite; der gezeigte Ort muss trotzdem unter dem Bildpunkt liegen
    #[test]
    fn leicht_schiefe_schichten_liegen_an_ihrer_stelle() {
        let schief = |umgekehrt: bool, grad: f64| {
            let mut v = volumen(umgekehrt, |[x, y, z]| ((x * 7919 + y * 104_729 + z * 1_299_709) % 1000) as f32);
            let (s, c) = grad.to_radians().sin_cos();
            // Um y gekippt: die Schichten wandern von vorn gesehen seitlich
            v.gitter.achsen = v.gitter.achsen.map(|[x, y, z]| [c * x + s * z, y, c * z - s * x]);
            v
        };
        for umgekehrt in [false, true] {
            for richtung in [1.0, -1.0] {
                let grad = (1..200).map(|g| g as f64 * 0.05).take_while(|g| bild(&schief(umgekehrt, g * richtung), 0.0).is_some()).last().unwrap() * richtung;
                let v = schief(umgekehrt, grad);
                for winkel in [0.0, 180.0] {
                    let s = bild(&v, winkel).unwrap();
                    let m = rechne(&v, None, &s).unwrap();
                    for (n, stelle) in m.stellen.iter().enumerate().filter(|x| *x.1 != NICHTS) {
                        let p = s.punkt_von(ort(&v, *stelle).unwrap()).0;
                        let ab = (p[0] - (n % s.masse[0]) as f64).abs();
                        assert!(ab < 0.51, "{grad}° gekippt, von {winkel}°: {ab} Bildpunkte daneben");
                    }
                }
            }
        }
    }

    #[test]
    fn schraege_schichten_werden_abgelehnt() {
        let mut v = volumen(false, |_| 0.0);
        let (s, c) = 20f64.to_radians().sin_cos();
        v.gitter.achsen = [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]];
        assert!(bild(&v, 0.0).is_none());
    }
}
