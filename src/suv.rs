//! SUV nach Körpergewicht (SUVbw). Grundlage: DICOM PS3.3 C.8.9 und der herstellerneutrale Pseudocode der QIBA
//! (qibawiki.rsna.org, Fassung 26.06.2018). Anders als dort gilt: Widersprüchliche oder fehlende Angaben ergeben
//! keinen SUV, und der Bezugszeitpunkt der Zerfallskorrektur wird aus Zerfallsfaktor und Frame Reference Time bestimmt;
//! widersprechen sie sich, gibt es keinen SUV.
use crate::eigene::{Eigene, NUKLIDE, Nuklid};
use crate::tags;
use dicom_core::Tag;
use dicom_dictionary_std::tags as t;
use dicom_object::InMemDicomObject;

/// Zulässiger Widerspruch zwischen Zeitangaben und Zerfallsfaktor (1 % des SUV)
const TOLERANZ: f64 = 0.01;
pub(crate) const GEWICHT: std::ops::RangeInclusive<f64> = 0.3..=500.0;
/// Zeitangaben sind oft auf ganze Sekunden gerundet
const RUNDUNG: f64 = 2.0;
/// Bei dynamischen Aufnahmen beginnt die Messung kurz vor der Injektion
const VORLAUF: f64 = 300.0;
/// Längere Abstände zwischen Injektion und Aufnahme sind eher Tippfehler (in Halbwertszeiten)
const SPAETESTENS: f64 = 5.0;
pub(crate) const TAG: f64 = 86400.0;

type Erg<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Injektion {
    /// Datum und Uhrzeit, Sekunden seit 1970 in der Ortszeit der Datei
    Voll(f64),
    /// Nur Uhrzeit, Sekunden seit Mitternacht
    Uhrzeit(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Korrektur {
    Keine,
    Beginn,
    Gabe,
}

/// Was für alle Bilder einer Serie gleich sein muss. Err: warum die Datei die Angabe nicht liefert
#[derive(Debug, Clone, PartialEq)]
struct Gabe {
    injektion: Erg<Injektion>,
    dosis: Erg<f64>,
    halbwertszeit: Erg<f64>,
    gewicht: Erg<f64>,
    korrektur: Korrektur,
    /// Anteil der Positronenzerfälle, mit dem das Gerät kalibriert hat
    anteil: Option<f64>,
}

impl Dateiwerte {
    /// Was in der Serie wechselt, ist kein Wert der Datei
    pub(crate) fn vereine(&mut self, b: Dateiwerte) {
        fn gleich<T: PartialEq>(a: &mut Option<T>, b: Option<T>) {
            if *a != b {
                *a = None;
            }
        }
        gleich(&mut self.nuklid, b.nuklid);
        gleich(&mut self.halbwertszeit, b.halbwertszeit);
        gleich(&mut self.gewicht, b.gewicht);
        gleich(&mut self.groesse, b.groesse);
        gleich(&mut self.dosis, b.dosis);
        gleich(&mut self.injektion.0, b.injektion.0);
        gleich(&mut self.injektion.1, b.injektion.1);
        self.aufnahme = self.aufnahme.min(b.aufnahme);
    }
}

/// Angaben der Datei zum Anzeigen neben eigenen Werten
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dateiwerte {
    pub nuklid: Option<String>,
    pub halbwertszeit: Option<f64>,
    pub gewicht: Option<f64>,
    /// in cm
    pub groesse: Option<f64>,
    pub dosis: Option<f64>,
    /// Tag und Uhrzeit in Sekunden; der Tag fehlt, wenn die Datei nur eine Uhrzeit nennt
    pub injektion: (Option<f64>, Option<f64>),
    pub aufnahme: f64,
}

/// Nur für diese ist belegt, dass die Frame Reference Time ab dem Bezugszeitpunkt der Zerfallskorrektur zählt
/// (QIBA; arXiv 2410.13348). Laut Norm zählt sie nur ab der Series Time, die alles Mögliche bedeuten kann.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Hersteller {
    Ge,
    SiemensPhilips,
    #[default]
    Andere,
}

/// Zeitangaben eines Bildes in Sekunden
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Zeiten {
    serie: Option<f64>,
    aufnahme: f64,
    hersteller: Hersteller,
    getriggert: bool,
    /// Beginn der Untersuchung nach GE
    ge: Option<f64>,
    dauer: Option<f64>,
    zerfallsfaktor: Option<f64>,
    /// Frame Reference Time
    abstand: Option<f64>,
}

/// SUV-Angaben eines Bildes
#[derive(Debug, Clone, PartialEq)]
pub enum Angaben {
    /// Der Faktor von Messwert zu SUV steht in der Datei; dazu, falls vorhanden, was man zum Nachrechnen braucht
    Direkt(f64, Option<Box<Aktivitaet>>),
    /// Messwert mal `je_wert` ergibt Bq/ml; der SUV folgt aus Dosis, Gewicht und Zerfall
    Aktivitaet(Box<Aktivitaet>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Aktivitaet {
    je_wert: f64,
    gabe: Gabe,
    zeiten: Zeiten,
    groesse: Option<f64>,
    nuklid: Option<String>,
}

impl Aktivitaet {
    pub fn dateiwerte(&self) -> Dateiwerte {
        let g = &self.gabe;
        Dateiwerte {
            nuklid: self.nuklid.clone(),
            halbwertszeit: g.halbwertszeit.clone().ok(),
            gewicht: g.gewicht.clone().ok(),
            groesse: self.groesse,
            dosis: g.dosis.clone().ok(),
            injektion: match g.injektion {
                Ok(Injektion::Voll(p)) => (Some((p / TAG).floor() * TAG), Some(p.rem_euclid(TAG))),
                Ok(Injektion::Uhrzeit(u)) => (None, Some(u)),
                Err(_) => (None, None),
            },
            aufnahme: self.zeiten.aufnahme,
        }
    }
}

/// Tage seit 1970 (gregorianisch)
fn tage(j: i64, m: i64, d: i64) -> i64 {
    let j = if m <= 2 { j - 1 } else { j };
    let (aera, jj) = (j.div_euclid(400), j.rem_euclid(400));
    let tj = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    aera * 146_097 + jj * 365 + jj / 4 - jj / 100 + tj - 719_468
}

fn ziffern(s: &str, von: usize, n: usize) -> Option<i64> {
    let z = s.get(von..von + n)?;
    z.bytes().all(|b| b.is_ascii_digit()).then(|| z.parse().ok())?
}

/// „20261229“ → Sekunden seit 1970 um Mitternacht
pub(crate) fn datum(s: &str) -> Option<f64> {
    let s = s.replace('.', "");
    let (j, m, d) = (ziffern(&s, 0, 4)?, ziffern(&s, 4, 2)?, ziffern(&s, 6, 2)?);
    let monat = |m| tage(if m == 13 { j + 1 } else { j }, if m == 13 { 1 } else { m }, 1);
    (s.len() == 8 && j >= 1900 && (1..=12).contains(&m) && d >= 1 && d <= monat(m + 1) - monat(m)).then(|| tage(j, m, d) as f64 * TAG)
}

/// „134500.25“ → Sekunden seit Mitternacht; mindestens Stunde und Minute
pub(crate) fn uhrzeit(s: &str) -> Option<f64> {
    let s = s.replace(':', "");
    let (ganz, bruch) = s.split_once('.').unwrap_or((&s, ""));
    let (h, m) = (ziffern(ganz, 0, 2)?, ziffern(ganz, 2, 2)?);
    let sek = match ganz.len() {
        4 if bruch.is_empty() => 0,
        6 => ziffern(ganz, 4, 2)?,
        _ => return None,
    };
    let b = if bruch.is_empty() { 0.0 } else { ziffern(bruch, 0, bruch.len()).filter(|_| bruch.len() <= 6)? as f64 / 10f64.powi(bruch.len() as i32) };
    (h < 24 && m < 60 && sek <= 60).then(|| (h * 3600 + m * 60 + sek) as f64 + b)
}

/// „+0100“ → Sekunden
fn versatz(s: &str) -> Option<f64> {
    let z = match s.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let (h, m) = (ziffern(s, 1, 2)?, ziffern(s, 3, 2)?);
    (s.len() == 5 && h <= 14 && m < 60).then(|| (z * (h * 3600 + m * 60)) as f64)
}

/// Datum und Uhrzeit in einem Feld: Ortszeit und, falls genannt, Versatz zu UTC
fn zeitpunkt(s: &str) -> Option<(f64, Option<f64>)> {
    let (s, v) = match s.rfind(['+', '-']) {
        Some(i) => (&s[..i], Some(versatz(&s[i..])?)),
        None => (s, None),
    };
    Some((datum(s.get(..8)?)? + uhrzeit(s.get(8..)?)?, v))
}

/// Datum und Uhrzeit aus zwei Feldern derselben Ebene; None, wenn beide fehlen
fn zeitpaar(o: &InMemDicomObject, d: Tag, z: Tag, name: &str) -> Erg<Option<f64>> {
    match (tags::text(o, d), tags::text(o, z)) {
        (None, None) => Ok(None),
        (Some(d), Some(z)) => match (datum(&d), uhrzeit(&z)) {
            (Some(d), Some(z)) => Ok(Some(d + z)),
            _ => Err(format!("{name} ist unlesbar")),
        },
        _ => Err(format!("{name} ist unvollständig")),
    }
}

/// Text eines privaten Felds. Ohne Kenntnis des Typs (UN) kommt er als Bytes an.
fn privattext(e: &dicom_object::mem::InMemElement) -> Option<String> {
    let s = match e.vr() {
        dicom_core::VR::UN | dicom_core::VR::OB => String::from_utf8(e.to_bytes().ok()?.into_owned()).ok()?,
        _ => e.to_str().ok()?.into_owned(),
    };
    let s = s.trim_matches([' ', '\0']).to_string();
    (!s.is_empty()).then_some(s)
}

/// Privates Feld nur bei passendem Hersteller-Eintrag
fn privat(o: &InMemDicomObject, gruppe: u16, hersteller: &str, nr: u8) -> Option<String> {
    let passt = |b: &u16| o.get(Tag(gruppe, *b)).and_then(privattext).as_deref() == Some(hersteller);
    let block = (0x10..=0xFFu16).find(passt)?;
    privattext(o.get(Tag(gruppe, block << 8 | nr as u16))?)
}

fn gabe(o: &InMemDicomObject) -> Erg<Gabe> {
    let korrektur = match tags::text(o, t::DECAY_CORRECTION).as_deref() {
        Some("NONE") => Korrektur::Keine,
        Some("START") => Korrektur::Beginn,
        Some("ADMIN") => Korrektur::Gabe,
        _ => return Err("Art der Zerfallskorrektur fehlt".into()),
    };
    let folge = o.get(t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE).and_then(|e| e.items()).unwrap_or(&[]);
    let r = match folge {
        [r] => r,
        [] => return Err("Angaben zum Radiopharmakon fehlen".into()),
        _ => return Err("Mehrere Radiopharmaka angegeben".into()),
    };
    let zahl = |o, tag, name: &str, bereich: std::ops::RangeInclusive<f64>| -> Erg<f64> {
        let z = tags::zahl(o, tag).filter(|z| *z > 0.0).ok_or(format!("{name} fehlt"))?;
        if bereich.contains(&z) { Ok(z) } else { Err(format!("{name} ist unglaubwürdig ({z})")) }
    };
    let halbwertszeit = zahl(r, t::RADIONUCLIDE_HALF_LIFE, "Halbwertszeit", 10.0..=1e8);
    Ok(Gabe {
        gewicht: zahl(o, t::PATIENT_WEIGHT, "Körpergewicht", GEWICHT),
        dosis: zahl(r, t::RADIONUCLIDE_TOTAL_DOSE, "Injizierte Aktivität", 1e5..=1e11),
        injektion: injektion(o, r, halbwertszeit.clone().unwrap_or(0.0)),
        halbwertszeit,
        korrektur,
        anteil: tags::zahl(r, t::RADIONUCLIDE_POSITRON_FRACTION).filter(|a| *a > 0.0 && *a <= 1.0),
    })
}

/// Name des Nuklids, wie ihn die Datei nennt
fn nuklid(o: &InMemDicomObject) -> Option<String> {
    let r = tags::erstes(o, t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE, 0)?;
    tags::erstes(r, t::RADIONUCLIDE_CODE_SEQUENCE, 0).and_then(|c| tags::text(c, t::CODE_MEANING))
}

fn injektion(o: &InMemDicomObject, r: &InMemDicomObject, halbwertszeit: f64) -> Erg<Injektion> {
    let nur_zeit = match tags::text(r, t::RADIOPHARMACEUTICAL_START_TIME) {
        Some(s) => Some(uhrzeit(&s).ok_or("Injektionszeit ist unlesbar")?),
        None => None,
    };
    let Some(s) = tags::text(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME) else {
        return nur_zeit.map(Injektion::Uhrzeit).ok_or("Injektionszeit fehlt".into());
    };
    let (mut p, v) = zeitpunkt(&s).ok_or("Injektionszeit ist unlesbar")?;
    let erlaubt = (halbwertszeit * TOLERANZ).clamp(1.0, 60.0);
    let gleich = |p: f64| nur_zeit.map(|z| ((p - z + TAG / 2.0).rem_euclid(TAG) - TAG / 2.0).abs() <= erlaubt);
    if let Some(v) = v {
        let datei = match tags::text(o, t::TIMEZONE_OFFSET_FROM_UTC) {
            Some(d) => Some(versatz(&d).ok_or("Zeitzone der Datei ist unlesbar")?),
            None => None,
        };
        match datei {
            Some(d) => p += d - v,
            // Die reine Uhrzeit zählt laut Norm wie die Series Time; stimmt sie überein, ist die Zeitzone dieselbe
            None if gleich(p) == Some(true) => {}
            None => return Err("Zeitzone der Injektionszeit ist unklar".into()),
        }
    }
    if gleich(p) == Some(false) {
        return Err("Zwei verschiedene Injektionszeiten angegeben".into());
    }
    Ok(Injektion::Voll(p))
}

/// Injektion und Beginn der Aufnahme eines Bildes, wie sie in der Datei stehen; auch wenn es keinen SUV gibt
pub(crate) struct Zeitpunkte {
    /// Fehlt sie oder ist sie unbrauchbar, kann der Benutzer sie trotzdem angegeben haben
    injektion: Erg<Injektion>,
    /// Unendlich, wenn unbekannt: Dann bleibt offen, ob ein Tag dazwischen liegt
    halbwertszeit: f64,
    aufnahme: f64,
}

impl Zeitpunkte {
    pub(crate) fn lies(o: &InMemDicomObject) -> Erg<Self> {
        let folge = o.get(t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE).and_then(|e| e.items()).unwrap_or(&[]);
        let r = match folge {
            [r] => Ok(r),
            [] => Err("keine Angabe zur Injektion".to_string()),
            _ => Err("mehrere Radiopharmaka angegeben".to_string()),
        };
        let halbwertszeit = r.as_ref().ok().and_then(|r| tags::zahl(r, t::RADIONUCLIDE_HALF_LIFE)).filter(|z| *z > 0.0);
        Ok(Zeitpunkte {
            injektion: r.and_then(|r| injektion(o, r, halbwertszeit.unwrap_or(0.0))),
            halbwertszeit: halbwertszeit.unwrap_or(f64::INFINITY),
            aufnahme: zeitpaar(o, t::ACQUISITION_DATE, t::ACQUISITION_TIME, "Aufnahmezeit")?.ok_or("Aufnahmezeit fehlt")?,
        })
    }

    /// Sekunden von der Injektion bis zur frühesten Aufnahme; true: Der Tag der Injektion ist angenommen
    pub(crate) fn abstand(alle: &[Self], eigene: Option<f64>) -> Erg<(f64, bool)> {
        let erste = alle.iter().map(|z| z.aufnahme).fold(f64::INFINITY, f64::min);
        if let Some(e) = eigene {
            return Ok((erste - e, false));
        }
        let z = alle.first().ok_or("keine Bilder")?;
        if alle.iter().any(|x| x.injektion != z.injektion) {
            return Err("Injektionszeit wechselt innerhalb der Serie".into());
        }
        let i = injektion_der_datei(&z.injektion, z.halbwertszeit, erste)?;
        Ok((erste - i, matches!(z.injektion, Ok(Injektion::Uhrzeit(_)))))
    }
}

impl Angaben {
    /// None, wenn das Bild kein PET-Bild ist
    pub fn lies(o: &InMemDicomObject) -> Option<Erg<Self>> {
        (tags::text(o, t::MODALITY).as_deref() == Some("PT")).then(|| Self::lies_pet(o))
    }

    fn lies_pet(o: &InMemDicomObject) -> Erg<Self> {
        if tags::ganz(o, t::NUMBER_OF_FRAMES).is_some_and(|n| n > 1) || o.get(t::SHARED_FUNCTIONAL_GROUPS_SEQUENCE).is_some() {
            return Err("SUV aus Mehrbilddateien wird noch nicht unterstützt".into());
        }
        let positiv = |z: Option<String>| z.and_then(|s| s.parse::<f64>().ok()).filter(|z| z.is_finite() && *z > 0.0);
        let korrekturen: Vec<String> =
            tags::text(o, t::CORRECTED_IMAGE).unwrap_or_default().split('\\').map(|s| s.trim().to_string()).collect();
        let hat = |x: &str| korrekturen.iter().any(|k| k == x);
        let einheit = tags::text(o, t::UNITS).ok_or("Einheit der Messwerte fehlt")?;
        // Die Rechnung setzt den Umrechnungsfaktor der Datei voraus
        if tags::zahl(o, t::RESCALE_SLOPE).is_none() || tags::zahl(o, t::RESCALE_INTERCEPT).is_none() {
            return Err("Umrechnung in Messwerte fehlt".into());
        }
        if einheit == "GML" {
            return match tags::text(o, t::SUV_TYPE).as_deref() {
                // Ohne Angabe gilt laut Norm das Körpergewicht (PS3.3 C.8.9.1.1.3)
                None | Some("BW") => Ok(Angaben::Direkt(1.0, None)),
                Some(x) => Err(format!("Die Datei enthält einen anderen SUV ({x})")),
            };
        }
        if !matches!(einheit.as_str(), "BQML" | "CNTS") {
            return Err(format!("Aus der Einheit {einheit} lässt sich kein SUV berechnen"));
        }
        if !hat("ATTN") {
            return Err("Bild ist nicht schwächungskorrigiert".into());
        }
        if einheit == "CNTS" {
            const PHILIPS: &str = "Philips PET Private Group";
            let je_wert = positiv(privat(o, 0x7053, PHILIPS, 0x09));
            let akt = || Self::aktivitaet(o, je_wert.ok_or("Umrechnung von Zählimpulsen in Aktivität fehlt")?, &hat);
            return match positiv(privat(o, 0x7053, PHILIPS, 0x00)).filter(|_| hat("DECY")) {
                Some(f) => Ok(Angaben::Direkt(f, akt().ok())),
                None => Ok(Angaben::Aktivitaet(akt()?)),
            };
        }
        Ok(Angaben::Aktivitaet(Self::aktivitaet(o, 1.0, &hat)?))
    }

    fn aktivitaet(o: &InMemDicomObject, je_wert: f64, hat: &dyn Fn(&str) -> bool) -> Erg<Box<Aktivitaet>> {
        let gabe = gabe(o)?;
        // Bei getriggerten Bildern ist die Zähldauer nicht die Zeitspanne, über die der Zerfall läuft
        let getriggert = tags::text(o, t::SERIES_TYPE).is_some_and(|s| s.starts_with("GATED"));
        if getriggert && gabe.korrektur == Korrektur::Keine {
            return Err("Getriggerte Aufnahme ohne Zerfallskorrektur".into());
        }
        if hat("DECY") != (gabe.korrektur != Korrektur::Keine) {
            return Err("Angaben zur Zerfallskorrektur widersprechen sich".into());
        }
        let sek = |tag, teiler: f64| tags::zahl(o, tag).filter(|z| *z > 0.0).map(|z| z / teiler);
        let zeiten = Zeiten {
            serie: zeitpaar(o, t::SERIES_DATE, t::SERIES_TIME, "Zeitpunkt der Serie")?,
            aufnahme: zeitpaar(o, t::ACQUISITION_DATE, t::ACQUISITION_TIME, "Aufnahmezeit")?.ok_or("Aufnahmezeit fehlt")?,
            getriggert,
            hersteller: match tags::text(o, t::MANUFACTURER).unwrap_or_default().to_uppercase() {
                h if h.starts_with("GE ") || h == "GE" || h.contains("GENERAL ELECTRIC") => Hersteller::Ge,
                h if h.contains("SIEMENS") || h.contains("PHILIPS") => Hersteller::SiemensPhilips,
                _ => Hersteller::Andere,
            },
            ge: privat(o, 0x0009, "GEMS_PETD_01", 0x0D).and_then(|s| zeitpunkt(&s)).filter(|z| z.1.is_none()).map(|z| z.0),
            dauer: sek(t::ACTUAL_FRAME_DURATION, 1000.0),
            zerfallsfaktor: sek(t::DECAY_FACTOR, 1.0),
            abstand: tags::zahl(o, t::FRAME_REFERENCE_TIME).filter(|z| *z >= 0.0).map(|z| z / 1000.0),
        };
        Ok(Box::new(Aktivitaet {
            je_wert,
            gabe,
            zeiten,
            groesse: tags::zahl(o, t::PATIENT_SIZE).filter(|g| *g > 0.0).map(|g| g * 100.0),
            nuklid: nuklid(o),
        }))
    }
}

/// Mittlere Aktivität während der Aufnahme im Verhältnis zu der am Anfang
fn mittel(lambda: f64, dauer: f64) -> f64 {
    let x = lambda * dauer;
    if x < 1e-9 { 1.0 } else { -(-x).exp_m1() / x }
}

/// Mittelwert der Angaben aller Bilder, wenn sie sich einig sind
fn einig(lambda: f64, z: &[Zeiten], f: impl Fn(&Zeiten) -> Option<f64>) -> Option<f64> {
    // Abstände zur ersten Aufnahme mitteln: Zeiten seit 1970 sind dafür zu groß
    let null = z.first()?.aufnahme;
    let alle: Vec<f64> = z.iter().map(|z| Some(f(z)? - null)).collect::<Option<_>>()?;
    let m = alle.iter().sum::<f64>() / alle.len() as f64;
    alle.iter().all(|a| (a - m).abs() * lambda <= TOLERANZ).then_some(null + m)
}

/// Bezugszeitpunkte, die sich aus dem Zerfallsfaktor ergeben. None: keine Aussage; leer: in sich widersprüchlich.
/// Ob er den Zerfall während der Aufnahme enthält, lässt die Norm offen, daher bis zu zwei.
fn aus_faktor(lambda: f64, z: &[Zeiten]) -> Option<Vec<f64>> {
    // Philips schreibt immer 1, auch wenn korrigiert wurde
    if z.iter().any(|z| z.zerfallsfaktor.is_none()) || z.iter().all(|z| z.zerfallsfaktor == Some(1.0)) {
        return None;
    }
    let ohne = |z: &Zeiten| Some(z.aufnahme - z.zerfallsfaktor?.ln() / lambda);
    let mit = |z: &Zeiten| Some(ohne(z)? + schwerpunkt(lambda, z.dauer?));
    Some([einig(lambda, z, mit), einig(lambda, z, ohne)].into_iter().flatten().collect())
}

/// Dasselbe aus der Frame Reference Time
fn aus_abstand(lambda: f64, z: &[Zeiten]) -> Option<Vec<f64>> {
    if z.iter().any(|z| z.abstand.is_none() || z.dauer.is_none()) {
        return None;
    }
    let ge = z.iter().all(|z| z.hersteller == Hersteller::Ge);
    // Lauter Nullen sind ein Platzhalter, außer bei GE mit einem Bett: Dort heißt 0 „bezogen auf den Beginn“
    if z.iter().all(|z| z.abstand == Some(0.0)) && !(ge && z.iter().all(|x| x.aufnahme == z[0].aufnahme)) {
        return None;
    }
    let ab_beginn = |z: &Zeiten| Some(z.aufnahme - z.abstand?);
    let ab_mitte = |z: &Zeiten| Some(ab_beginn(z)? + schwerpunkt(lambda, z.dauer?));
    let mut b = vec![einig(lambda, z, ab_mitte)];
    // GE zählt bis zum Beginn der Aufnahme statt bis zum Zeitpunkt der mittleren Aktivität; bei Unbekannten ist beides möglich
    if z.iter().all(|z| z.hersteller != Hersteller::SiemensPhilips) {
        b.push(einig(lambda, z, ab_beginn));
    }
    Some(b.into_iter().flatten().collect())
}

/// Zeit vom Beginn der Aufnahme bis zu dem Augenblick, in dem die Aktivität ihrem Mittel entspricht
fn schwerpunkt(lambda: f64, dauer: f64) -> f64 {
    -mittel(lambda, dauer).ln() / lambda
}

/// Zeitpunkt, auf den die Aktivität der Serie bei „START“ bezogen ist
fn bezugszeitpunkt(lambda: f64, z: &[Zeiten]) -> Erg<f64> {
    let unklar = || Err("Bezugszeitpunkt der Zerfallskorrektur ist unklar".into());
    let gleich = |a: f64, b: f64| (a - b).abs() * lambda <= TOLERANZ;
    let erste = z.iter().map(|z| z.aufnahme).fold(f64::INFINITY, f64::min);
    let gemeinsam = |f: fn(&Zeiten) -> Option<f64>| f(&z[0]).filter(|a| z.iter().all(|z| f(z) == Some(*a)));
    let serie = gemeinsam(|z| z.serie).filter(|s| *s <= erste + 1.0);
    let ge = gemeinsam(|z| z.ge);
    let mut moeglich: Vec<f64> = match (aus_faktor(lambda, z), aus_abstand(lambda, z)) {
        (Some(f), Some(a)) => f.into_iter().filter(|f| a.iter().any(|a| gleich(*f, *a))).collect(),
        (Some(f), None) => f,
        (None, Some(a)) if z.iter().all(|z| z.hersteller != Hersteller::Andere) => a,
        (None, Some(a)) => a.into_iter().filter(|a| gleich(*a, erste)).collect(),
        (None, None) => serie.into_iter().chain(ge).filter(|s| gleich(*s, erste)).collect(),
    };
    // „START“ heißt Beginn: Ein Bezug nach der ersten Aufnahme beruht auf einer falschen Deutung
    moeglich.retain(|m| *m <= erste || gleich(*m, erste));
    // Von dem, was die Datei als Beginn nennt, das mit dem errechneten Zeitpunkt Übereinstimmende
    let genau = RUNDUNG.min(TOLERANZ / lambda);
    let genannt: Vec<f64> = [serie, ge, Some(erste)]
        .into_iter()
        .flatten()
        .filter(|k| moeglich.iter().any(|m| (m - k).abs() <= genau))
        .collect();
    // Bei getriggerten Bildern rechnen Zerfallsfaktor und Abstand womöglich beide mit der falschen Dauer
    if genannt.is_empty() && z.iter().any(|z| z.getriggert) {
        return unklar();
    }
    let auswahl = if genannt.is_empty() { &moeglich } else { &genannt };
    match auswahl.first() {
        Some(b) if auswahl.iter().all(|a| gleich(*a, *b)) => Ok(*b),
        _ => unklar(),
    }
}

/// Zeitpunkt der Injektion nach der Datei
fn injektion_der_datei(i: &Erg<Injektion>, halbwertszeit: f64, erste: f64) -> Erg<f64> {
    match i.clone()? {
        Injektion::Voll(p) => Ok(p),
        Injektion::Uhrzeit(_) if halbwertszeit > TAG / 2.0 => Err("Datum der Injektion fehlt".into()),
        Injektion::Uhrzeit(u) => {
            let heute = (erste / TAG).floor() * TAG + u;
            // Injektion vor, Aufnahme nach Mitternacht
            Ok(if heute > erste + VORLAUF { heute - TAG } else { heute })
        }
    }
}

/// Zeitpunkt, auf den die Werte bei „ADMIN“ bezogen sind: die Injektion, von der das Gerät ausging. Eine eigene
/// Injektionszeit ändert ihn nicht.
fn bezug_der_gabe(datei: Erg<f64>, uhrzeit: &Erg<Injektion>, eigene: Option<f64>, lambda: f64, z: &[Zeiten]) -> Erg<f64> {
    let gleich = |a: f64, b: f64| (a - b).abs() * lambda <= TOLERANZ;
    let moeglich = aus_faktor(lambda, z);
    let passt = |i: f64| moeglich.as_ref().is_none_or(|b| b.iter().any(|b| gleich(*b, i)));
    // Nennt die Datei nur die Uhrzeit, darf der Tag vom Benutzer kommen
    let ergaenzt = match (uhrzeit, eigene) {
        (Ok(Injektion::Uhrzeit(u)), Some(e)) if (e.rem_euclid(TAG) - u).abs() <= 60.0 => Some(e),
        _ => None,
    };
    match datei.or_else(|e| ergaenzt.ok_or(e)) {
        Ok(i) if passt(i) => Ok(i),
        Ok(_) => Err("Zerfallsfaktor passt nicht zur Injektionszeit".into()),
        Err(e) => match moeglich.as_deref() {
            Some([b, rest @ ..]) if rest.iter().all(|r| gleich(*r, *b)) => Ok(*b),
            _ => Err(e),
        },
    }
}

/// Faktor von Messwert zu SUVbw für jedes Bild. Fehlt er für eines, gibt es für die ganze Serie keinen SUV.
/// Eigene Werte ersetzen die der Datei. Sie ändern nur die Rechnung, nicht, was das Gerät mit den Messwerten gemacht hat.
pub fn faktoren<'a>(bilder: impl IntoIterator<Item = &'a Erg<Angaben>>, eigene: &Eigene) -> Erg<Vec<f64>> {
    let mut direkt = Vec::new();
    let mut akt: Vec<&Aktivitaet> = Vec::new();
    // Fertige Faktoren, die nachgerechnet werden
    let mut fertig = Vec::new();
    for b in bilder {
        match b.as_ref().map_err(Clone::clone)? {
            // Eigene Werte: nachrechnen statt den fertigen Faktor zu nehmen
            Angaben::Direkt(f, Some(a)) if eigene.aendert_suv() => {
                fertig.push(*f);
                akt.push(a);
            }
            Angaben::Direkt(f, _) => direkt.push(*f),
            Angaben::Aktivitaet(a) => akt.push(a),
        }
    }
    // Nur wenn die eigene Rechnung den Faktor des Herstellers trifft, darf sie ihn ersetzen
    if !fertig.is_empty() {
        let gleich = |r: &[f64]| r.len() == fertig.len() && r.iter().zip(&fertig).all(|(a, b)| (a / b - 1.0).abs() <= 2.0 * TOLERANZ);
        if rechne(&[], &akt, &Eigene::default()).is_ok_and(|r| !gleich(&r)) {
            return Err("Der fertige SUV-Faktor der Datei passt nicht zu ihren Angaben, eigene lassen sich nicht anwenden".into());
        }
    }
    rechne(&direkt, &akt, eigene)
}

fn rechne(direkt: &[f64], akt: &[&Aktivitaet], eigene: &Eigene) -> Erg<Vec<f64>> {
    let Some(erstes) = akt.first() else {
        return match direkt.is_empty() {
            true => Err("Keine PET-Bilder".into()),
            false if eigene.aendert_suv() => Err("Die Datei enthält fertige SUV, eigene Angaben lassen sich nicht anwenden".into()),
            false => Ok(direkt.to_vec()),
        };
    };
    // Was der Benutzer ersetzt, darf in der Datei fehlen oder wechseln
    let ersetzt = |g: &Gabe| Gabe {
        gewicht: eigene.gewicht.map_or(g.gewicht.clone(), Ok),
        dosis: eigene.dosis.map_or(g.dosis.clone(), Ok),
        injektion: match eigene.injektion {
            Some(i) if g.korrektur != Korrektur::Gabe => Ok(Injektion::Voll(i)),
            _ => g.injektion.clone(),
        },
        ..g.clone()
    };
    let g = ersetzt(&erstes.gabe);
    for a in akt {
        let h = ersetzt(&a.gabe);
        // Erst die fehlende Angabe nennen, dann den Unterschied
        h.gewicht.as_ref().and(h.dosis.as_ref()).map_err(Clone::clone)?;
        if !direkt.is_empty() || h != g {
            return Err("Angaben zu Dosis, Zeit oder Gewicht wechseln innerhalb der Serie".into());
        }
    }
    let (gewicht, dosis) = (g.gewicht.clone()?, g.dosis.clone()?);
    if !GEWICHT.contains(&gewicht) {
        return Err(format!("Körpergewicht ist unglaubwürdig ({gewicht})"));
    }
    let zeiten: Vec<Zeiten> = akt.iter().map(|a| a.zeiten).collect();
    let erste = zeiten.iter().map(|z| z.aufnahme).fold(f64::INFINITY, f64::min);

    // Halbwertszeit, mit der das Gerät gerechnet hat, und die des Nuklids, das wirklich gespritzt wurde
    let anderes = eigene.nuklid.filter(|n| g.halbwertszeit.as_ref().map_or(true, |t| !n.wie(*t)));
    let halbwertszeit = match (&g.halbwertszeit, anderes) {
        (_, Some(n)) => n.halbwertszeit,
        (Ok(t), None) => *t,
        (Err(e), None) => return Err(e.clone()),
    };
    let lambda = std::f64::consts::LN_2 / halbwertszeit;
    let geraet = match (&g.halbwertszeit, g.korrektur) {
        (Ok(t), _) => std::f64::consts::LN_2 / t,
        (Err(_), Korrektur::Keine) => lambda,
        // Ohne Angabe muss der Zerfallsfaktor über mehrere Aufnahmezeiten belegen, dass es dieses Nuklid war
        (Err(_), _) => {
            let verschieden = zeiten.iter().any(|z| (z.aufnahme - erste) * lambda > 10.0 * TOLERANZ);
            let passt = |t: f64| aus_faktor(std::f64::consts::LN_2 / t, &zeiten).is_some_and(|b| !b.is_empty());
            let auch = NUKLIDE.iter().any(|n| !n.wie(halbwertszeit) && passt(n.halbwertszeit));
            if !verschieden || !passt(halbwertszeit) || auch {
                return Err("Halbwertszeit fehlt in der Datei; womit das Gerät korrigiert hat, ist nicht nachweisbar".into());
            }
            lambda
        }
    };
    // Zwei Fragen: Von welcher Injektion ging das Gerät aus, und wann war sie wirklich? Ob ein fehlendes Datum „heute“
    // heißen darf, entscheidet einmal das Nuklid des Geräts, einmal das wirkliche
    let geraet_hwz = std::f64::consts::LN_2 / geraet;
    let injektion_geraet = injektion_der_datei(&g.injektion, geraet_hwz, erste);
    let injektion_datei = injektion_der_datei(&g.injektion, halbwertszeit.max(geraet_hwz), erste);
    if eigene.injektion.is_none() {
        injektion_datei.as_ref().map_err(Clone::clone)?;
    }
    let bezug = match g.korrektur {
        Korrektur::Beginn => Some(bezugszeitpunkt(geraet, &zeiten)?),
        Korrektur::Gabe => Some(bezug_der_gabe(injektion_geraet, &g.injektion, eigene.injektion, geraet, &zeiten)?),
        Korrektur::Keine => None,
    };
    let injektion = match eigene.injektion {
        Some(i) => i,
        None => injektion_datei?,
    };
    let abstand = bezug.filter(|_| g.korrektur == Korrektur::Beginn).unwrap_or(erste).min(erste) - injektion;
    if abstand < -VORLAUF {
        return Err("Die Injektion liegt nach der Aufnahme".into());
    }
    if abstand > SPAETESTENS * halbwertszeit {
        return Err("Der Abstand zwischen Injektion und Aufnahme ist unglaubwürdig lang".into());
    }
    let dosis = eigene.netto(dosis, injektion, lambda)?;
    // Fälschlich in MBq oder kBq angegeben ergäbe das einen tausendfach falschen SUV
    if !(5e4..=1e9).contains(&(dosis / gewicht)) {
        return Err(format!("Injizierte Aktivität ist unglaubwürdig für das Gewicht ({} MBq bei {gewicht} kg)", dosis / 1e6));
    }
    if anderes.is_some() && zeiten.iter().any(|z| z.getriggert) {
        return Err("Getriggerte Serien lassen sich nicht auf ein anderes Nuklid umrechnen".into());
    }
    // Das Gerät hat gezählte Positronen mit dem Anteil seines Nuklids in Zerfälle umgerechnet
    let belegt = |n: &Nuklid| g.anteil.is_some_and(|a| (a / n.positronen - 1.0).abs() <= 0.03);
    let kalibrierung = match (anderes, &g.halbwertszeit) {
        (None, _) => 1.0,
        // Halbwertszeit durch den Zerfallsfaktor belegt: Das Gerät kannte das richtige Nuklid
        (Some(n), Err(_)) if g.korrektur != Korrektur::Keine => {
            if g.anteil.is_some() && !belegt(n) {
                return Err("Der Positronenanteil in der Datei passt nicht zum gewählten Nuklid".into());
            }
            1.0
        }
        (Some(n), t) => {
            let anteil = g.anteil.ok_or("Positronenanteil fehlt in der Datei; das Nuklid lässt sich nicht umrechnen")?;
            // Ein Platzhalter wie 1 darf nicht in die Rechnung geraten
            if !NUKLIDE.iter().any(|m| t.as_ref().map_or(true, |t| m.wie(*t)) && belegt(m)) {
                return Err("Der Positronenanteil in der Datei passt nicht zu ihrer Halbwertszeit".into());
            }
            anteil / n.positronen
        }
    };
    let umrechnen = anderes.is_some() && geraet != lambda;
    akt.iter()
        .map(|a| {
            let z = &a.zeiten;
            let dauer = || z.dauer.ok_or("Aufnahmedauer fehlt".to_string());
            let unkorrigiert = || Ok::<f64, String>((-lambda * (z.aufnahme - injektion)).exp() * mittel(lambda, dauer()?));
            let rest = match bezug {
                Some(b) if !umrechnen => (-lambda * (b - injektion)).exp(),
                // Korrektur des Geräts herausrechnen, danach wie ohne Korrektur
                Some(b) => unkorrigiert()? * korrektur_des_geraets(geraet, b, z, &zeiten)?,
                None => {
                    if z.zerfallsfaktor.is_some_and(|f| (f - 1.0).abs() > 1e-6) {
                        return Err("Angaben zur Zerfallskorrektur widersprechen sich".into());
                    }
                    unkorrigiert()?
                }
            };
            Ok(a.je_wert * gewicht * 1000.0 * kalibrierung / (dosis * rest))
        })
        .collect()
}

/// Womit das Gerät die Messwerte eines Bildes multipliziert hat, um sie auf `bezug` zu beziehen
fn korrektur_des_geraets(lambda: f64, bezug: f64, z: &Zeiten, alle: &[Zeiten]) -> Erg<f64> {
    if let (Some(f), true) = (z.zerfallsfaktor, aus_faktor(lambda, alle).is_some()) {
        return Ok(f);
    }
    // Ohne Zerfallsfaktor bleibt offen, ob über die Aufnahme gemittelt wurde. Das darf keinen Unterschied machen
    let m = mittel(lambda, z.dauer.ok_or("Aufnahmedauer fehlt")?);
    if 1.0 / m - 1.0 > TOLERANZ {
        return Err("Zerfallsfaktor fehlt; die Korrektur des Geräts lässt sich nicht herausrechnen".into());
    }
    Ok((lambda * (z.aufnahme - bezug)).exp() / m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abstand_zur_injektion_nennt_die_annahme() {
        let z = |injektion, halbwertszeit, aufnahme| Zeitpunkte { injektion: Ok(injektion), halbwertszeit, aufnahme };
        let (f18, tag) = (6586.2, 20_000.0 * TAG);
        let uhr = |s: f64| Injektion::Uhrzeit(s * 3600.0);
        let um = |h: f64| tag + h * 3600.0;
        assert_eq!(Zeitpunkte::abstand(&[z(uhr(12.0), f18, um(13.5)), z(uhr(12.0), f18, um(13.0))], None), Ok((3600.0, true)));
        assert_eq!(Zeitpunkte::abstand(&[z(uhr(23.5), f18, um(0.5))], None), Ok((3600.0, true)));
        assert_eq!(Zeitpunkte::abstand(&[z(Injektion::Voll(um(12.0)), f18, um(13.0))], None), Ok((3600.0, false)));
        // Lange oder unbekannte Halbwertszeit: Es könnten Tage dazwischen liegen
        for h in [3.3 * TAG, f64::INFINITY] {
            assert!(Zeitpunkte::abstand(&[z(uhr(12.0), h, um(13.0))], None).is_err());
        }
        let zwei = [z(uhr(12.0), f18, um(13.0)), z(uhr(12.5), f18, um(13.0))];
        assert!(Zeitpunkte::abstand(&zwei, None).is_err());
        assert_eq!(Zeitpunkte::abstand(&zwei, Some(um(12.25))), Ok((2700.0, false)));
        // Unbrauchbar in der Datei, aber von Hand angegeben
        let ohne = [Zeitpunkte { injektion: Err("fehlt".into()), halbwertszeit: f18, aufnahme: um(13.0) }];
        assert_eq!(Zeitpunkte::abstand(&ohne, None), Err("fehlt".into()));
        assert_eq!(Zeitpunkte::abstand(&ohne, Some(um(12.0))), Ok((3600.0, false)));
    }

    #[test]
    fn datum_und_uhrzeit() {
        // `date -u -d 2026-12-29 +%s` = 1798502400, 2000-02-29 = 951782400
        assert_eq!(datum("20261229"), Some(1_798_502_400.0));
        assert_eq!(datum("2000.02.29"), Some(951_782_400.0));
        assert_eq!(["20260229", "20261301", "2026", "20261232", "2026122a"].map(datum), [None; 5]);
        assert_eq!(uhrzeit("134501.25"), Some(49501.25));
        assert_eq!((uhrzeit("13:45:01"), uhrzeit("1345")), (Some(49501.0), Some(49500.0)));
        assert_eq!(["13", "2460", "250000", "134501.x", "1345011"].map(uhrzeit), [None; 5]);
        assert_eq!(zeitpunkt("20261229134501.5-0330"), Some((1_798_502_400.0 + 49501.5, Some(-12600.0))));
        assert_eq!(zeitpunkt("20261229134501+01"), None);
    }

    #[test]
    fn mittelung_gegen_summe() {
        let l = std::f64::consts::LN_2 / 122.0;
        for dauer in [0.0, 1.0, 300.0, 3600.0] {
            let n = 200_000;
            let summe: f64 = (0..n).map(|i| (-l * dauer * (i as f64 + 0.5) / n as f64).exp()).sum::<f64>() / n as f64;
            assert!((mittel(l, dauer) - summe).abs() < 1e-9);
        }
    }
}
