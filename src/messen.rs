//! Messungen im Einzelbild: Strecke, Ellipse, Rechteck und Winkel, ohne Oberfläche. Orte in Bildkoordinaten; die Mitte
//! eines Bildpunkts liegt bei ,5.
use crate::ansicht::{komma, zahl};
use crate::bild::Bild;

pub type Punkt = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Strecke,
    /// Von Ecke zu Ecke des umschließenden Rechtecks
    Ellipse,
    Rechteck,
    /// Erster Schenkel, Scheitel, zweiter Schenkel
    Winkel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Messung {
    pub form: Form,
    pub punkte: Vec<Punkt>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Werte {
    pub zahl: usize,
    pub mittel: f64,
    /// Standardabweichung der Stichprobe (n − 1); None bei nur einem Bildpunkt
    pub sd: Option<f64>,
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ergebnis {
    Strecke(f64, &'static str),
    /// Fläche in mm² oder, ohne Abstand der Bildpunkte, in Bildpunkten
    Flaeche { flaeche: f64, einheit: &'static str, werte: Option<Werte> },
    Grad(f64),
}

/// Kasten zweier Ecken: links, oben, rechts, unten
pub fn kasten(a: Punkt, b: Punkt) -> (f64, f64, f64, f64) {
    (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

fn werte(v: &[f64]) -> Option<Werte> {
    let n = v.len();
    let mittel = v.iter().sum::<f64>() / n as f64;
    let sd = (n > 1).then(|| (v.iter().map(|x| (x - mittel).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt());
    (n > 0).then(|| Werte { zahl: n, mittel, sd, min: v.iter().copied().fold(f64::INFINITY, f64::min), max: v.iter().copied().fold(f64::NEG_INFINITY, f64::max) })
}

impl Messung {
    /// None, solange Punkte fehlen
    pub fn ergebnis(&self, b: &Bild) -> Option<Ergebnis> {
        let p = &self.punkte;
        let (a, e) = (*p.first()?, *p.get(1)?);
        Some(match self.form {
            Form::Strecke => {
                let (l, einheit) = b.strecke(a, e);
                Ergebnis::Strecke(l, einheit)
            }
            Form::Winkel => {
                // Bei länglichen Bildpunkten zählt der wahre Abstand; ohne jede Angabe gelten sie als quadratisch
                let hoch = b.seitenverhaeltnis();
                let arm = |q: Punkt| (q.0 - e.0, (q.1 - e.1) * hoch);
                let ((ax, ay), (cx, cy)) = (arm(a), arm(*p.get(2)?));
                if ax.hypot(ay) == 0.0 || cx.hypot(cy) == 0.0 {
                    return None;
                }
                Ergebnis::Grad((ax * cy - ay * cx).abs().atan2(ax * cx + ay * cy).to_degrees())
            }
            Form::Ellipse | Form::Rechteck => {
                let (l, o, r, u) = kasten(a, e);
                let (mx, my, rx, ry) = ((l + r) / 2.0, (o + u) / 2.0, (r - l) / 2.0, (u - o) / 2.0);
                let rund = self.form == Form::Ellipse;
                // Es zählen Bildpunkte, deren Mitte darin liegt
                let innen = |x: f64, y: f64| if rund { ((x - mx) / rx).powi(2) + ((y - my) / ry).powi(2) <= 1.0 } else { x >= l && x < r && y >= o && y < u };
                let v = b.messwerte_in((l, o, r, u), innen);
                let anteil = if rund { std::f64::consts::PI / 4.0 } else { 1.0 };
                let punkte = (r - l) * (u - o) * anteil;
                let (flaeche, einheit) = match b.abstand {
                    Some((z, s)) => (punkte * z * s, if b.am_detektor { "mm² (Detektor)" } else { "mm²" }),
                    None => (punkte, "Bildpunkte"),
                };
                Ergebnis::Flaeche { flaeche, einheit, werte: v.as_deref().and_then(werte) }
            }
        })
    }

    /// Beschriftung im Bild; mit Faktor in SUV
    pub fn text(&self, b: &Bild, suv: Option<f64>) -> Option<String> {
        Some(match self.ergebnis(b)? {
            Ergebnis::Strecke(l, einheit) => format!("{} {einheit}", komma(l, 1)),
            Ergebnis::Grad(g) => format!("{}°", komma(g, 1)),
            Ergebnis::Flaeche { flaeche, einheit, werte } => {
                let mut t = Vec::new();
                if let Some(w) = werte {
                    let (q, vor, nach) = match suv {
                        Some(q) => (q, "SUV ", String::new()),
                        None => (1.0, "", if b.einheit.is_empty() { String::new() } else { format!(" {}", b.einheit) }),
                    };
                    // Alle Zahlen einer Messung gleich genau; kleine Werte wie ADC in mm²/s stünden sonst als 0,0 da
                    let groesster = w.min.abs().max(w.max.abs());
                    let z = |x: f64| match suv {
                        Some(_) => komma(x * q, 2),
                        None if groesster > 0.0 && groesster < 10.0 => komma(x, (3 - groesster.log10().floor() as i32).min(12) as usize),
                        // Eine Stelle mehr als bei Einzelwerten: Mittel und Streuung sind genauer
                        None if groesster < 10000.0 => komma(x, 1),
                        None => zahl(x),
                    };
                    let sd = w.sd.map_or(String::new(), |s| format!(" ± {}", z(s)));
                    t.push(format!("{vor}Mittel {}{sd}{nach}", z(w.mittel)));
                    t.push(format!("{vor}Min {} · Max {}{nach}", z(w.min), z(w.max)));
                }
                t.push(match (b.abstand, flaeche >= 100.0) {
                    (Some(_), true) => format!("{} {}", komma(flaeche / 100.0, 2), einheit.replace("mm²", "cm²")),
                    (Some(_), false) => format!("{} {einheit}", komma(flaeche, 1)),
                    (None, _) => format!("{} {einheit}", komma(flaeche, 0)),
                });
                t.join("\n")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 × 8 Bildpunkte, Wert = Spalte + 10 · Zeile, Zeilenabstand 2 mm, Spaltenabstand 0,5 mm
    fn bild() -> Bild {
        Bild::fuer_test(10, 8, (0..80).collect(), Some((2.0, 0.5)))
    }

    fn m(form: Form, punkte: &[Punkt]) -> Messung {
        Messung { form, punkte: punkte.to_vec() }
    }

    #[test]
    fn rechteck_mit_bekannten_werten() {
        // Spalten 2 bis 4, Zeilen 1 und 2, von rechts unten nach links oben gezogen
        let Some(Ergebnis::Flaeche { flaeche, einheit, werte: Some(w) }) = m(Form::Rechteck, &[(5.0, 3.0), (2.0, 1.0)]).ergebnis(&bild()) else { panic!() };
        // 12 13 14 22 23 24: Mittel 18, Quadratsumme 2 · (25 + 25 + 25) + 2 · 2 = 154
        assert_eq!((w.zahl, w.mittel, w.min, w.max), (6, 18.0, 12.0, 24.0));
        assert!((w.sd.unwrap() - (154.0f64 / 5.0).sqrt()).abs() < 1e-12);
        // 3 · 0,5 mm mal 2 · 2 mm
        assert_eq!((flaeche, einheit), (6.0, "mm²"));
    }

    #[test]
    fn ellipse_zaehlt_mitten_und_rechnet_die_flaeche() {
        // Halbachsen 2 und 2 um (5, 4): 12 Mitten, denn (±1,5; ±1,5) liegt knapp außerhalb
        let Some(Ergebnis::Flaeche { flaeche, werte: Some(w), .. }) = m(Form::Ellipse, &[(3.0, 2.0), (7.0, 6.0)]).ergebnis(&bild()) else { panic!() };
        assert_eq!((w.zahl, w.mittel), (12, 39.5));
        assert!((flaeche - std::f64::consts::PI * 1.0 * 4.0).abs() < 1e-9);
    }

    #[test]
    fn ausserhalb_des_bildes_wird_nichts_gezaehlt() {
        let Some(Ergebnis::Flaeche { werte: Some(w), .. }) = m(Form::Rechteck, &[(-5.0, -5.0), (1.0, 1.0)]).ergebnis(&bild()) else { panic!() };
        assert_eq!((w.zahl, w.mittel, w.sd), (1, 0.0, None));
        let Some(Ergebnis::Flaeche { werte, .. }) = m(Form::Rechteck, &[(-5.0, -5.0), (-1.0, -1.0)]).ergebnis(&bild()) else { panic!() };
        assert_eq!(werte, None);
    }

    #[test]
    fn winkel_nach_wahren_abstaenden() {
        let grad = |p: &[Punkt], b: &Bild| match m(Form::Winkel, p).ergebnis(b) {
            Some(Ergebnis::Grad(g)) => g,
            x => panic!("{x:?}"),
        };
        let b = bild();
        assert!((grad(&[(4.0, 0.0), (0.0, 0.0), (0.0, 3.0)], &b) - 90.0).abs() < 1e-9);
        // 4 Spalten zu 0,5 mm und 1 Zeile zu 2 mm: 45°, nicht 14°
        assert!((grad(&[(4.0, 0.0), (0.0, 0.0), (4.0, 1.0)], &b) - 45.0).abs() < 1e-9);
        assert!((grad(&[(4.0, 0.0), (0.0, 0.0), (-4.0, 0.0)], &b) - 180.0).abs() < 1e-9);
        assert_eq!(m(Form::Winkel, &[(4.0, 0.0), (0.0, 0.0)]).ergebnis(&b), None);
        assert_eq!(m(Form::Winkel, &[(0.0, 0.0), (0.0, 0.0), (1.0, 1.0)]).ergebnis(&b), None);
    }

    #[test]
    fn beschriftung() {
        let r = m(Form::Rechteck, &[(2.0, 1.0), (5.0, 3.0)]);
        assert_eq!(r.text(&bild(), None).unwrap(), "Mittel 18,0 ± 5,5\nMin 12,0 · Max 24,0\n6,0 mm²");
        assert_eq!(r.text(&bild(), Some(0.1)).unwrap(), "SUV Mittel 1,80 ± 0,55\nSUV Min 1,20 · Max 2,40\n6,0 mm²");
        // Höchster Wert 1: drei Stellen dahinter
        let klein = Bild::fuer_test(2, 1, vec![0, 1], Some((1.0, 1.0)));
        assert_eq!(m(Form::Rechteck, &[(0.0, 0.0), (2.0, 1.0)]).text(&klein, None).unwrap(), "Mittel 0,500 ± 0,707\nMin 0,000 · Max 1,000\n2,0 mm²");
        let ohne = Bild::fuer_test(10, 8, (0..80).collect(), None);
        assert!(r.text(&ohne, None).unwrap().ends_with("\n6 Bildpunkte"));
    }
}
