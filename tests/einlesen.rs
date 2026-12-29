//! Ganzer Weg von der Datei bis zum Bildpunkt, mit künstlichen Daten.
use tomela::bild::{Bild, Fenster};
use tomela::lader::Lader;
use tomela::modell::{Serie, lies_pfade};
use tomela::testdaten::{Vorlage, rumpf, schreibe};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn ordner(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn lade(serien: Arc<Vec<Serie>>, wuensche: Vec<(usize, usize)>, grenze: usize) -> (Lader, Vec<(usize, usize)>) {
    let (s, r) = async_channel::unbounded();
    let l = Lader::neu(2, grenze, move |k| {
        let _ = s.send_blocking(k);
    });
    l.setze_serien(serien);
    l.wuensche(wuensche);
    let mut da = Vec::new();
    // Ende, sobald eine halbe Sekunde nichts mehr kommt
    let mut ruhe = 0;
    while ruhe < 50 {
        match r.try_recv() {
            Ok(k) => (da.push(k), ruhe = 0).1,
            Err(_) => (std::thread::sleep(Duration::from_millis(10)), ruhe += 1).1,
        }
        assert!(da.len() < 1000, "Lader läuft im Kreis");
    }
    (l, da)
}

const CT: Vorlage = Vorlage { serie: 1, modalitaet: "CT", name: "CT", fenster: Some(("40", "400")), achse: "-1024" };

#[test]
fn ct_von_datei_bis_messwert() {
    let p = ordner("ct");
    schreibe(&p, &CT, 128, 9, rumpf).unwrap();
    schreibe(&p, &Vorlage { serie: 2, modalitaet: "MR", fenster: None, achse: "0", ..CT }, 64, 3, |x, _, _| (x * 100.0) as i16)
        .unwrap();
    std::fs::write(p.join("notiz.txt"), "kein DICOM").unwrap();
    std::fs::write(p.join("kaputt.dcm"), [vec![0u8; 128], b"DICMmuell".to_vec()].concat()).unwrap();

    // Kopie eines Bildes darf nicht doppelt erscheinen
    std::fs::copy(p.join("s1_003.dcm"), p.join("kopie.dcm")).unwrap();

    let (serien, kaputt) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    assert_eq!(kaputt, 1);
    assert_eq!(serien.iter().map(|s| s.bilder.len()).collect::<Vec<_>>(), [9, 3]);
    assert_eq!(serien[0].patient, "Muster, Erika");
    assert_eq!(serien[0].datum, "29.12.2026");
    let nr: Vec<_> = serien[0].bilder.iter().map(|b| b.nummer.unwrap()).collect();
    assert_eq!(nr, (1..=9).collect::<Vec<_>>());

    let (l, _) = lade(Arc::new(serien), vec![(0, 4), (1, 1)], usize::MAX);
    let b: Arc<Bild> = l.hole((0, 4)).unwrap().unwrap();
    // Luft, Wirbelsäule, Lunge, Weichteil
    assert_eq!(b.messwert(1.0, 1.0), Some(-1000.0));
    assert_eq!(b.messwert(64.0, 88.0), Some(700.0));
    assert_eq!(b.messwert(41.0, 64.0), Some(-850.0));
    assert_eq!(b.messwert(64.0, 64.0), Some(45.0));
    assert_eq!(b.messwert(128.0, 0.0), None);
    assert_eq!(b.fenster, Some(Fenster { mitte: 40.0, breite: 400.0 }));
    assert_eq!(b.einheit, "HU");
    // 128 Punkte auf 400 mm: 3,125 mm je Punkt
    let (mm, einheit) = b.strecke((0.0, 0.0), (3.0, 4.0));
    assert!((mm - 15.625).abs() < 1e-9 && einheit == "mm");
    let g = b.grau(b.fenster.unwrap(), false).unwrap();
    assert_eq!((g[0], g[88 * 128 + 64]), (0, 255));
    assert_eq!(b.grau(b.fenster.unwrap(), true).unwrap()[0], 255);

    let mr = l.hole((1, 1)).unwrap().unwrap();
    assert_eq!(mr.messwert(0.0, 0.0), Some(-98.0));
    assert!(mr.fenster.is_none() && mr.fenster_aus_inhalt().breite > 150.0);
}

#[test]
fn voller_speicher_laedt_nicht_im_kreis() {
    let p = ordner("speicher");
    schreibe(&p, &CT, 64, 20, rumpf).unwrap();
    let (serien, _) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    // Platz für drei Bilder (64 × 64 × 2 Byte)
    let grenze = 3 * 64 * 64 * 2;
    let (l, da) = lade(Arc::new(serien), (0..20).map(|i| (0, (i + 10) % 20)).collect(), grenze);
    assert!(l.hole((0, 10)).is_some(), "sichtbares Bild muss da sein");
    assert!(l.belegt() <= grenze);
    assert!(da.len() < 12, "{} Ladevorgänge", da.len());
}

#[test]
fn abgeschnittene_datei_meldet_fehler() {
    let p = ordner("kurz");
    let f = schreibe(&p, &CT, 64, 1, rumpf).unwrap().remove(0);
    let d = std::fs::read(&f).unwrap();
    std::fs::write(&f, &d[..d.len() - 3000]).unwrap();
    let (serien, _) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    assert_eq!(serien.len(), 1);
    let (l, _) = lade(Arc::new(serien), vec![(0, 0)], usize::MAX);
    assert!(l.hole((0, 0)).unwrap().is_err());
}

/// Ändert Felder einer erzeugten Datei und liefert das geladene Bild.
fn veraendert(name: &str, f: impl Fn(&mut dicom_object::DefaultDicomObject)) -> Arc<Bild> {
    let p = ordner(name);
    let d = schreibe(&p, &CT, 32, 1, rumpf).unwrap().remove(0);
    let mut o = dicom_object::open_file(&d).unwrap();
    f(&mut o);
    o.write_to_file(&d).unwrap();
    let (serien, _) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    let (l, _) = lade(Arc::new(serien), vec![(0, 0)], usize::MAX);
    l.hole((0, 0)).unwrap().unwrap()
}

#[test]
fn einheiten_nur_mit_grundlage() {
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let setze = |o: &mut dicom_object::DefaultDicomObject, tag, vr, v: &str| {
        o.put(DataElement::new(tag, vr, v));
    };
    assert_eq!(veraendert("hu1", |o| setze(o, t::RESCALE_TYPE, VR::LO, "US")).einheit, "");
    assert_eq!(veraendert("hu2", |o| { o.remove_element(t::RESCALE_SLOPE); }).einheit, "");

    // Röntgen: am Detektor gemessen, außer ausdrücklich kalibriert
    let dx = |o: &mut dicom_object::DefaultDicomObject| {
        setze(o, t::MODALITY, VR::CS, "DX");
        o.remove_element(t::IMAGE_POSITION_PATIENT);
    };
    let e = |b: Arc<Bild>| b.strecke((0.0, 0.0), (1.0, 0.0)).1;
    assert_eq!(e(veraendert("dx1", dx)), "mm (Detektor)");
    assert_eq!(e(veraendert("dx2", |o| { dx(o); setze(o, t::PIXEL_SPACING_CALIBRATION_TYPE, VR::CS, "FIDUCIAL"); })), "mm");
}

#[test]
fn mehrbilddatei_liefert_jedes_einzelbild() {
    use dicom_core::{DataElement, PrimitiveValue, VR};
    use dicom_dictionary_std::tags as t;
    let p = ordner("mehrfach");
    let d = schreibe(&p, &CT, 16, 1, rumpf).unwrap().remove(0);
    let mut o = dicom_object::open_file(&d).unwrap();
    o.put(DataElement::new(t::NUMBER_OF_FRAMES, VR::IS, "6"));
    let px: Vec<u16> = (0..6 * 256).map(|i| (i / 256) as u16 + 1024).collect();
    o.put(DataElement::new(t::PIXEL_DATA, VR::OW, PrimitiveValue::U16(px.into())));
    o.write_to_file(&d).unwrap();
    let (serien, _) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    assert_eq!(serien[0].bilder.len(), 6);
    let (l, _) = lade(Arc::new(serien), (0..6).map(|i| (0, i)).collect(), usize::MAX);
    for i in 0..6 {
        assert_eq!(l.hole((0, i)).unwrap().unwrap().messwert(5.0, 5.0), Some(i as f64));
    }
}
