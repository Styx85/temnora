//! Ganzer Weg von der Datei bis zum Bildpunkt, mit künstlichen Daten.
use temnora::bild::{Bild, Fenster};
use temnora::lader::Lader;
use temnora::modell::{Serie, lies_pfade};
use temnora::testdaten::{Vorlage, rumpf, schreibe};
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
    let g = b.grau(b.fenster, false).unwrap();
    assert_eq!((g[0], g[88 * 128 + 64]), (0, 255));
    assert_eq!(b.grau(b.fenster, true).unwrap()[0], 255);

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

fn us(o: &mut dicom_object::DefaultDicomObject, tag: dicom_core::Tag, v: Vec<u16>) {
    o.put(dicom_core::DataElement::new(tag, dicom_core::VR::US, dicom_core::PrimitiveValue::U16(v.into())));
}
fn cs(o: &mut dicom_object::DefaultDicomObject, tag: dicom_core::Tag, v: &str) {
    o.put(dicom_core::DataElement::new(tag, dicom_core::VR::CS, v));
}
fn reihe(start: u16, bits: u16, werte: Vec<u16>, art: Option<&str>) -> dicom_core::value::DataSetSequence<dicom_object::InMemDicomObject> {
    use dicom_core::{DataElement, PrimitiveValue, VR};
    use dicom_dictionary_std::tags as t;
    let mut r = dicom_object::InMemDicomObject::new_empty();
    r.put(DataElement::new(t::LUT_DESCRIPTOR, VR::US, PrimitiveValue::U16(vec![werte.len() as u16, start, bits].into())));
    r.put(DataElement::new(t::LUT_DATA, VR::OW, PrimitiveValue::U16(werte.into())));
    if let Some(a) = art {
        r.put(DataElement::new(t::MODALITY_LUT_TYPE, VR::LO, a));
    }
    vec![r].into()
}

/// 32 × 32 Punkte: Punkt i hat den Wert i
fn rampe(o: &mut dicom_object::DefaultDicomObject) {
    use dicom_core::{DataElement, PrimitiveValue, VR};
    use dicom_dictionary_std::tags as t;
    us(o, t::PIXEL_REPRESENTATION, vec![0]);
    o.put(DataElement::new(t::PIXEL_DATA, VR::OW, PrimitiveValue::U16((0..1024).collect::<Vec<u16>>().into())));
    o.remove_element(t::WINDOW_CENTER);
    o.remove_element(t::WINDOW_WIDTH);
    o.remove_element(t::RESCALE_SLOPE);
    o.remove_element(t::RESCALE_INTERCEPT);
}

#[test]
fn umrechnungstabelle_liefert_messwerte() {
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let b = veraendert("modlut", |o| {
        rampe(o);
        o.put(DataElement::new(t::MODALITY_LUT_SEQUENCE, VR::SQ, reihe(1, 16, vec![500, 700, 60000], Some("OD"))));
    });
    // Unter dem Anfang gilt der erste, über dem Ende der letzte Eintrag
    let w: Vec<_> = (0..5).map(|x| b.messwert(x as f64, 0.0).unwrap()).collect();
    assert_eq!(w, [500.0, 500.0, 700.0, 60000.0, 60000.0]);
    assert_eq!(b.einheit, "OD × 1000");
}

#[test]
fn kontrasttabelle_gilt_bis_zum_eigenen_fenster() {
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let voi = |o: &mut dicom_object::DefaultDicomObject| {
        rampe(o);
        o.put(DataElement::new(t::VOILUT_SEQUENCE, VR::SQ, reihe(2, 12, vec![0, 819, 4095], None)));
    };
    let b = veraendert("voilut", voi);
    assert_eq!(b.grau(None, false).unwrap()[..6], [0, 0, 0, 51, 255, 255]);
    assert_eq!(b.grau(None, true).unwrap()[..6], [255, 255, 255, 204, 0, 0]);
    let f = Fenster { mitte: 512.0, breite: 1024.0 };
    assert_eq!(b.grau(Some(f), false).unwrap()[1023], 255);
    // MONOCHROME1 kehrt nach der Tabelle um
    let m1 = veraendert("voilut1", |o| {
        voi(o);
        cs(o, t::PHOTOMETRIC_INTERPRETATION, "MONOCHROME1");
    });
    assert_eq!(m1.grau(None, false).unwrap()[..6], [255, 255, 255, 204, 0, 0]);
    // Bei CT beginnt die Tabelle mit Vorzeichen: 0xFC18 = -1000 HU
    let ct = veraendert("voilut2", |o| {
        o.remove_element(t::WINDOW_CENTER);
        o.put(DataElement::new(t::VOILUT_SEQUENCE, VR::SQ, reihe(0xFC18, 8, vec![100, 200], None)));
    });
    assert_eq!(ct.messwert(0.0, 0.0), Some(-1000.0));
    let g = ct.grau(None, false).unwrap();
    // Luft (-1000) trifft den ersten Eintrag, Weichteil (45) den letzten
    assert_eq!((g[0], g[16 * 32 + 16]), (100, 200));
}

#[test]
fn farbpalette() {
    use dicom_core::{DataElement, PrimitiveValue, VR};
    use dicom_dictionary_std::tags as t;
    let b = veraendert("palette", |o| {
        rampe(o);
        cs(o, t::PHOTOMETRIC_INTERPRETATION, "PALETTE COLOR");
        for (b, d, w) in [
            (t::RED_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR, t::RED_PALETTE_COLOR_LOOKUP_TABLE_DATA, [0, 65535, 0]),
            (t::GREEN_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR, t::GREEN_PALETTE_COLOR_LOOKUP_TABLE_DATA, [0, 0, 32896]),
            (t::BLUE_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR, t::BLUE_PALETTE_COLOR_LOOKUP_TABLE_DATA, [257, 0, 0]),
        ] {
            us(o, b, vec![3, 0, 16]);
            o.put(DataElement::new(d, VR::OW, PrimitiveValue::U16(w.to_vec().into())));
        }
    });
    let temnora::bild::Pixel::Rgb(v) = &b.pixel else { panic!("kein Farbbild") };
    assert_eq!(v[..12], [0, 0, 1, 255, 0, 0, 0, 128, 0, 0, 128, 0]);
    assert_eq!(b.messwert(0.0, 0.0), None);
}

#[test]
fn unkomprimiertes_ybr422() {
    use dicom_core::{DataElement, PrimitiveValue, VR};
    use dicom_dictionary_std::tags as t;
    let b = veraendert("ybr422", |o| {
        cs(o, t::PHOTOMETRIC_INTERPRETATION, "YBR_FULL_422");
        us(o, t::SAMPLES_PER_PIXEL, vec![3]);
        us(o, t::PLANAR_CONFIGURATION, vec![0]);
        us(o, t::BITS_ALLOCATED, vec![8]);
        us(o, t::BITS_STORED, vec![8]);
        us(o, t::HIGH_BIT, vec![7]);
        us(o, t::PIXEL_REPRESENTATION, vec![0]);
        // Reines Rot und, mit denselben Farbanteilen, ein dunklerer Punkt
        let d: Vec<u8> = [76u8, 40, 85, 255].repeat(512);
        o.put(DataElement::new(t::PIXEL_DATA, VR::OB, PrimitiveValue::U8(d.into())));
    });
    let temnora::bild::Pixel::Rgb(v) = &b.pixel else { panic!("kein Farbbild") };
    assert_eq!(v[..6], [254, 0, 0, 218, 0, 0]);
    assert_eq!(v.len(), 32 * 32 * 3);
}

#[test]
fn roentgen_thorax() {
    let p = ordner("roentgen");
    for (s, tabelle) in [(1, true), (2, false)] {
        temnora::testdaten::roentgen(&p, s, "Thorax", 256, tabelle).unwrap();
    }
    let (serien, kaputt) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    assert_eq!((serien.len(), kaputt), (2, 0));
    let (l, _) = lade(Arc::new(serien), vec![(0, 0), (1, 0)], usize::MAX);
    for s in 0..2 {
        let b = l.hole((s, 0)).unwrap().unwrap();
        assert_eq!(b.raender().unwrap(), ["R", "L", "H", "F"]);
        assert_eq!(b.voi.is_some(), s == 0);
        // Am Detektor gemessen: 256 Punkte auf 430 mm
        let (mm, einheit) = b.strecke((0.0, 0.0), (256.0, 0.0));
        assert!((mm - 430.0).abs() < 0.01 && einheit == "mm (Detektor)");
        // Beide Fassungen zeigen dasselbe: Luft dunkel, Lunge dunkler als Herz, Marke hell
        let g = b.grau(None, false).unwrap();
        let an = |x: f64, y: f64| g[((y + 1.0) * 128.0) as usize * 256 + ((x + 1.0) * 128.0) as usize];
        assert!(an(-0.95, -0.95) < 15, "Luft");
        assert!(an(-0.4, 0.02) + 60 < an(0.2, 0.3), "Lunge und Herz");
        // Die Kennlinie der Tabelle endet rechnerisch bei 251, das Fenster bei 255
        assert_eq!(an(0.87, -0.85), [251, 255][s], "Seitenmarke auf der linken Patientenseite");
    }
}

#[test]
fn kontrasttabelle_in_sonderfaellen() {
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let voi = |o: &mut dicom_object::DefaultDicomObject, r| {
        rampe(o);
        o.put(DataElement::new(t::VOILUT_SEQUENCE, VR::SQ, r));
    };
    // Vorzeichenbehaftete Punkte, aber nur positive Messwerte: Anfang 40000 bleibt positiv
    let b = veraendert("voi_hoch", |o| {
        voi(o, reihe(40000, 8, vec![100, 200], None));
        us(o, t::PIXEL_REPRESENTATION, vec![1]);
        o.put(DataElement::new(t::RESCALE_SLOPE, VR::DS, "1"));
        o.put(DataElement::new(t::RESCALE_INTERCEPT, VR::DS, "39998"));
    });
    assert_eq!(b.messwert(0.0, 0.0), Some(39998.0));
    // Der Eingang reicht hier von 7230 bis 72765, nur 40000 liegt darin
    assert_eq!(b.grau(None, false).unwrap()[..5], [100, 100, 100, 200, 200]);

    // Fallende Tabelle: Beim eigenen Fenster bleiben kleine Werte hell
    let b = veraendert("voi_fallend", |o| voi(o, reihe(0, 8, (0..256).rev().collect(), None)));
    let (tab, eigen) = (b.grau(None, false).unwrap(), b.grau(b.fenster_aus_tabelle(), false).unwrap());
    assert!(tab[0] > 250 && eigen[0] > 250 && tab[255] < 5 && eigen[255] < 5);

    // Unbrauchbare Tabelle: Hinweis und Fenster aus dem Inhalt statt schwarzem Bild
    let b = veraendert("voi_dunkel", |o| voi(o, reihe(0, 16, (0..1024).collect(), None)));
    assert!(b.voi.is_none() && b.hinweise.len() == 1);
    assert!(b.grau(None, false).unwrap()[1023] > 250);
}

fn feld(o: &mut dicom_object::DefaultDicomObject, tag: dicom_core::Tag, vr: dicom_core::VR, v: &str) {
    o.put(dicom_core::DataElement::new(tag, vr, v));
}

#[test]
fn unklare_umrechnung() {
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let p = ordner("unklar");
    let d = schreibe(&p, &CT, 32, 1, rumpf).unwrap().remove(0);
    let bild = |f: &dyn Fn(&mut dicom_object::DefaultDicomObject)| {
        let mut o = dicom_object::open_file(&d).unwrap();
        f(&mut o);
        Bild::lade(&o, 0)
    };
    let tab = |o: &mut dicom_object::DefaultDicomObject| {
        rampe(o);
        o.put(DataElement::new(t::MODALITY_LUT_SEQUENCE, VR::SQ, reihe(0, 16, vec![7, 9], Some("US"))));
    };
    assert_eq!(bild(&tab).unwrap().messwert(1.0, 0.0), Some(9.0));
    assert!(bild(&|o| { tab(o); feld(o, t::RESCALE_SLOPE, VR::DS, "2"); }).is_err(), "Tabelle und Formel");
    // Angiographie: gespeicherte Werte zeigen und das im Bild vermerken
    let xa = bild(&|o| { tab(o); cs(o, t::PIXEL_INTENSITY_RELATIONSHIP, "LOG"); }).unwrap();
    assert_eq!((xa.messwert(1.0, 0.0), xa.einheit.as_str(), xa.hinweise.len()), (Some(1.0), "", 1));
    assert!(bild(&|o| feld(o, t::RESCALE_SLOPE, VR::DS, "0")).is_err());
    assert!(bild(&|o| feld(o, t::RESCALE_SLOPE, VR::DS, "eins")).is_err());
    // PET: Einheit nur mit Umrechnung
    let pet = |o: &mut dicom_object::DefaultDicomObject| {
        cs(o, t::MODALITY, "PT");
        cs(o, t::UNITS, "BQML");
    };
    assert_eq!(bild(&pet).unwrap().einheit, "Bq/ml");
    assert_eq!(bild(&|o| { pet(o); o.remove_element(t::RESCALE_SLOPE); }).unwrap().einheit, "");
}

#[test]
fn hinweise_seitenverhaeltnis_und_tiere() {
    use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
    use dicom_dictionary_std::tags as t;
    let b = veraendert("hinweise", |o| {
        o.put(DataElement::new(Tag(0x6000, 0x3000), VR::OW, PrimitiveValue::U16(vec![0; 64].into())));
        cs(o, t::SHUTTER_SHAPE, "RECTANGULAR");
        cs(o, t::ANATOMICAL_ORIENTATION_TYPE, "QUADRUPED");
    });
    assert_eq!(b.hinweise.len(), 2);
    assert_eq!(b.raender(), None);
    let b = veraendert("aspekt", |o| {
        o.remove_element(t::PIXEL_SPACING);
        feld(o, t::PIXEL_ASPECT_RATIO, VR::IS, "4\\3");
    });
    assert!((b.seitenverhaeltnis() - 4.0 / 3.0).abs() < 1e-12);
    assert_eq!(b.strecke((0.0, 0.0), (0.0, 3.0)), (4.0, "Bildpunktbreiten"));
    assert!(b.hinweise.is_empty());
}

#[test]
fn berechnetes_fenster_nutzt_die_ganze_spanne() {
    use dicom_core::VR;
    use dicom_dictionary_std::tags as t;
    // Werte 0 bis 10,23
    let b = veraendert("klein", |o| {
        rampe(o);
        feld(o, t::RESCALE_SLOPE, VR::DS, "0.01");
        feld(o, t::RESCALE_INTERCEPT, VR::DS, "0");
    });
    let f = Fenster { mitte: 1.0, breite: 2.0 };
    let g = b.grau(Some(f), false).unwrap();
    // 0 schwarz, 1,00 mittelgrau, 1,50 noch nicht weiß, 2,00 weiß
    assert_eq!([0, 100, 150, 200].map(|i| g[i]), [0, 128, 191, 255]);
}

/// Verpackt einen Datenstrom als komprimierte DICOM-Datei
fn verpackt(name: &str, ts: &str, strom: Vec<u8>, art: &str, farben: u16, (bits, groesse): (u16, u16)) -> anyhow::Result<Bild> {
    use dicom_core::{DataElement, VR, value::PixelFragmentSequence};
    use dicom_dictionary_std::tags as t;
    let d = schreibe(&ordner(name), &CT, groesse, 1, rumpf)?.remove(0);
    let mut o = dicom_object::open_file(&d)?;
    o.meta_mut().transfer_syntax = ts.into();
    cs(&mut o, t::PHOTOMETRIC_INTERPRETATION, art);
    feld(&mut o, t::RESCALE_INTERCEPT, VR::DS, "0");
    let belegt = if bits > 8 { 16 } else { 8 };
    for (x, v) in [(t::SAMPLES_PER_PIXEL, farben), (t::PLANAR_CONFIGURATION, 0), (t::BITS_ALLOCATED, belegt), (t::BITS_STORED, bits), (t::HIGH_BIT, bits - 1), (t::PIXEL_REPRESENTATION, 0)] {
        us(&mut o, x, vec![v]);
    }
    let mut strom = strom;
    if strom.len() % 2 == 1 {
        strom.push(0);
    }
    o.put(DataElement::new(t::PIXEL_DATA, VR::OB, PixelFragmentSequence::new_fragments(vec![strom])));
    // Über die Platte, damit auch das Lesen der Datei geprüft ist
    o.write_to_file(&d)?;
    Bild::lade(&dicom_object::open_file(&d)?, 0)
}

#[test]
fn jpeg_farben_aus_echtem_datenstrom() {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
    const TS: &str = "1.2.840.10008.1.2.4.50";
    let kodiere = |punkt: [u8; 3], art| {
        let mut d = Vec::new();
        let mut e = Encoder::new(&mut d, 100);
        e.set_sampling_factor(SamplingFactor::F_1_1);
        e.encode(&punkt.repeat(16 * 16), 16, 16, art).unwrap();
        d
    };
    // JFIF-Marke entfernen und auf Wunsch eine Adobe-Marke einsetzen
    let ohne_jfif = |d: Vec<u8>, adobe: Option<u8>| {
        assert_eq!(d[2..4], [0xFF, 0xE0]);
        let ab = 4 + u16::from_be_bytes([d[4], d[5]]) as usize;
        let mut n = vec![0xFF, 0xD8];
        if let Some(a) = adobe {
            n.extend([0xFF, 0xEE, 0, 14]);
            n.extend(b"Adobe\0\x64\0\0\0\0");
            n.push(a);
        }
        n.extend(&d[ab..]);
        n
    };
    let nah = |b: &Bild, soll: [u8; 3]| {
        let temnora::bild::Pixel::Rgb(v) = &b.pixel else { panic!("kein Farbbild") };
        assert!(v[..3].iter().zip(soll).all(|(a, b)| a.abs_diff(b) <= 3), "{:?} statt {soll:?}", &v[..3]);
    };
    let rot = [200, 30, 40];
    // Üblich: YCbCr im Datenstrom, gleich wie die Datei es nennt
    for art in ["YBR_FULL_422", "RGB"] {
        let b = verpackt(&format!("jpeg_{art}"), TS, kodiere(rot, ColorType::Rgb), art, 3, (8, 16)).unwrap();
        nah(&b, rot);
        assert!(b.hinweise.is_empty());
    }
    // Echtes RGB mit Adobe-Marke 0: keine zweite Umrechnung
    let roh = kodiere(rot, ColorType::Ycbcr);
    let b = verpackt("jpeg_rgb", TS, ohne_jfif(roh.clone(), Some(0)), "RGB", 3, (8, 16)).unwrap();
    nah(&b, rot);
    assert!(b.hinweise.is_empty());
    // Ohne jede Marke und „RGB“: nicht entscheidbar, also Hinweis im Bild
    assert_eq!(verpackt("jpeg_unklar", TS, ohne_jfif(roh, None), "RGB", 3, (8, 16)).unwrap().hinweise.len(), 1);
    // Bildmaße der Datei weichen vom Datenstrom ab
    assert!(verpackt("jpeg_masse", TS, kodiere(rot, ColorType::Rgb), "RGB", 3, (8, 32)).is_err());
    // Graustufen
    let mut d = Vec::new();
    Encoder::new(&mut d, 100).encode(&[77; 256], 16, 16, ColorType::Luma).unwrap();
    let b = verpackt("jpeg_grau", TS, d, "MONOCHROME2", 1, (8, 16)).unwrap();
    assert!((b.messwert(3.0, 3.0).unwrap() - 77.0).abs() <= 1.0);
}

#[test]
fn jpegls_aus_echtem_datenstrom() {
    use charls::{CharLS, FrameInfo};
    let werte: Vec<u16> = (0..256).map(|i| i * 16).collect();
    let bytes: Vec<u8> = werte.iter().flat_map(|w| w.to_le_bytes()).collect();
    let info = |b| FrameInfo { width: 16, height: 16, bits_per_sample: b, component_count: 1 };
    let d = CharLS::default().encode(info(12), 0, &bytes).unwrap();
    const TS: &str = "1.2.840.10008.1.2.4.80";
    let b = verpackt("ls12", TS, d.clone(), "MONOCHROME2", 1, (12, 16)).unwrap();
    assert_eq!(b.messwert(5.0, 3.0), Some(53.0 * 16.0));
    assert!(verpackt("ls_bits", TS, d.clone(), "MONOCHROME2", 1, (8, 16)).is_err(), "12 Bit in 8-Bit-Bild");
    assert!(verpackt("ls_masse", TS, d, "MONOCHROME2", 1, (12, 8)).is_err(), "Datenstrom größer als die Datei angibt");
}
