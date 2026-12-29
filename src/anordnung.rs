//! Anordnungen: Welche Felder mit welcher Rolle wo stehen, als Beschreibung und ohne Oberfläche. Dazu die Wahl der Serie
//! zu einer Rolle. Später werden daraus speicherbare Hängeprotokolle (Plan, Schritt 5c).
use crate::bild::Fenster;
use crate::geometrie::skalar;
use crate::modell::Serie;
use crate::mpr::Ebene;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rolle {
    Weichteil,
    Lunge,
    Knochen,
    Pet,
    /// PET farbig über dem CT
    Fusion,
    /// Drehbare Maximumprojektion des PET
    Mip,
}

impl Rolle {
    pub fn name(self) -> &'static str {
        match self {
            Rolle::Weichteil => "CT Weichteil",
            Rolle::Lunge => "CT Lunge",
            Rolle::Knochen => "CT Knochen",
            Rolle::Pet => "PET",
            Rolle::Fusion => "Fusion",
            Rolle::Mip => "PET-MIP",
        }
    }

    fn ist_pet(self) -> bool {
        matches!(self, Rolle::Pet | Rolle::Mip)
    }

    /// Bei der Fusion die des Grundbilds
    pub fn modalitaet(self) -> &'static str {
        if self.ist_pet() { "PT" } else { "CT" }
    }

    /// Fenster in HU; beim PET hängt es davon ab, ob es einen SUV gibt
    pub fn fenster(self) -> Option<Fenster> {
        let id = match self {
            Rolle::Weichteil | Rolle::Fusion => "weichteil",
            Rolle::Lunge => "lunge",
            Rolle::Knochen => "knochen",
            Rolle::Pet | Rolle::Mip => return None,
        };
        crate::belegung::mit(|b| b.ct.iter().find(|f| f.id == id).map(|f| f.fenster))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feldplan {
    pub rolle: Rolle,
    pub ebene: Ebene,
    /// Felder derselben Gruppe laufen zusammen, auch über Fenster hinweg
    pub gruppe: u8,
    /// Links, oben, Breite, Höhe als Anteil des Fensters; auf hohen Fenstern sind die Richtungen vertauscht
    pub platz: [f64; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Anordnung {
    pub id: &'static str,
    pub name: &'static str,
    pub taste: &'static str,
    /// Je Programmfenster seine Felder; mehr als eines zeigt die Oberfläche erst mit Schritt 5c
    pub fenster: Vec<Vec<Feldplan>>,
}

fn nebeneinander(rollen: &[Rolle]) -> Vec<Feldplan> {
    let b = 1.0 / rollen.len() as f64;
    let feld = |(i, r): (usize, &Rolle)| Feldplan { rolle: *r, ebene: Ebene::Axial, gruppe: 0, platz: [i as f64 * b, 0.0, b, 1.0] };
    rollen.iter().enumerate().map(feld).collect()
}

pub fn vorgaben() -> Vec<Anordnung> {
    use Rolle::*;
    let mut v: Vec<Anordnung> = [
        ("ct-2", "CT Weichteil | Lunge", "d", vec![Weichteil, Lunge]),
        ("ct-3", "CT Weichteil | Lunge | Knochen", "<Shift>d", vec![Weichteil, Lunge, Knochen]),
        ("ct-pet", "CT | PET", "b", vec![Weichteil, Pet]),
        ("ct-ct-pet", "CT Weichteil | CT Lunge | PET", "<Shift>b", vec![Weichteil, Lunge, Pet]),
        ("fusion", "CT | PET | Fusion", "u", vec![Weichteil, Pet, Fusion]),
    ]
    .into_iter()
    .map(|(id, name, taste, rollen)| Anordnung { id, name, taste, fenster: vec![nebeneinander(&rollen)] })
    .collect();
    // Fusion groß, daneben CT und PET übereinander
    let feld = |rolle, platz| Feldplan { rolle, ebene: Ebene::Axial, gruppe: 0, platz };
    let (b, c) = (2.0 / 3.0, 1.0 / 3.0);
    let gross = vec![feld(Fusion, [0.0, 0.0, b, 1.0]), feld(Weichteil, [b, 0.0, c, 0.5]), feld(Pet, [b, 0.5, c, 0.5])];
    v.push(Anordnung { id: "fusion-gross", name: "Fusion groß | CT, PET", taste: "<Shift>u", fenster: vec![gross] });
    v.push(Anordnung { id: "pet-mip", name: "PET | MIP", taste: "<Shift>a", fenster: vec![vec![feld(Pet, [0.0, 0.0, 0.6, 1.0]), feld(Mip, [0.6, 0.0, 0.4, 1.0])]] });
    let alles = vec![feld(Weichteil, [0.0, 0.0, 0.35, 0.5]), feld(Pet, [0.35, 0.0, 0.35, 0.5]), feld(Fusion, [0.0, 0.5, 0.7, 0.5]), feld(Mip, [0.7, 0.0, 0.3, 1.0])];
    v.push(Anordnung { id: "alles", name: "CT | PET | Fusion | MIP", taste: "a", fenster: vec![alles] });
    v
}

/// Axiale Schichten mit bekannter Lage: Zahl und abgedeckter Bereich in mm
fn bereich(s: &Serie) -> Option<(usize, f64)> {
    if s.uebersicht || s.bilder.len() < 2 {
        return None;
    }
    let mut z = Vec::with_capacity(s.bilder.len());
    for b in &s.bilder {
        let l = b.lage?;
        let n = l.normale();
        // Bis etwa 25° gekippt
        if n[2].abs() < 0.9 {
            return None;
        }
        z.push(skalar(l.ort, n) * n[2].signum());
    }
    z.sort_by(f64::total_cmp);
    // Mehrere Phasen an einer Stelle ergeben kein eindeutiges Volumen
    if z.windows(2).any(|w| w[1] - w[0] < 1e-3) {
        return None;
    }
    Some((z.len(), z[z.len() - 1] - z[0]))
}

/// Nennt Name oder Kern die Lunge? Nur ein Hinweis, denn Bezeichnungen sind je Haus verschieden.
pub fn fuer_lunge(s: &Serie) -> bool {
    ["lung", "pulmo"].iter().any(|w| s.name.to_lowercase().contains(w) || s.kern.to_lowercase().contains(w))
}

fn fuer_knochen(s: &Serie) -> bool {
    ["knochen", "bone"].iter().any(|w| s.name.to_lowercase().contains(w) || s.kern.to_lowercase().contains(w))
}

/// Passende Serien zu einer Rolle, beste zuerst. Nur aus der Untersuchung der gezeigten Serie; eine Serie im selben
/// Bezugssystem geht vor, denn nur sie läuft mit.
pub fn passende(serien: &[Serie], gezeigt: usize, rolle: Rolle) -> Vec<usize> {
    let Some(da) = serien.get(gezeigt) else { return Vec::new() };
    let rang = |i: usize, s: &Serie| {
        (
            !s.bezug.is_empty() && s.bezug == da.bezug,
            // Unkorrigiertes PET täuscht Aktivität am Rand vor und taugt nicht für den SUV
            !rolle.ist_pet() || s.schwaechungskorrigiert,
            !rolle.ist_pet() || matches!(s.suv(), Some(Ok(_))),
            i == gezeigt,
            // Scharfe Kerne rauschen im Weichteilfenster; andere Rollen beginnen mit derselben Serie wie das Weichteilfeld
            rolle.ist_pet() || !(fuer_lunge(s) || fuer_knochen(s)),
        )
    };
    let mut v: Vec<_> = serien
        .iter()
        .enumerate()
        .filter(|(_, s)| s.modalitaet == rolle.modalitaet() && s.studie_uid == da.studie_uid && s.patient_id == da.patient_id)
        .filter_map(|(i, s)| Some((i, bereich(s)?.1, rang(i, s))))
        .collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.total_cmp(&a.1)));
    v.into_iter().map(|x| x.0).collect()
}

/// Serie, die statt der gewählten ins Lungenfenster passen könnte, und wie sie anzubieten ist. Nennt sich keine nach der
/// Lunge, kommt eine mit anderem Kern in Frage: Kernkürzel sind je Hersteller verschieden, darum wird nur der Kern genannt.
pub fn lungenserie(serien: &[Serie], gewaehlt: usize) -> Option<(usize, String)> {
    let da = serien.get(gewaehlt)?;
    if fuer_lunge(da) || da.bezug.is_empty() {
        return None;
    }
    let andere: Vec<usize> = passende(serien, gewaehlt, Rolle::Lunge).into_iter().filter(|i| serien[*i].bezug == da.bezug).collect();
    let name = |s: &Serie| if s.name.is_empty() { format!("Kern {}", s.kern) } else { s.name.clone() };
    if let Some(i) = andere.iter().copied().find(|i| fuer_lunge(&serien[*i])) {
        return Some((i, format!("Eigene Lungenserie vorhanden: {}", name(&serien[i]))));
    }
    let anders = |s: &Serie| !s.kern.is_empty() && !da.kern.is_empty() && s.kern != da.kern && !fuer_knochen(s);
    let i = andere.into_iter().find(|i| anders(&serien[*i]))?;
    Some((i, format!("CT mit anderem Kern vorhanden: {} statt {}", serien[i].kern, da.kern)))
}

/// PET zu einem CT für die Überlagerung: das schon gezeigte, wenn es dasselbe Bezugssystem hat, sonst das beste.
/// Ob überlagert werden darf, entscheidet erst die Anzeige.
pub fn auflage(serien: &[Serie], grund: usize, gezeigt: &[usize]) -> Option<usize> {
    let passend = passende(serien, grund, Rolle::Pet);
    let gleich = |i: &&usize| serien[**i].bezug == serien[grund].bezug;
    passend.iter().filter(gleich).find(|i| gezeigt.contains(i)).or(passend.first()).copied()
}

/// Serien zu allen Feldern. Err: Welche Rolle niemand füllen kann
pub fn besetze(felder: &[Feldplan], serien: &[Serie], gezeigt: usize) -> Result<Vec<usize>, String> {
    // Erst die Rolle, zu der die gezeigte Serie passt: Danach richtet sich das Bezugssystem der anderen
    let anker = felder.iter().find_map(|f| passende(serien, gezeigt, f.rolle).contains(&gezeigt).then_some(gezeigt));
    let anker = anker.or_else(|| felder.iter().find_map(|f| passende(serien, gezeigt, f.rolle).first().copied())).unwrap_or(gezeigt);
    felder
        .iter()
        .map(|f| {
            passende(serien, anker, f.rolle)
                .first()
                .copied()
                .ok_or_else(|| format!("Keine axiale Serie für „{}“ in dieser Untersuchung", f.rolle.name()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometrie::Lage;
    use crate::modell::BildRef;
    use std::sync::Arc;

    fn serie(modalitaet: &str, name: &str, bezug: &str, z: std::ops::Range<i32>) -> Serie {
        let bild = |z: i32| BildRef {
            pfad: Arc::default(),
            rahmen: 0,
            nummer: None,
            lage: Some(Lage { ort: [0.0, 0.0, z as f64], rechts: [1.0, 0.0, 0.0], unten: [0.0, 1.0, 0.0] }),
            pet: None,
        };
        Serie {
            studie_uid: "1".into(),
            modalitaet: modalitaet.into(),
            name: name.into(),
            bezug: bezug.into(),
            bilder: z.map(bild).collect(),
            schwaechungskorrigiert: name.contains("AC"),
            ..Default::default()
        }
    }

    #[test]
    fn passende_serien() {
        let mut topo = serie("CT", "Topogramm", "a", 0..900);
        topo.uebersicht = true;
        let mut koronar = serie("CT", "koronar", "a", 0..900);
        koronar.bilder.iter_mut().for_each(|b| b.lage = Some(Lage { ort: [0.0; 3], rechts: [1.0, 0.0, 0.0], unten: [0.0, 0.0, -1.0] }));
        let s = vec![
            topo,                                         // 0
            koronar,                                      // 1
            serie("CT", "Thorax Lunge", "a", 0..300),     // 2
            serie("CT", "Ganzkörper", "a", 0..800),       // 3
            serie("CT", "Nachaufnahme", "b", 0..850),     // 4
            serie("PT", "PET NAC", "a", 0..800),          // 5: „NAC“ enthält „AC“, daher unten zurückgesetzt
            serie("PT", "PET AC", "a", 0..700),           // 6
            serie("PT", "PET AC spät", "b", 0..800),      // 7
        ];
        let mut s = s;
        s[5].schwaechungskorrigiert = false;
        assert_eq!(passende(&s, 3, Rolle::Weichteil), [3, 2, 4]);
        assert_eq!(passende(&s, 3, Rolle::Pet), [6, 5, 7]);
        // Die gezeigte Serie bleibt und bestimmt das Bezugssystem
        assert_eq!(passende(&s, 7, Rolle::Weichteil)[0], 4);
        let v = vorgaben();
        let plan = |id: &str| v.iter().find(|a| a.id == id).unwrap().fenster[0].clone();
        assert_eq!(besetze(&plan("ct-pet"), &s, 7), Ok(vec![4, 7]));
        assert_eq!(besetze(&plan("ct-pet"), &s, 3), Ok(vec![3, 6]));
        assert_eq!(besetze(&plan("fusion"), &s, 3), Ok(vec![3, 6, 3]));
        assert_eq!(auflage(&s, 3, &[3, 6]), Some(6));
        assert_eq!(auflage(&s, 3, &[3, 5]), Some(5), "das gezeigte PET");
        assert_eq!(auflage(&s, 3, &[7]), Some(6), "nie eines aus fremdem Bezugssystem, wenn es ein passendes gibt");
        // Lunge beginnt mit derselben Serie; die Lungenserie wird nur angeboten
        assert_eq!(besetze(&plan("ct-2"), &s, 3), Ok(vec![3, 3]));
        assert_eq!(lungenserie(&s, 3), Some((2, "Eigene Lungenserie vorhanden: Thorax Lunge".into())));
        assert_eq!(lungenserie(&s, 4), None, "anderes Bezugssystem");
        assert_eq!(lungenserie(&s, 2), None);
        // Ohne sprechende Namen: Kern nennen, nicht raten
        let mut k = vec![serie("CT", "", "a", 0..300), serie("CT", "", "a", 0..100), serie("CT", "", "b", 0..100)];
        assert_eq!(lungenserie(&k, 0), None, "Kern unbekannt");
        (k[0].kern, k[1].kern, k[2].kern) = ("B".into(), "L".into(), "X".into());
        assert_eq!(lungenserie(&k, 0), Some((1, "CT mit anderem Kern vorhanden: L statt B".into())));
        // Zwei Phasen in einer Serie: nicht wählbar
        let mut phasen = serie("CT", "Perfusion", "a", 0..900);
        phasen.bilder.extend(serie("CT", "", "a", 0..900).bilder);
        assert_eq!(passende(&[k[0].clone(), phasen], 0, Rolle::Weichteil), [0]);
        // Vom Topogramm aus: beste axiale Serie
        assert_eq!(besetze(&plan("ct-2"), &s, 0), Ok(vec![3, 3]));
    }

    #[test]
    fn nichts_passendes() {
        let mut s = vec![serie("CT", "Thorax", "a", 0..50), serie("PT", "PET AC", "a", 0..50)];
        s[1].studie_uid = "2".into();
        let v = vorgaben();
        let e = besetze(&v.iter().find(|a| a.id == "ct-pet").unwrap().fenster[0], &s, 0).unwrap_err();
        assert!(e.contains("PET"), "{e}");
        s[1].studie_uid = "1".into();
        s[1].patient_id = "anders".into();
        assert!(passende(&s, 0, Rolle::Pet).is_empty(), "nie Serien verschiedener Patienten");
        assert!(passende(&[], 0, Rolle::Pet).is_empty());
    }

    #[test]
    fn felder_fuellen_das_fenster() {
        for a in vorgaben() {
            for f in &a.fenster {
                let flaeche: f64 = f.iter().map(|x| x.platz[2] * x.platz[3]).sum();
                assert!((flaeche - 1.0).abs() < 1e-9, "{}", a.id);
            }
        }
    }
}
