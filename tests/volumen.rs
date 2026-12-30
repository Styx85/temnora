//! Volumen aus Dateien: Werte und Lage gegen eine bekannte Vorschrift, die nur vom Ort im Patienten abhängt.
use dicom_core::{DataElement, PrimitiveValue, VR};
use dicom_dictionary_std::tags as t;
use dicom_object::InMemDicomObject;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use temnora::modell::lies_pfade;
use temnora::testdaten::Raster;
use temnora::volumen::Volumen;

fn ordner(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("vol-{name}"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// Ungleiche Maße und Abstände, damit vertauschte Achsen auffallen; Schichten laufen fußwärts
fn raster() -> Raster<'static> {
    Raster {
        serie: 1,
        modalitaet: "CT",
        masse: [9, 7, 6],
        ort: [-20.0, -35.0, 100.0],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        schritt: [2.0, 3.0, 5.0],
    }
}

/// Eindeutig für jeden Ort
fn formel(p: [f64; 3]) -> f64 {
    1000.0 + 3.0 * p[0] + 7.0 * p[1] - 11.0 * p[2]
}

fn lade(name: &str, r: &Raster, faktor: impl Fn(u16) -> f64, felder: impl Fn(u16, &mut InMemDicomObject)) -> anyhow::Result<Volumen> {
    let p = ordner(name);
    r.schreibe(&p, faktor, formel, felder).unwrap();
    let (serien, kaputt) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    assert_eq!((serien.len(), kaputt), (1, 0));
    Volumen::lade(&serien[0], &AtomicBool::new(false), |_, _| {})
}

fn pruefe(v: &Volumen, toleranz: f64) {
    for k in 0..v.masse[2] {
        for j in 0..v.masse[1] {
            for i in 0..v.masse[0] {
                let ort = v.gitter.ort([i as f64, j as f64, k as f64]);
                let w = v.wert([i, j, k]).unwrap();
                assert!((w - formel(ort)).abs() <= toleranz, "{i} {j} {k}: {w} statt {}", formel(ort));
            }
        }
    }
}

#[test]
fn werte_liegen_am_richtigen_ort() {
    let v = lade("axial", &raster(), |_| 1.0, |_, _| {}).unwrap();
    assert_eq!((v.masse, v.gitter.schritt, v.einheit.as_str()), ([9, 7, 6], [2.0, 3.0, 5.0], "HU"));
    // Unterste Schicht zuerst: 100 - 5 · 5 = 75 mm
    assert_eq!(v.gitter.ort, [-20.0, -35.0, 75.0]);
    assert_eq!(v.gitter.achsen[2], [0.0, 0.0, 1.0]);
    // 1000 + 3·(-20) + 7·(-35) - 11·75 = -130
    assert_eq!(v.wert([0, 0, 0]), Some(-130.0));
    pruefe(&v, 0.0);
    assert_eq!(v.wert([9, 0, 0]), None);
}

#[test]
fn schraege_und_koronare_schichten() {
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let schraeg = Raster { achsen: [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]], ..raster() };
    pruefe(&lade("schraeg", &schraeg, |_| 1.0, |_, _| {}).unwrap(), 0.501);
    let koronar = Raster { achsen: [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]], ..raster() };
    pruefe(&lade("koronar", &koronar, |_| 1.0, |_, _| {}).unwrap(), 0.0);
}

#[test]
fn umrechnung_je_schicht() {
    // PET: Jede Schicht hat ihren eigenen Faktor (Pflichttest 6)
    let v = lade("faktoren", &raster(), |k| 0.25 * (k + 1) as f64, |_, _| {}).unwrap();
    pruefe(&v, 0.76);
}

#[test]
fn fuellwerte_sind_keine_messwerte() {
    // 11 · 5 = 55 je Schicht; Füllwert ist der gespeicherte Wert des ersten Punkts der untersten Schicht (-130)
    let feld = |ab: i32, bis: Option<i32>| {
        move |_: u16, o: &mut InMemDicomObject| {
            // Absichtlich ohne Vorzeichen geschrieben, wie es manche Geräte tun
            let w = |x: i32| PrimitiveValue::from(x as i16 as u16);
            o.put(DataElement::new(t::PIXEL_PADDING_VALUE, VR::US, w(ab)));
            if let Some(b) = bis {
                o.put(DataElement::new(t::PIXEL_PADDING_RANGE_LIMIT, VR::US, w(b)));
            }
        }
    };
    let v = lade("fuell1", &raster(), |_| 1.0, feld(-130, None)).unwrap();
    assert_eq!((v.wert([0, 0, 0]), v.wert([1, 0, 0])), (None, Some(-124.0)));
    let v = lade("fuell2", &raster(), |_| 1.0, feld(-130, Some(-120))).unwrap();
    assert_eq!((v.wert([0, 0, 0]), v.wert([1, 0, 0]), v.wert([2, 0, 0])), (None, None, Some(-118.0)));
}

#[test]
fn ungeeignete_serien() {
    let f = |name: &str, felder: &dyn Fn(u16, &mut InMemDicomObject)| format!("{:#}", lade(name, &raster(), |_| 1.0, felder).err().expect(name));
    let setze = |o: &mut InMemDicomObject, tag, vr, w: &str| {
        o.put(DataElement::new(tag, vr, w));
    };
    assert!(f("abstand", &|k, o| if k == 3 { setze(o, t::PIXEL_SPACING, VR::DS, "3\\2.1") }).contains("Bildpunkte wechselt"));
    assert!(f("einheit", &|k, o| if k == 3 { setze(o, t::RESCALE_TYPE, VR::LO, "US") }).contains("Einheiten"));
    assert!(f("bezug", &|k, o| if k == 3 { setze(o, t::FRAME_OF_REFERENCE_UID, VR::UI, "1.2.3") }).contains("Bezugssystem"));
    assert!(f("ohnelage", &|k, o| if k == 3 { o.remove_element(t::IMAGE_POSITION_PATIENT); }).contains("Lage"));
    assert!(f("groesse", &|k, o| if k == 3 {
        o.put(DataElement::new(t::ROWS, VR::US, PrimitiveValue::from(6u16)));
    }).contains("verschieden groß"));
    // Fehlende Schicht
    let p = ordner("luecke");
    let d = raster().schreibe(&p, |_| 1.0, formel, |_, _| {}).unwrap();
    std::fs::remove_file(&d[2]).unwrap();
    let (s, _) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    let e = Volumen::lade(&s[0], &AtomicBool::new(false), |_, _| {}).err().unwrap().to_string();
    assert!(e.contains("fehlen Schichten (10.0 statt 5.0 mm)"), "{e}");
}

#[test]
fn laengliche_und_sehr_kleine_punkte() {
    // Pflichttest 12: Abstände bleiben genau, wie die Datei sie nennt
    let r = Raster { schritt: [0.05, 4.0, 0.08], ..raster() };
    let v = lade("klein", &r, |_| 1.0, |_, _| {}).unwrap();
    assert!((v.gitter.schritt[0] - 0.05).abs() < 1e-12 && v.gitter.schritt[1] == 4.0 && (v.gitter.schritt[2] - 0.08).abs() < 1e-9);
    assert!((v.gitter.ml() - 0.05 * 4.0 * 0.08 / 1000.0).abs() < 1e-15);
}
