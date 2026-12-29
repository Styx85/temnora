//! Kleine Helfer zum Lesen von DICOM-Feldern; fehlende oder kaputte Felder ergeben None.
use dicom_core::Tag;
use dicom_core::header::HasLength;
use dicom_object::InMemDicomObject;

pub fn text(o: &InMemDicomObject, t: Tag) -> Option<String> {
    let s = o.get(t)?.to_str().ok()?;
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!s.is_empty()).then(|| s.to_string())
}

pub fn zahlen(o: &InMemDicomObject, t: Tag) -> Vec<f64> {
    o.get(t)
        .and_then(|e| e.to_multi_float64().ok())
        .filter(|v| v.iter().all(|x| x.is_finite()))
        .unwrap_or_default()
}

pub fn zahl(o: &InMemDicomObject, t: Tag) -> Option<f64> {
    zahlen(o, t).first().copied()
}

/// Wie `zahl`, aber ein vorhandenes und unlesbares Feld ist ein Fehler statt „fehlt“
pub fn zahl_streng(o: &InMemDicomObject, t: Tag) -> anyhow::Result<Option<f64>> {
    let z = zahl(o, t);
    let leer = o.get(t).is_none_or(|e| e.is_empty() || e.to_str().is_ok_and(|s| s.trim_matches([' ', '\0']).is_empty()));
    anyhow::ensure!(z.is_some() || leer, "Feld {t} ist unlesbar");
    Ok(z)
}

pub fn ganz(o: &InMemDicomObject, t: Tag) -> Option<i64> {
    o.get(t)?.to_int::<i64>().ok()
}

pub fn erstes(o: &InMemDicomObject, sequenz: Tag, nr: usize) -> Option<&InMemDicomObject> {
    o.get(sequenz)?.items()?.get(nr)
}

/// Teilobjekt für ein Einzelbild: Bei „Enhanced“-Dateien stehen die Angaben in den
/// Funktionsgruppen (je Einzelbild oder gemeinsam), sonst direkt im Hauptobjekt.
pub fn gruppe(o: &InMemDicomObject, rahmen: u32, sequenz: Tag) -> &InMemDicomObject {
    use dicom_dictionary_std::tags as t;
    erstes(o, t::PER_FRAME_FUNCTIONAL_GROUPS_SEQUENCE, rahmen as usize)
        .and_then(|g| erstes(g, sequenz, 0))
        .or_else(|| {
            erstes(o, t::SHARED_FUNCTIONAL_GROUPS_SEQUENCE, 0).and_then(|g| erstes(g, sequenz, 0))
        })
        .unwrap_or(o)
}
