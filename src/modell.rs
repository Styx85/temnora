//! Dateien einlesen und zu Serien ordnen. Liest nur die Kopfdaten, keine Bildpunkte.
use crate::geometrie::{Lage, skalar};
use crate::suv::{self, Angaben};
use crate::tags;
use dicom_dictionary_std::tags as t;
use dicom_object::{InMemDicomObject, OpenFileOptions};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Debug, Clone)]
pub struct BildRef {
    pub pfad: Arc<PathBuf>,
    pub rahmen: u32,
    pub nummer: Option<i64>,
    pub lage: Option<Lage>,
    /// Nur bei PET: Angaben für den SUV oder warum er nicht geht
    pub pet: Option<Arc<Result<Angaben, String>>>,
}

#[derive(Debug, Clone, Default)]
pub struct Serie {
    pub uid: String,
    pub studie_uid: String,
    pub patient: String,
    pub patient_id: String,
    pub datum: String,
    pub zeit: String,
    pub studie: String,
    pub modalitaet: String,
    pub nummer: Option<i64>,
    pub name: String,
    pub bilder: Vec<BildRef>,
    /// Kennung des Bezugssystems; leer, wenn unbekannt
    pub bezug: String,
    /// Faltungskern beim CT, Bezeichnung des Herstellers
    pub kern: String,
    /// Übersichtsaufnahme (Topogramm, Scout), keine Schichten
    pub uebersicht: bool,
    /// PET oder Szintigrafie, deren Datei als Körperteil ausdrücklich das Herz nennt
    pub herz: bool,
    /// Nur bei PET von Bedeutung
    pub schwaechungskorrigiert: bool,
    /// Vom Benutzer ersetzte Angaben; die Datei bleibt, wie sie ist
    pub eigene: crate::eigene::Eigene,
}

impl Serie {
    /// Angaben der Datei zur Injektion. None, wenn eigene Angaben hier nichts bewirken könnten
    pub fn dateiwerte(&self) -> Option<suv::Dateiwerte> {
        let mut werte = self.bilder.iter().map(|b| match b.pet.as_deref() {
            Some(Ok(Angaben::Aktivitaet(a) | Angaben::Direkt(_, Some(a)))) => Some(a.dateiwerte()),
            _ => None,
        });
        let mut erstes = werte.next()??;
        for w in werte {
            erstes.vereine(w?);
        }
        Some(erstes)
    }

    /// Faktor von Messwert zu SUVbw für jedes Bild. None: keine PET-Serie; Err: warum es keinen SUV gibt
    pub fn suv(&self) -> Option<Result<Vec<f64>, String>> {
        let a: Vec<_> = self.bilder.iter().filter_map(|b| b.pet.as_deref()).collect();
        match a.len() {
            0 => None,
            n if n < self.bilder.len() => Some(Err("Nicht alle Bilder der Serie sind PET-Bilder".into())),
            _ => Some(suv::faktoren(a, &self.eigene)),
        }
    }
}

/// Sieht die Datei nach DICOM aus? Vermeidet, fremde Dateien zu zerlegen.
fn ist_dicom(p: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let mut k = Vec::with_capacity(132);
    if f.by_ref().take(132).read_to_end(&mut k).is_err() || k.len() < 8 {
        return false;
    }
    // Mit Vorspann „DICM“ oder ältere Dateien, die direkt mit Gruppe 0002/0008 beginnen
    (k.len() == 132 && &k[128..] == b"DICM")
        || (matches!(k[0], 2 | 8) && k[1] == 0 && k[3] == 0 && k[4].is_ascii_uppercase())
}

/// Ok(None): kein DICOM-Bild. Err: DICOM, aber unlesbar. Sonst Serie und Kennung des Bildes.
fn lies_datei(p: &Path) -> Result<Option<(Serie, String)>, ()> {
    if !ist_dicom(p) {
        return Ok(None);
    }
    let o = OpenFileOptions::new().read_until(t::PIXEL_DATA).open_file(p).map_err(|_| ())?;
    Ok(serie_aus(p, &o).map(|s| (s, tags::text(&o, t::SOP_INSTANCE_UID).unwrap_or_default())))
}

fn serie_aus(p: &Path, o: &InMemDicomObject) -> Option<Serie> {
    // Ohne Bildmaße kein Bild (Berichte, DICOMDIR, Strukturen …)
    if tags::ganz(o, t::ROWS)? <= 0 || tags::ganz(o, t::COLUMNS)? <= 0 {
        return None;
    }
    let feld = |x| tags::text(o, x).unwrap_or_default();
    let pfad = Arc::new(p.to_path_buf());
    let nummer = tags::ganz(o, t::INSTANCE_NUMBER);
    let anzahl = tags::ganz(o, t::NUMBER_OF_FRAMES).unwrap_or(1).clamp(1, 100_000) as u32;
    let pet = Angaben::lies(o).map(Arc::new);
    let bilder = (0..anzahl)
        .map(|rahmen| BildRef { pfad: pfad.clone(), rahmen, nummer, lage: Lage::lies(o, rahmen), pet: pet.clone() })
        .collect();
    Some(Serie {
        uid: feld(t::SERIES_INSTANCE_UID),
        studie_uid: feld(t::STUDY_INSTANCE_UID),
        patient: personenname(&feld(t::PATIENT_NAME)),
        patient_id: feld(t::PATIENT_ID),
        datum: datum(&feld(t::STUDY_DATE)),
        zeit: feld(t::STUDY_TIME),
        studie: feld(t::STUDY_DESCRIPTION),
        modalitaet: feld(t::MODALITY),
        nummer: tags::ganz(o, t::SERIES_NUMBER),
        name: feld(t::SERIES_DESCRIPTION),
        bilder,
        bezug: feld(t::FRAME_OF_REFERENCE_UID),
        kern: feld(t::CONVOLUTION_KERNEL),
        uebersicht: feld(t::IMAGE_TYPE).split('\\').any(|x| x.trim() == "LOCALIZER"),
        herz: nennt_herz(o),
        schwaechungskorrigiert: feld(t::CORRECTED_IMAGE).split('\\').any(|x| x.trim() == "ATTN"),
        eigene: Default::default(),
    })
}

/// Nur die festen Angaben aus DICOM PS3.16, Tabelle L-1 (SNOMED CT und der alte SRT-Code). Kein Raten aus Serienname oder
/// Triggerung: Dass nur am Herzen getriggert wird, sagt der Standard nicht
fn nennt_herz(o: &InMemDicomObject) -> bool {
    let ort = |o| tags::erstes(o, t::ANATOMIC_REGION_SEQUENCE, 0).and_then(|r| tags::text(r, t::CODE_VALUE));
    let code = ort(o).or_else(|| ort(tags::gruppe(o, 0, t::FRAME_ANATOMY_SEQUENCE)));
    tags::text(o, t::MODALITY).is_some_and(|m| m == "PT" || m == "NM")
        && (tags::text(o, t::BODY_PART_EXAMINED).is_some_and(|b| b == "HEART" || b == "ENDOCARDIAC") || code.is_some_and(|c| c == "80891009" || c == "T-32000"))
}

/// „Muster^Erika^^Dr.“ → „Muster, Erika“
pub fn personenname(s: &str) -> String {
    let mut t = s.split('=').next().unwrap_or("").split('^').map(str::trim);
    let nach = t.next().unwrap_or("");
    match t.next().filter(|v| !v.is_empty()) {
        Some(vor) if !nach.is_empty() => format!("{nach}, {vor}"),
        Some(vor) => vor.to_string(),
        None => nach.to_string(),
    }
}

/// „20150806“ → „06.08.2015“
pub fn datum(s: &str) -> String {
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}.{}.{}", &s[6..], &s[4..6], &s[..4])
    } else {
        s.to_string()
    }
}

/// Durchsucht Dateien und Ordner; zweiter Wert: Zahl der unlesbaren DICOM-Dateien.
/// `fortschritt` bekommt (gelesen, gesamt) und läuft in Arbeitsfäden.
pub fn lies_pfade(
    pfade: &[PathBuf],
    abbruch: &AtomicBool,
    fortschritt: impl Fn(usize, usize) + Sync,
) -> (Vec<Serie>, usize) {
    let dateien: Vec<PathBuf> = pfade
        .iter()
        .flat_map(|p| walkdir::WalkDir::new(p).into_iter().filter_map(Result::ok))
        .take_while(|_| !abbruch.load(Ordering::Relaxed))
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    let kaputt = AtomicUsize::new(0);
    let naechste = AtomicUsize::new(0);
    let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let mut teile: Vec<(Serie, String)> = std::thread::scope(|s| {
        let h: Vec<_> = (0..faeden)
            .map(|_| {
                s.spawn(|| {
                    let mut v = Vec::new();
                    while !abbruch.load(Ordering::Relaxed) {
                        let i = naechste.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = dateien.get(i) else { break };
                        // Eine kaputte Datei darf das Einlesen nicht beenden
                        match std::panic::catch_unwind(|| lies_datei(p)) {
                            Ok(Ok(Some(x))) => v.push(x),
                            Ok(Ok(None)) => {}
                            _ => {
                                kaputt.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        if i % 25 == 0 {
                            fortschritt(i + 1, dateien.len());
                        }
                    }
                    v
                })
            })
            .collect();
        h.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    // Dasselbe Bild mehrfach im Ordner (Kopien) nur einmal zeigen
    teile.sort_by(|a, b| a.0.bilder[0].pfad.cmp(&b.0.bilder[0].pfad));
    let mut bekannt = HashSet::new();
    teile.retain(|(_, uid)| uid.is_empty() || bekannt.insert(uid.clone()));
    (ordne(teile.into_iter().map(|t| t.0).collect()), kaputt.into_inner())
}

fn ordne(teile: Vec<Serie>) -> Vec<Serie> {
    let mut map: HashMap<(String, String), Serie> = HashMap::new();
    for mut s in teile {
        // Dateien ohne Serienkennung nicht zusammenwerfen
        let uid = if s.uid.is_empty() {
            s.bilder[0].pfad.display().to_string()
        } else {
            s.uid.clone()
        };
        map.entry((s.studie_uid.clone(), uid))
            .and_modify(|v| v.bilder.append(&mut s.bilder))
            .or_insert(s);
    }
    let mut serien: Vec<Serie> = map.into_values().collect();
    for s in &mut serien {
        sortiere_bilder(&mut s.bilder);
    }
    serien.sort_by(|a, b| {
        let k = |s: &Serie| {
            (s.patient.clone(), s.patient_id.clone(), umgekehrt(&s.datum), s.zeit.clone(), s.studie_uid.clone())
        };
        k(a).cmp(&k(b)).then(a.nummer.cmp(&b.nummer)).then(a.uid.cmp(&b.uid))
    });
    serien
}

fn umgekehrt(d: &str) -> String {
    d.rsplit('.').collect()
}

/// Reihenfolge nach Lage im Körper, wenn sie eindeutig ist, sonst nach Bildnummer.
/// Die Laufrichtung folgt dabei der Nummerierung des Geräts.
pub fn sortiere_bilder(b: &mut [BildRef]) {
    b.sort_by(|x, y| {
        x.nummer.cmp(&y.nummer).then_with(|| x.pfad.cmp(&y.pfad)).then(x.rahmen.cmp(&y.rahmen))
    });
    let Some(n) = b.first().and_then(|x| x.lage).map(|l| l.normale()) else { return };
    let mut tiefen = Vec::with_capacity(b.len());
    for x in b.iter() {
        match x.lage {
            Some(l) if skalar(l.normale(), n) > 0.999 => tiefen.push(skalar(l.ort, n)),
            _ => return,
        }
    }
    let mut auf = tiefen.clone();
    auf.sort_by(f64::total_cmp);
    // Gleiche Lage mehrfach (Phasen, Echos): Nummer ist verlässlicher
    if auf.windows(2).any(|w| w[1] - w[0] < 1e-3) {
        return;
    }
    let steigend = tiefen.windows(2).filter(|w| w[1] > w[0]).count() * 2 >= tiefen.len() - 1;
    b.sort_by(|x, y| {
        let d = |r: &BildRef| r.lage.map_or(0.0, |l| skalar(l.ort, n));
        let o = d(x).total_cmp(&d(y));
        if steigend { o } else { o.reverse() }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bild(nummer: i64, z: f64) -> BildRef {
        BildRef {
            pfad: Arc::new(PathBuf::from(format!("{nummer}"))),
            rahmen: 0,
            nummer: Some(nummer),
            lage: Some(Lage { ort: [0.0, 0.0, z], rechts: [1.0, 0.0, 0.0], unten: [0.0, 1.0, 0.0] }),
            pet: None,
        }
    }
    fn nummern(b: &[BildRef]) -> Vec<i64> {
        b.iter().map(|x| x.nummer.unwrap()).collect()
    }

    #[test]
    fn herz_nur_nach_festen_angaben() {
        use dicom_core::{DataElement, VR, value::DataSetSequence};
        let o = |art: &str, koerperteil: &str, code: &str| {
            let mut o = InMemDicomObject::new_empty();
            o.put(DataElement::new(t::MODALITY, VR::CS, art));
            o.put(DataElement::new(t::BODY_PART_EXAMINED, VR::CS, koerperteil));
            o.put(DataElement::new(t::SERIES_DESCRIPTION, VR::LO, "Herz SPECT"));
            if !code.is_empty() {
                let mut r = InMemDicomObject::new_empty();
                r.put(DataElement::new(t::CODE_VALUE, VR::SH, code));
                o.put(DataElement::new(t::ANATOMIC_REGION_SEQUENCE, VR::SQ, DataSetSequence::from(vec![r])));
            }
            nennt_herz(&o)
        };
        assert!(o("NM", "HEART", "") && o("PT", "", "80891009") && o("NM", "CHEST", "T-32000"));
        // Der Name allein reicht nicht, ein CT hat keine Farbtabelle
        assert!(!o("NM", "", "") && !o("NM", "CHEST", "") && !o("CT", "HEART", "80891009"));
    }

    #[test]
    fn namen_und_datum() {
        assert_eq!(personenname("Muster^Erika^^Dr."), "Muster, Erika");
        assert_eq!(personenname("Phantom"), "Phantom");
        assert_eq!(personenname("^Erika"), "Erika");
        assert_eq!(datum("20150806"), "06.08.2015");
        assert_eq!(datum("unklar"), "unklar");
    }

    #[test]
    fn lage_geht_vor_nummer() {
        // Nummern 2 und 3 vertauscht, Gerät zählt überwiegend von oben nach unten
        let mut b = vec![bild(1, 40.0), bild(3, 30.0), bild(2, 20.0), bild(4, 10.0), bild(5, 0.0)];
        sortiere_bilder(&mut b);
        assert_eq!(nummern(&b), [1, 3, 2, 4, 5]);
    }

    #[test]
    fn mehrere_phasen_bleiben_nach_nummer() {
        let mut b = vec![bild(4, 10.0), bild(1, 0.0), bild(3, 0.0), bild(2, 10.0)];
        sortiere_bilder(&mut b);
        assert_eq!(nummern(&b), [1, 2, 3, 4]);
    }

    #[test]
    fn einzelbild_und_leer() {
        sortiere_bilder(&mut []);
        let mut b = vec![bild(1, 0.0)];
        sortiere_bilder(&mut b);
        assert_eq!(b.len(), 1);
    }
}
