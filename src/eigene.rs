//! Eigene Angaben zu einer PET-Serie: ersetzen die der Datei, ohne sie zu ändern. Nur für die laufende Sitzung.
use crate::zahlen::Zeichen;
use crate::suv::{Dateiwerte, GEWICHT, TAG, datum, uhrzeit};

#[derive(Debug, PartialEq)]
pub struct Nuklid {
    pub name: &'static str,
    /// Sekunden
    pub halbwertszeit: f64,
    /// Anteil der Zerfälle mit Positron
    pub positronen: f64,
}

impl Nuklid {
    /// Dasselbe Nuklid? Geräte rechnen mit leicht abweichenden Halbwertszeiten (Ga-68: 4098 statt 4070 s)
    pub fn wie(&self, halbwertszeit: f64) -> bool {
        (self.halbwertszeit / halbwertszeit - 1.0).abs() <= 0.01
    }
}

const fn n(name: &'static str, halbwertszeit: f64, positronen: f64) -> Nuklid {
    Nuklid { name, halbwertszeit, positronen }
}

/// Quelle: LNHB/DDEP, Table de Radionucléides, <http://www.lnhb.fr/nuclides/F-18_tables.pdf> usw., gelesen 29.12.2026.
/// Dort in h, min oder d. Positronenanteil aus dem Zerfallsschema (F-18, Ga-68, N-13, O-15), sonst die Hälfte der
/// 511-keV-Vernichtungsstrahlung. Y-86 fehlt dort und deshalb auch hier.
pub static NUKLIDE: [Nuklid; 10] = [
    n("F-18", 1.8289 * 3600.0, 0.9686),
    n("Ga-68", 67.83 * 60.0, 0.8888),
    n("C-11", 20.361 * 60.0, 0.9975),
    n("N-13", 9.9589 * 60.0, 0.998),
    n("O-15", 122.266, 0.999),
    n("Rb-82", 1.2652 * 60.0, 0.9545),
    n("Cu-64", 12.7004 * 3600.0, 0.1752),
    n("Zr-89", 78.42 * 3600.0, 0.228),
    n("I-124", 4.176 * 86400.0, 0.2206),
    n("Sc-44", 3.97 * 3600.0, 0.94),
];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Eigene {
    /// Sekunden seit 1970 in der Ortszeit der Aufnahme
    pub injektion: Option<f64>,
    pub nuklid: Option<&'static Nuklid>,
    /// kg
    pub gewicht: Option<f64>,
    /// cm; ändert SUVbw nicht
    pub groesse: Option<f64>,
    /// Aktivität zum Zeitpunkt der Injektion in Bq
    pub dosis: Option<f64>,
    /// In der Spritze verblieben: Bq und Uhrzeit der Messung (Sekunden seit Mitternacht)
    pub rest: Option<(f64, f64)>,
}

impl Eigene {
    pub fn aendert_suv(&self) -> bool {
        Eigene { groesse: None, ..*self } != Eigene::default()
    }

    /// Wirklich injizierte Aktivität: Der Spritzenrest wird auf die Injektion zurückgerechnet und abgezogen
    pub(crate) fn netto(&self, dosis: f64, injektion: f64, lambda: f64) -> Result<f64, String> {
        let Some((rest, uhr)) = self.rest else { return Ok(dosis) };
        // Die Messung, die der Injektion am nächsten liegt, auch über Mitternacht
        let abstand = (uhr - injektion + TAG / 2.0).rem_euclid(TAG) - TAG / 2.0;
        let rest = rest * (lambda * abstand).exp();
        if rest < dosis { Ok(dosis - rest) } else { Err("Restaktivität ist größer als die Aktivität der Spritze".into()) }
    }
}

/// Eingaben des Dialogs als Text; leer heißt: Wert der Datei
#[derive(Debug, Clone, Default)]
pub struct Eingabe {
    pub datum: String,
    pub uhrzeit: String,
    pub nuklid: Option<&'static Nuklid>,
    pub gewicht: String,
    pub groesse: String,
    pub dosis: String,
    pub rest: String,
    pub restzeit: String,
}

/// „29.12.2026“ → Sekunden seit 1970
pub fn lies_datum(s: &str) -> Option<f64> {
    let t: Vec<&str> = s.trim().split('.').collect();
    let [d, m, j] = t[..] else { return None };
    (j.len() == 4 && matches!(d.len(), 1..=2) && matches!(m.len(), 1..=2)).then(|| datum(&format!("{j}{m:0>2}{d:0>2}")))?
}

/// „9:05“ oder „09:05:30“ → Sekunden seit Mitternacht
pub fn lies_uhrzeit(s: &str) -> Option<f64> {
    let t: Vec<&str> = s.trim().split(':').collect();
    if !(2..=3).contains(&t.len()) || t[0].is_empty() || t[0].len() > 2 || t[1..].iter().any(|x| x.len() != 2) {
        return None;
    }
    uhrzeit(&format!("{:0>2}{}", t[0], t[1..].concat()))
}

pub fn datum_text(s: f64) -> String {
    let (mut j, mut tage) = (1970, (s / TAG).floor() as i64);
    let schalt = |j: i64| (j % 4 == 0 && j % 100 != 0) || j % 400 == 0;
    while tage < 0 {
        j -= 1;
        tage += 365 + schalt(j) as i64;
    }
    while tage >= 365 + schalt(j) as i64 {
        tage -= 365 + schalt(j) as i64;
        j += 1;
    }
    let mut m = 0;
    let laenge = |m: usize| [31, 28 + schalt(j) as i64, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m];
    while tage >= laenge(m) {
        tage -= laenge(m);
        m += 1;
    }
    format!("{:02}.{:02}.{j}", tage + 1, m + 1)
}

pub fn uhrzeit_text(s: f64) -> String {
    let s = s.floor() as i64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn zahl(s: &str, name: &str, bereich: std::ops::RangeInclusive<f64>, einheit: &str, z: &Zeichen) -> Result<Option<f64>, String> {
    if s.trim().is_empty() {
        return Ok(None);
    }
    let v = z.lies(s).map_err(|e| format!("{name}: {e}"))?;
    if !bereich.contains(&v) {
        let (von, bis) = (z.text(*bereich.start(), 3), z.text(*bereich.end(), 3));
        return Err(format!("{name} muss zwischen {von} und {bis} {einheit} liegen"));
    }
    Ok(Some(v))
}

impl Eingabe {
    pub fn lies(&self, datei: &Dateiwerte, z: &Zeichen) -> Result<Eigene, String> {
        let leer = |s: &str| s.trim().is_empty();
        let injektion = if leer(&self.datum) && leer(&self.uhrzeit) {
            None
        } else {
            let tag = if leer(&self.datum) {
                datei.injektion.0.ok_or("Datum der Injektion fehlt")?
            } else {
                lies_datum(&self.datum).ok_or("Datum bitte als TT.MM.JJJJ")?
            };
            let uhr = if leer(&self.uhrzeit) {
                datei.injektion.1.ok_or("Uhrzeit der Injektion fehlt")?
            } else {
                lies_uhrzeit(&self.uhrzeit).ok_or("Uhrzeit bitte als HH:MM oder HH:MM:SS")?
            };
            Some(tag + uhr)
        };
        let rest = match (zahl(&self.rest, "Restaktivität", 0.0..=1e5, "MBq", z)?, leer(&self.restzeit)) {
            (None, true) => None,
            (Some(r), false) => Some((r * 1e6, lies_uhrzeit(&self.restzeit).ok_or("Messzeit des Rests bitte als HH:MM")?)),
            (Some(_), true) => return Err("Messzeit der Restaktivität fehlt".into()),
            (None, false) => return Err("Restaktivität fehlt".into()),
        };
        Ok(Eigene {
            injektion,
            // Dasselbe wie in der Datei ist keine Änderung: Ihre Halbwertszeit steckt schon in den Messwerten
            nuklid: self.nuklid.filter(|n| !datei.halbwertszeit.is_some_and(|t| n.wie(t))),
            gewicht: zahl(&self.gewicht, "Gewicht", GEWICHT, "kg", z)?,
            groesse: zahl(&self.groesse, "Größe", 20.0..=260.0, "cm", z)?,
            dosis: zahl(&self.dosis, "Aktivität", 0.1..=1e5, "MBq", z)?.map(|d| d * 1e6),
            rest,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DE: Zeichen = Zeichen { dezimal: ',', gruppe: Some('.') };

    #[test]
    fn eingaben_lesen() {
        assert_eq!(lies_datum("29.12.2026"), Some(1_798_502_400.0));
        assert_eq!(lies_datum("1.3.2000"), Some(951_868_800.0));
        assert_eq!(["29.2.2026", "29.12.26", "2026-12-29", "", "1.13.2026"].map(lies_datum), [None; 5]);
        assert_eq!((lies_uhrzeit("9:05"), lies_uhrzeit("23:59:30")), (Some(32700.0), Some(86370.0)));
        assert_eq!(["24:00", "9", "9:5", "0905", ":05"].map(lies_uhrzeit), [None; 5]);
        for t in ["01.01.1970", "29.02.2000", "31.12.2026", "01.03.1969"] {
            assert_eq!(datum_text(lies_datum(t).unwrap()), t);
        }
        assert_eq!(uhrzeit_text(32700.0), "09:05:00");

        let datei = Dateiwerte { injektion: (Some(1_798_502_400.0), Some(43200.0)), ..Default::default() };
        let e = |f: fn(&mut Eingabe)| {
            let mut e = Eingabe::default();
            f(&mut e);
            e.lies(&datei, &DE)
        };
        assert_eq!(e(|_| {}), Ok(Eigene::default()));
        assert_eq!(e(|e| e.gewicht = "72,5".into()).unwrap().gewicht, Some(72.5));
        assert_eq!(e(|e| e.dosis = "3.700".into()).unwrap().dosis, Some(3700e6));
        assert_eq!(e(|e| e.dosis = "370".into()).unwrap().dosis, Some(370e6));
        // Ga-68, wie es ein Gerät mit 4098 s führt, ist keine Änderung; F-18 schon
        let ga = Dateiwerte { halbwertszeit: Some(4098.0), ..Default::default() };
        let waehle = |i: usize| Eingabe { nuklid: Some(&NUKLIDE[i]), ..Default::default() }.lies(&ga, &DE).unwrap();
        assert!(!waehle(1).aendert_suv() && waehle(0).aendert_suv());
        // Nur die Uhrzeit geändert: Tag der Datei
        assert_eq!(e(|e| e.uhrzeit = "11:00".into()).unwrap().injektion, Some(1_798_502_400.0 + 39600.0));
        for (f, wort) in [
            ((|e| e.gewicht = "700".into()) as fn(&mut Eingabe), "zwischen"),
            (|e| e.gewicht = "NaN".into(), "Zahl wie"),
            (|e| e.gewicht = "72.5".into(), "Gewicht: Bitte 72,5 schreiben"),
            (|e| e.rest = "3.7".into(), "Restaktivität: Bitte 3,7"),
            (|e| e.groesse = "1,75".into(), "cm"),
            (|e| e.rest = "5".into(), "Messzeit"),
            (|e| e.datum = "heute".into(), "TT.MM.JJJJ"),
        ] {
            let r = e(f).unwrap_err();
            assert!(r.contains(wort), "{r}");
        }
    }
}
