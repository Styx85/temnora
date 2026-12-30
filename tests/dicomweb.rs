//! Suchen und Laden gegen die nachgebaute Gegenstelle auf diesem Rechner (kein echtes PACS).
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use temnora::dicomweb::{Klient, Suche};
use temnora::gegenstelle::{Gegenstelle, Stoerung, Verhalten, starte};
use temnora::modell::lies_pfade;
use temnora::testdaten::{Vorlage, roentgen, rumpf, schreibe};

const STUDIE: &str = "1.2.826.0.1.3680043.10.9999";

fn ordner(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("web-{name}"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// CT mit 7 Bildern, ein Röntgenbild, dazu eine zweite Studie eines anderen Patienten
fn bestand(name: &str, v: Verhalten) -> Gegenstelle {
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let p = ordner(&format!("{name}-server"));
    let ct = Vorlage { serie: 1, modalitaet: "CT", name: "CT", fenster: None, achse: "-1024" };
    schreibe(&p, &ct, 32, 7, rumpf).unwrap();
    roentgen(&p, 2, "Thorax", 64, true).unwrap();
    let q = ordner(&format!("{name}-andere"));
    let d = schreibe(&q, &Vorlage { serie: 3, ..ct }, 32, 1, rumpf).unwrap().remove(0);
    let mut o = dicom_object::open_file(&d).unwrap();
    for (tag, vr, w) in [
        (t::STUDY_INSTANCE_UID, VR::UI, "1.2.3.4"),
        (t::SOP_INSTANCE_UID, VR::UI, "1.2.3.4.5"),
        (t::PATIENT_NAME, VR::PN, "Beispiel^Max"),
        (t::PATIENT_ID, VR::LO, "TEST 2&x"),
        (t::STUDY_DATE, VR::DA, "20250101"),
    ] {
        o.put(DataElement::new(tag, vr, w));
    }
    o.write_to_file(p.join("z.dcm")).unwrap();
    starte(&p, v).unwrap()
}

fn klient(g: &Gegenstelle) -> Klient {
    Klient::neu(&g.adresse, None, false).unwrap()
}

fn lade(k: &Klient, studie: &str, ziel: &Path) -> anyhow::Result<temnora::dicomweb::Geladen> {
    k.lade(studie, None, ziel, &AtomicBool::new(false), |_, _| {})
}

#[test]
fn suchen() {
    let g = bestand("suchen", Verhalten::default());
    let k = klient(&g);
    let s = |name: &str, id: &str, datum: &str| {
        let t = k.suche(&Suche { name: name.into(), patient_id: id.into(), datum: datum.into() }).unwrap();
        t.studien.into_iter().map(|s| s.patient).collect::<Vec<_>>()
    };
    assert_eq!(s("must", "", ""), ["Muster, Erika"]);
    assert_eq!(s("Muster, Eri", "", ""), ["Muster, Erika"]);
    assert_eq!(s("", "TEST 2&x", ""), ["Beispiel, Max"], "Sonderzeichen in der Adresse");
    assert_eq!(s("", "", "29.12.2026"), ["Muster, Erika"]);
    assert_eq!(s("", "", "01.01.2025-31.12.2026"), ["Muster, Erika", "Beispiel, Max"], "neueste zuerst");
    assert!(s("Niemand", "", "").is_empty());
    let t = k.suche(&Suche { name: "Muster".into(), ..Suche::default() }).unwrap();
    let e = &t.studien[0];
    assert_eq!((e.uid.as_str(), e.datum.as_str(), e.modalitaeten.as_str(), e.bilder), (STUDIE, "29.12.2026", "CT, DX", Some(8)));
    assert!(!t.gekuerzt);
}

#[test]
fn laden_liefert_dieselben_bilder() {
    let g = bestand("laden", Verhalten::default());
    let ziel = ordner("laden-ziel");
    let (n, gesamt) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let e = klient(&g)
        .lade(STUDIE, Some(8), &ziel, &AtomicBool::new(false), |_, g| {
            n.fetch_add(1, Ordering::Relaxed);
            gesamt.store(g, Ordering::Relaxed);
        })
        .unwrap();
    assert_eq!((e.dateien.len(), e.fehlend), (8, 0));
    assert_eq!((n.into_inner(), gesamt.into_inner()), (8, 8));
    // Byte für Byte wie auf dem Server
    let quelle = std::fs::read(ordner_ohne_leeren("laden-server").join("s1_003.dcm")).unwrap();
    assert!(e.dateien.iter().any(|p| std::fs::read(p).unwrap() == quelle));
    let (serien, kaputt) = lies_pfade(&[ziel], &AtomicBool::new(false), |_, _| {});
    assert_eq!((serien.iter().map(|s| s.bilder.len()).collect::<Vec<_>>(), kaputt), (vec![7, 1], 0));
    assert!(serien.iter().all(|s| s.patient == "Muster, Erika"));
    // Nur lesende Anfragen
    assert!(g.anfragen.lock().unwrap().iter().all(|a| a.starts_with("GET ")));
}

fn ordner_ohne_leeren(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("web-{name}"))
}

#[test]
fn server_mit_begrenzten_antworten() {
    let v = Verhalten { hoechstens: Some(3), ..Verhalten::default() };
    let e = lade(&klient(&bestand("bloecke", v.clone())), STUDIE, &ordner("bloecke-ziel")).unwrap();
    assert_eq!((e.dateien.len(), e.fehlend), (8, 0), "in Blöcken nachgefragt");
    // Ohne „offset“ sind die übrigen Bilder nicht zu bekommen: Das muss auffallen
    let ohne = Verhalten { ohne_offset: true, ..v };
    let g = bestand("ohneoffset", ohne.clone());
    let e = lade(&klient(&g), STUDIE, &ordner("ohneoffset-ziel")).unwrap();
    assert_eq!((e.dateien.len(), e.fehlend), (4, 4));
    assert!(e.erster_fehler.is_some());
    assert!(klient(&g).suche(&Suche { name: "Muster".into(), ..Suche::default() }).unwrap().gekuerzt);
    // Nur eine von zwei Serien genannt: Die Zahl aus der Suche deckt es auf
    let g = bestand("eineserie", Verhalten { hoechstens: Some(1), ..ohne.clone() });
    let e = klient(&g).lade(STUDIE, Some(8), &ordner("eineserie-ziel"), &AtomicBool::new(false), |_, _| {}).unwrap();
    assert_eq!((e.dateien.len(), e.fehlend), (1, 7));
    // Ganz ohne Zahlen bleibt offen, ob alles da ist
    let g = bestand("ohnezahlen", Verhalten { ohne_zahlen: true, ..Verhalten::default() });
    let e = lade(&klient(&g), STUDIE, &ordner("ohnezahlen-ziel")).unwrap();
    assert_eq!((e.dateien.len(), e.fehlend, e.ungeprueft), (8, 0, true));
}

#[test]
fn unvollstaendige_trefferliste() {
    let s = Suche { datum: "20250101-20261231".into(), ..Suche::default() };
    let t = klient(&bestand("block1", Verhalten { hoechstens: Some(1), ..Verhalten::default() })).suche(&s).unwrap();
    assert_eq!((t.studien.len(), t.gekuerzt), (2, false), "in Blöcken nachgefragt");
    let t = klient(&bestand("teil", Verhalten { teilantwort: true, ..Verhalten::default() })).suche(&s).unwrap();
    assert!(t.gekuerzt, "Server meldet selbst eine unvollständige Liste");
}

#[test]
fn falsche_und_abgebrochene_bilder() {
    let v = |stoerung| Verhalten { stoerung, ..Verhalten::default() };
    let e = lade(&klient(&bestand("falsch", v(Stoerung::FalschesBild))), STUDIE, &ordner("falsch-ziel")).unwrap();
    assert_eq!((e.dateien.len(), e.fehlend), (1, 7), "nur das verlangte Bild zählt");
    assert!(e.erster_fehler.unwrap().contains("anderes Bild"));
    let ziel = ordner("abbruch-ziel");
    let e = lade(&klient(&bestand("abbruch", v(Stoerung::Abbruch))), STUDIE, &ziel).unwrap();
    assert_eq!((e.dateien.len(), e.fehlend), (4, 4));
    assert_eq!(std::fs::read_dir(&ziel).unwrap().count(), 4, "keine halben Dateien");
}

#[test]
fn verstaendliche_fehler_ohne_patientendaten() {
    let such = Suche { name: "Geheimname".into(), ..Suche::default() };
    for (i, (st, soll)) in [
        (Stoerung::Fehler500, "Fehler 500"),
        (Stoerung::Weiterleitung, "leitet"),
        (Stoerung::KeinDicomweb, "Unerwartete Antwort"),
    ]
    .into_iter()
    .enumerate()
    {
        let g = bestand(&format!("fehler{i}"), Verhalten { stoerung: st, ..Verhalten::default() });
        let f = format!("{:#}", klient(&g).suche(&such).err().unwrap());
        assert!(f.contains(soll) && !f.contains("Geheim"), "{f}");
    }
    // Niemand hört zu
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let a = format!("http://{}", l.local_addr().unwrap());
    drop(l);
    let f = format!("{:#}", Klient::neu(&a, None, false).unwrap().suche(&such).err().unwrap());
    assert!(f.contains("keine Verbindung") && !f.contains("Geheim"), "{f}");
}

#[test]
fn anmeldung_und_abbruch() {
    let v = Verhalten { anmeldung: Some(("test".into(), "geh:eim".into())), ..Verhalten::default() };
    let g = bestand("anmeldung", v);
    let s = Suche { name: "Muster".into(), ..Suche::default() };
    let k = |k| Klient::neu(&g.adresse, k, false).unwrap();
    assert_eq!(k(Some(("test", "geh:eim"))).suche(&s).unwrap().studien.len(), 1);
    for falsch in [None, Some(("test", "falsch"))] {
        assert!(format!("{:#}", k(falsch).suche(&s).err().unwrap()).contains("Anmeldung"));
    }
    let r = k(Some(("test", "geh:eim"))).lade(STUDIE, None, &ordner("stopp-ziel"), &AtomicBool::new(true), |_, _| {});
    assert!(format!("{:#}", r.unwrap_err()).contains("Abgebrochen"));
}
