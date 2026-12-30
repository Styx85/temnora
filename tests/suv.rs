//! SUV gegen Prüfwerte, die außerhalb dieses Programms berechnet wurden:
//! 370 MBq F-18 (6586,2 s), 70 kg, SUV 1 entspricht bei Injektion 370e6 / 70000 = 5285,714 Bq/ml, danach mal 0,5^(t/T).
//! Mittelung über die Aufnahme als Summe aus 100 000 Zeitschritten (Python).
use dicom_core::{DataElement, PrimitiveValue, Tag, VR, value::DataSetSequence};
use dicom_dictionary_std::tags as t;
use dicom_object::InMemDicomObject;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use temnora::modell::{Serie, lies_pfade};
use temnora::testdaten::Raster;

const INJEKTION: f64 = 5285.714285714286;
const NACH_60: f64 = 3618.774003452011;
const NACH_80: f64 = 3189.437192870911;
/// Mittel über 180 s ab 60 und ab 80 min
const MITTEL_60: f64 = 3584.713075720293;
const MITTEL_80: f64 = 3159.4173050228164;

type O = InMemDicomObject;

fn setze(o: &mut O, tag: Tag, vr: VR, w: &str) {
    o.put(DataElement::new(tag, vr, w));
}

fn isotop(o: &mut O, f: impl Fn(&mut O)) {
    let mut r = o.get(t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE).and_then(|e| e.items()).map(|i| i[0].clone()).unwrap_or_else(O::new_empty);
    f(&mut r);
    o.put(DataElement::new(t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE, VR::SQ, DataSetSequence::from(vec![r])));
}

/// Zwei Betten zu je drei Schichten: Injektion 12:00, Aufnahmen um 13:00 und 13:20 über je 180 s, Bezug 13:00
fn grund(k: u16, o: &mut O) {
    let zwei = k >= 3;
    setze(o, t::PATIENT_WEIGHT, VR::DS, "70");
    setze(o, t::UNITS, VR::CS, "BQML");
    setze(o, t::CORRECTED_IMAGE, VR::CS, "DCAL\\ATTN\\DECY\\SCAT");
    setze(o, t::DECAY_CORRECTION, VR::CS, "START");
    setze(o, t::SERIES_DATE, VR::DA, "20261229");
    setze(o, t::SERIES_TIME, VR::TM, "130000");
    setze(o, t::ACQUISITION_DATE, VR::DA, "20261229");
    setze(o, t::ACQUISITION_TIME, VR::TM, if zwei { "132000.00" } else { "130000.00" });
    setze(o, t::ACTUAL_FRAME_DURATION, VR::IS, "180000");
    setze(o, t::DECAY_FACTOR, VR::DS, if zwei { "1.14539285" } else { "1.00950172" });
    setze(o, t::FRAME_REFERENCE_TIME, VR::DS, if zwei { "1289857.9" } else { "89857.9" });
    isotop(o, |r| {
        setze(r, t::RADIONUCLIDE_TOTAL_DOSE, VR::DS, "370000000");
        setze(r, t::RADIONUCLIDE_HALF_LIFE, VR::DS, "6586.2");
        setze(r, t::RADIOPHARMACEUTICAL_START_TIME, VR::TM, "120000");
        setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229120000");
    });
}

fn keine_korrektur(o: &mut O) {
    setze(o, t::CORRECTED_IMAGE, VR::CS, "DCAL\\ATTN\\SCAT");
    setze(o, t::DECAY_CORRECTION, VR::CS, "NONE");
    o.remove_element(t::DECAY_FACTOR);
}

fn serie(name: &str, f: &dyn Fn(u16, &mut O)) -> Serie {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("suv-{name}"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    let r = Raster {
        serie: 4,
        modalitaet: "PT",
        masse: [2, 2, 6],
        ort: [0.0; 3],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        schritt: [4.0, 4.0, 3.0],
    };
    r.schreibe(&p, |_| 1.0, |_| 1000.0, |k, o| {
        grund(k, o);
        f(k, o);
    })
    .unwrap();
    let (mut s, kaputt) = lies_pfade(&[p], &AtomicBool::new(false), |_, _| {});
    assert_eq!((s.len(), kaputt), (1, 0));
    s.remove(0)
}

/// Bq/ml, die in Bett 1 und Bett 2 SUV 1 ergeben
fn eins(name: &str, f: impl Fn(u16, &mut O)) -> [f64; 2] {
    let x = serie(name, &f).suv().unwrap().unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(x[..3].iter().all(|a| *a == x[0]) && x[3..].iter().all(|a| *a == x[3]));
    [1.0 / x[0], 1.0 / x[3]]
}

fn grund_ohne(name: &str, f: impl Fn(u16, &mut O)) -> String {
    serie(name, &f).suv().unwrap().err().unwrap_or_else(|| panic!("{name}: SUV trotz schlechter Angaben"))
}

#[track_caller]
fn nah(ist: [f64; 2], soll: [f64; 2], anteil: f64) {
    assert!((0..2).all(|i| (ist[i] / soll[i] - 1.0).abs() < anteil), "{ist:?} statt {soll:?}");
}

#[test]
fn arten_der_zerfallskorrektur() {
    nah(eins("start", |_, _| {}), [NACH_60; 2], 1e-9);
    nah(
        eins("admin", |k, o| {
            setze(o, t::DECAY_CORRECTION, VR::CS, "ADMIN");
            // Auf die Injektion bezogen: 2^(3600/6586,2) und 2^(4800/6586,2)
            setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.6572560" } else { "1.4606367" });
        }),
        [INJEKTION; 2],
        1e-9,
    );
    nah(eins("none", |_, o| keine_korrektur(o)), [MITTEL_60, MITTEL_80], 1e-9);
    // Sehr kurze Aufnahme: die Werte ohne Mittelung
    nah(
        eins("none_kurz", |_, o| {
            keine_korrektur(o);
            setze(o, t::ACTUAL_FRAME_DURATION, VR::IS, "1");
        }),
        [NACH_60, NACH_80],
        1e-6,
    );
}

#[test]
fn nachbearbeitete_serie() {
    let spaeter = |o: &mut O| setze(o, t::SERIES_TIME, VR::TM, "133000");
    // Der Zerfallsfaktor belegt 13:00 als Bezug
    nah(eins("spaet_df", |_, o| spaeter(o)), [NACH_60; 2], 1e-9);
    // Ohne ihn die Frame Reference Time
    nah(eins("spaet_frt", |_, o| { spaeter(o); o.remove_element(t::DECAY_FACTOR); }), [NACH_60; 2], 1e-9);
    // Ohne beides ist es geraten
    let e = grund_ohne("spaet_nichts", |_, o| {
        spaeter(o);
        o.remove_element(t::DECAY_FACTOR);
        o.remove_element(t::FRAME_REFERENCE_TIME);
    });
    assert!(e.contains("Bezugszeitpunkt"), "{e}");
    // Nur Bett 2 vorhanden: Seine Aufnahme (13:20) ist nicht der Bezug, Zerfallsfaktor und Abstand ergeben 13:00
    let bett2 = |o: &mut O| {
        spaeter(o);
        setze(o, t::ACQUISITION_TIME, VR::TM, "132000");
        setze(o, t::DECAY_FACTOR, VR::DS, "1.14539285");
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "1289857.9");
    };
    nah(eins("nur_bett2", |_, o| bett2(o)), [NACH_60; 2], 1e-6);
    // Beide widersprechen sich
    let e = grund_ohne("widerspruch", |_, o| {
        bett2(o);
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "89857.9");
    });
    assert!(e.contains("Bezugszeitpunkt"), "{e}");
    // Series Time zu früh und kein Beleg
    let e = grund_ohne("frueh", |_, o| {
        setze(o, t::SERIES_TIME, VR::TM, "124500");
        o.remove_element(t::DECAY_FACTOR);
        o.remove_element(t::FRAME_REFERENCE_TIME);
    });
    assert!(e.contains("Bezugszeitpunkt"), "{e}");
    // Series Time vor der ersten Aufnahme, aber belegt: 2^(900/6586,2) und 2^(2100/6586,2), Bezug 12:45 = 45 min
    let frueh = eins("frueh_belegt", |k, o| {
        setze(o, t::SERIES_TIME, VR::TM, "124500");
        setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.2473" } else { "1.09934" });
        // 900 s mehr als im Grundfall
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, if k >= 3 { "2189857.9" } else { "989857.9" });
    });
    nah(frueh, [INJEKTION * 0.5f64.powf(2700.0 / 6586.2); 2], 1e-9);
}

#[test]
fn injektionszeit() {
    let dt = |o: &mut O, w: &str| isotop(o, |r| setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, w));
    let nur_zeit = |o: &mut O, w: &str| {
        isotop(o, |r| {
            r.remove_element(t::RADIOPHARMACEUTICAL_START_DATE_TIME);
            setze(r, t::RADIOPHARMACEUTICAL_START_TIME, VR::TM, w);
        })
    };
    nah(eins("nur_zeit", |_, o| nur_zeit(o, "120000.000")), [NACH_60; 2], 1e-9);
    // Injektion 23:30, Aufnahmen 0:30 und 0:50 am nächsten Tag
    let nacht = |k: u16, o: &mut O| {
        setze(o, t::SERIES_DATE, VR::DA, "20261230");
        setze(o, t::SERIES_TIME, VR::TM, "003000");
        setze(o, t::ACQUISITION_DATE, VR::DA, "20261230");
        setze(o, t::ACQUISITION_TIME, VR::TM, if k >= 3 { "005000" } else { "003000" });
    };
    nah(eins("nacht1", |k, o| { nacht(k, o); nur_zeit(o, "233000"); }), [NACH_60; 2], 1e-9);
    nah(
        eins("nacht2", |k, o| {
            nacht(k, o);
            isotop(o, |r| {
                setze(r, t::RADIOPHARMACEUTICAL_START_TIME, VR::TM, "233000");
                setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229233000.00");
            });
        }),
        [NACH_60; 2],
        1e-9,
    );
    // Dieselbe Injektion in Weltzeit, Datei in +0100
    let utc = |o: &mut O| {
        isotop(o, |r| {
            r.remove_element(t::RADIOPHARMACEUTICAL_START_TIME);
            setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229110000+0000");
        })
    };
    nah(eins("utc", |_, o| { utc(o); setze(o, t::TIMEZONE_OFFSET_FROM_UTC, VR::SH, "+0100"); }), [NACH_60; 2], 1e-9);
    assert!(grund_ohne("utc_unklar", |_, o| utc(o)).contains("Zeitzone"));
    nah(eins("zone_gleich", |_, o| dt(o, "20261229120000+0100")), [NACH_60; 2], 1e-9);
    assert!(grund_ohne("zwei_zeiten", |_, o| dt(o, "20261229121500")).contains("verschiedene"));
    assert!(grund_ohne("falscher_tag", |_, o| dt(o, "20261228120000")).contains("lang"));
    assert!(grund_ohne("danach", |_, o| dt(o, "20261230120000")).contains("nach der Aufnahme"));
    assert!(grund_ohne("nur_zeit_spaet", |_, o| nur_zeit(o, "143000")).contains("lang"), "24 h statt nach der Aufnahme");
    // Zr-89 (78,4 h): Ohne Datum ist der Tag nicht zu erraten
    let e = grund_ohne("zr89", |_, o| {
        nur_zeit(o, "120000");
        isotop(o, |r| setze(r, t::RADIONUCLIDE_HALF_LIFE, VR::DS, "282240"));
    });
    assert!(e.contains("Datum der Injektion"), "{e}");
}

#[test]
fn fehlende_und_unglaubwuerdige_angaben() {
    let ohne_isotop = |tag: Tag| move |_: u16, o: &mut O| isotop(o, |r| { r.remove_element(tag); });
    assert!(grund_ohne("dosis", ohne_isotop(t::RADIONUCLIDE_TOTAL_DOSE)).contains("Aktivität fehlt"));
    assert!(grund_ohne("hwz", ohne_isotop(t::RADIONUCLIDE_HALF_LIFE)).contains("Halbwertszeit fehlt"));
    assert!(grund_ohne("zeit", |_, o| isotop(o, |r| {
        r.remove_element(t::RADIOPHARMACEUTICAL_START_TIME);
        r.remove_element(t::RADIOPHARMACEUTICAL_START_DATE_TIME);
    })).contains("Injektionszeit fehlt"));
    assert!(grund_ohne("gewicht", |_, o| { o.remove_element(t::PATIENT_WEIGHT); }).contains("Körpergewicht fehlt"));
    assert!(grund_ohne("gewicht0", |_, o| setze(o, t::PATIENT_WEIGHT, VR::DS, "0")).contains("Körpergewicht fehlt"));
    assert!(grund_ohne("gramm", |_, o| setze(o, t::PATIENT_WEIGHT, VR::DS, "70000")).contains("unglaubwürdig"));
    assert!(grund_ohne("mbq", |_, o| isotop(o, |r| setze(r, t::RADIONUCLIDE_TOTAL_DOSE, VR::DS, "370"))).contains("unglaubwürdig"));
    assert!(grund_ohne("aufnahme", |_, o| { o.remove_element(t::ACQUISITION_DATE); }).contains("Aufnahmezeit"));
    assert!(grund_ohne("nac", |_, o| setze(o, t::CORRECTED_IMAGE, VR::CS, "DECY")).contains("schwächung"));
    assert!(grund_ohne("decy", |_, o| setze(o, t::CORRECTED_IMAGE, VR::CS, "ATTN")).contains("widersprechen"));
    assert!(grund_ohne("decy_none", |_, o| setze(o, t::DECAY_CORRECTION, VR::CS, "NONE")).contains("widersprechen"));
    assert!(grund_ohne("faktor", |_, o| setze(o, t::DECAY_FACTOR, VR::DS, "1.3")).contains("Bezugszeitpunkt"));
    assert!(grund_ohne("dauer", |_, o| { keine_korrektur(o); o.remove_element(t::ACTUAL_FRAME_DURATION); }).contains("Aufnahmedauer"));
    // Ein einzelnes Bild bleibt eins, auch wenn die Datei „1 Bild“ dazuschreibt
    nah(eins("ein_rahmen", |_, o| setze(o, t::NUMBER_OF_FRAMES, VR::IS, "1")), [NACH_60; 2], 1e-9);
    let e = grund_ohne("getriggert", |_, o| {
        keine_korrektur(o);
        setze(o, t::SERIES_TYPE, VR::CS, "GATED\\IMAGE");
    });
    assert!(e.contains("Getriggert"), "{e}");
    // 370 MBq in kBq
    assert!(grund_ohne("kbq", |_, o| isotop(o, |r| setze(r, t::RADIONUCLIDE_TOTAL_DOSE, VR::DS, "370000"))).contains("für das Gewicht"));
    assert!(grund_ohne("gml_ohne", |_, o| { setze(o, t::UNITS, VR::CS, "GML"); o.remove_element(t::RESCALE_SLOPE); }).contains("Umrechnung"));
    // Eine einzige schlechte Schicht: ganze Serie ohne SUV
    assert!(grund_ohne("eine", |k, o| if k == 4 { o.remove_element(t::PATIENT_WEIGHT); }).contains("Körpergewicht fehlt"));
    assert!(grund_ohne("wechsel", |k, o| if k == 4 { setze(o, t::PATIENT_WEIGHT, VR::DS, "71"); }).contains("wechseln"));
    // Keine PET-Serie
    assert!(serie("ct", &|_, o| setze(o, t::MODALITY, VR::CS, "CT")).suv().is_none());
}

#[test]
fn andere_einheiten() {
    nah(eins("gml", |_, o| setze(o, t::UNITS, VR::CS, "GML")), [1.0; 2], 1e-12);
    assert!(grund_ohne("lbm", |_, o| { setze(o, t::UNITS, VR::CS, "GML"); setze(o, t::SUV_TYPE, VR::CS, "LBM"); }).contains("LBM"));
    assert!(grund_ohne("cps", |_, o| setze(o, t::UNITS, VR::CS, "CPS")).contains("CPS"));
    let philips = |hersteller: &'static str, nr: u16, w: &'static str| {
        move |_: u16, o: &mut O| {
            setze(o, t::UNITS, VR::CS, "CNTS");
            // Zweiter Block, damit eine feste Nummer nicht genügt
            setze(o, Tag(0x7053, 0x0010), VR::LO, "FREMD");
            setze(o, Tag(0x7053, 0x0011), VR::LO, hersteller);
            setze(o, Tag(0x7053, 0x1000 | nr), VR::DS, "999");
            setze(o, Tag(0x7053, 0x1100 | nr), VR::DS, w);
        }
    };
    nah(eins("philips_suv", philips("Philips PET Private Group", 0x00, "0.004")), [250.0; 2], 1e-9);
    // Zählimpulse mal 2 sind Bq/ml, also genügt die Hälfte
    nah(eins("philips_bq", philips("Philips PET Private Group", 0x09, "2")), [NACH_60 / 2.0; 2], 1e-9);
    assert!(grund_ohne("philips_fremd", philips("ANDERE", 0x00, "0.004")).contains("Zählimpuls"));
    // Ohne Typangabe (implizite Kodierung) als Bytes
    let bytes = eins("philips_un", |_, o| {
        setze(o, t::UNITS, VR::CS, "CNTS");
        setze(o, Tag(0x7053, 0x0010), VR::LO, "Philips PET Private Group");
        o.put(DataElement::new(Tag(0x7053, 0x1000), VR::UN, PrimitiveValue::from(b"0.004 ".to_vec())));
    });
    nah(bytes, [250.0; 2], 1e-9);
}

#[test]
fn bezugszeitpunkt_nach_hersteller() {
    let firma = |o: &mut O, h: &str| setze(o, t::MANUFACTURER, VR::LO, h);
    // Philips schreibt als Zerfallsfaktor immer 1
    let philips = |k: u16, o: &mut O| {
        firma(o, "Philips Medical Systems");
        setze(o, t::DECAY_FACTOR, VR::DS, "1");
        let _ = k;
    };
    nah(eins("ph_betten", philips), [NACH_60; 2], 1e-9);
    // Bezug 12:45 = 45 min nach Injektion, eine Aufnahme um 13:00
    let nach_45 = INJEKTION * 0.5f64.powf(2700.0 / 6586.2);
    nah(
        eins("ph_frueh", |k, o| {
            philips(k, o);
            setze(o, t::SERIES_TIME, VR::TM, "124500");
            setze(o, t::ACQUISITION_TIME, VR::TM, "130000");
            setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "989857.9");
        }),
        [nach_45; 2],
        1e-9,
    );
    // Unbekannter Hersteller: Die Frame Reference Time belegt nur die Series Time, nicht den Bezug
    let e = grund_ohne("fremd", |_, o| {
        setze(o, t::SERIES_TIME, VR::TM, "124500");
        setze(o, t::ACQUISITION_TIME, VR::TM, "130000");
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "989857.9");
        o.remove_element(t::DECAY_FACTOR);
    });
    assert!(e.contains("Bezugszeitpunkt"), "{e}");
    // Lange Aufnahme (1200 s): Der Zerfallsfaktor 1,0645 enthält die Mittelung, Bezug ist 13:00. Ohne Mittelung gelesen
    // ergäbe er 12:50, und genau das steht hier als Series Time. Python: 1/Mittel = 1.0644742; Schwerpunkt 593,66 s
    let lang = |o: &mut O| {
        firma(o, "SIEMENS");
        setze(o, t::SERIES_TIME, VR::TM, "125006");
        setze(o, t::ACQUISITION_TIME, VR::TM, "130000");
        setze(o, t::ACTUAL_FRAME_DURATION, VR::IS, "1200000");
        setze(o, t::DECAY_FACTOR, VR::DS, "1.0644742");
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "593686");
    };
    nah(eins("lang", |_, o| lang(o)), [NACH_60; 2], 1e-4);
    // Ohne Frame Reference Time bleiben zwei Deutungen, die beide zu genannten Zeiten passen
    assert!(grund_ohne("lang_unklar", |_, o| { lang(o); o.remove_element(t::FRAME_REFERENCE_TIME); }).contains("Bezugszeitpunkt"));
    // GE zählt die Frame Reference Time bis zum Beginn der Aufnahme, beim ersten Bett also 0
    nah(
        eins("ge_abstand", |k, o| {
            firma(o, "GE MEDICAL SYSTEMS");
            setze(o, t::FRAME_REFERENCE_TIME, VR::DS, if k >= 3 { "1200000" } else { "0" });
        }),
        [NACH_60; 2],
        1e-9,
    );
    // GE, ein Bett: Faktor 1 und Abstand 0 heißen „bezogen auf den Beginn“, auch wenn die Series Time geändert ist
    nah(
        eins("ge_ein_bett", |_, o| {
            firma(o, "GE MEDICAL SYSTEMS");
            setze(o, t::SERIES_TIME, VR::TM, "133000");
            setze(o, t::ACQUISITION_TIME, VR::TM, "130000");
            setze(o, t::ACTUAL_FRAME_DURATION, VR::IS, "1200000");
            setze(o, t::DECAY_FACTOR, VR::DS, "1");
            setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "0");
        }),
        [NACH_60; 2],
        1e-9,
    );
    // Abstand bis zum Beginn gezählt, aber nicht als GE erkennbar: Der Bezug läge sonst 594 s nach der Aufnahme (+6 %)
    let ab_beginn = |k: u16, o: &mut O| {
        setze(o, t::ACTUAL_FRAME_DURATION, VR::IS, "1200000");
        setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.1346121" } else { "1" });
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, if k >= 3 { "1200000" } else { "0" });
    };
    nah(eins("beginn_fremd", ab_beginn), [NACH_60; 2], 1e-6);
    grund_ohne("beginn_siemens", |k, o| {
        ab_beginn(k, o);
        firma(o, "SIEMENS");
    });
    // Getriggert: 150 s je Fenster, aber Faktor und Abstand über die ganzen 1200 s. Beide ergäben gemeinsam 12:51
    grund_ohne("getriggert_start", |_, o| {
        setze(o, t::SERIES_TYPE, VR::CS, "GATED\\IMAGE");
        setze(o, t::ACQUISITION_TIME, VR::TM, "130000");
        setze(o, t::ACTUAL_FRAME_DURATION, VR::IS, "150000");
        setze(o, t::DECAY_FACTOR, VR::DS, "1.0644742");
        setze(o, t::FRAME_REFERENCE_TIME, VR::DS, "593686");
    });
    // O-15 (122,24 s): Schon 60 s Unterschied sind 29 %, ohne Beleg also kein SUV
    let e = grund_ohne("o15", |_, o| {
        setze(o, t::SERIES_TIME, VR::TM, "125900");
        setze(o, t::ACQUISITION_TIME, VR::TM, "130000");
        o.remove_element(t::DECAY_FACTOR);
        o.remove_element(t::FRAME_REFERENCE_TIME);
        isotop(o, |r| {
            setze(r, t::RADIONUCLIDE_HALF_LIFE, VR::DS, "122.24");
            r.remove_element(t::RADIOPHARMACEUTICAL_START_TIME);
            setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229125800");
        });
    });
    assert!(e.contains("Bezugszeitpunkt"), "{e}");
}

mod eigene {
    //! Eigene Angaben. Prüfwerte aus einer Nachbildung in Python: gezählte Positronen als Summe kleiner Zeitschritte,
    //! dann die Korrektur, die das Gerät mit dem falschen Nuklid gemacht hätte.
    use super::*;
    use temnora::eigene::{Eigene, NUKLIDE, Nuklid};

    const TAG_0: f64 = 1_798_502_400.0;

    fn nuklid(n: &str) -> Option<&'static Nuklid> {
        NUKLIDE.iter().find(|x| x.name == n)
    }
    fn mit(name: &str, e: Eigene, f: impl Fn(u16, &mut O)) -> Result<[f64; 2], String> {
        let mut s = serie(name, &f);
        s.eigene = e;
        s.suv().unwrap().map(|x| [1.0 / x[0], 1.0 / x[3]])
    }

    #[test]
    fn gewicht_dosis_und_zeit() {
        let e = |gewicht, dosis, injektion| Eigene { gewicht, dosis, injektion, ..Eigene::default() };
        // 80 statt 70 kg
        nah(mit("e80", e(Some(80.0), None, None), |_, _| {}).unwrap(), [3166.42725302051; 2], 1e-9);
        nah(mit("e_ohne", e(Some(70.0), None, None), |k, o| if k == 4 { o.remove_element(t::PATIENT_WEIGHT); }).unwrap(), [NACH_60; 2], 1e-9);
        nah(mit("e_dosis", e(None, Some(185e6), None), |_, _| {}).unwrap(), [NACH_60 / 2.0; 2], 1e-9);
        // Injektion 11:30, also 90 min vor dem Bezug
        nah(mit("e_zeit", e(None, None, Some(TAG_0 + 41400.0)), |_, _| {}).unwrap(), [2994.265805050308; 2], 1e-9);
        // Datei nennt die Injektion um 23:30 am Tag der Aufnahme um 0:30; richtig ist der Vortag
        let nacht = |k: u16, o: &mut O| {
            setze(o, t::SERIES_TIME, VR::TM, "003000");
            setze(o, t::ACQUISITION_TIME, VR::TM, if k >= 3 { "005000" } else { "003000" });
            isotop(o, |r| {
                setze(r, t::RADIOPHARMACEUTICAL_START_TIME, VR::TM, "233000");
                setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229233000");
            });
        };
        assert!(mit("vortag_falsch", Eigene::default(), nacht).unwrap_err().contains("nach der Aufnahme"));
        nah(mit("vortag", e(None, None, Some(TAG_0 - 1800.0)), nacht).unwrap(), [NACH_60; 2], 1e-9);
        // 20 MBq Rest, gemessen um 12:10
        let rest = Eigene { rest: Some((20e6, 43800.0)), ..Eigene::default() };
        nah(mit("e_rest", rest, |_, _| {}).unwrap(), [3410.4144408446377; 2], 1e-9);
        assert!(mit("e_rest_zu_viel", Eigene { rest: Some((400e6, 43800.0)), ..Eigene::default() }, |_, _| {}).is_err());
        // Größe allein ändert nichts
        nah(mit("e_groesse", Eigene { groesse: Some(180.0), ..Eigene::default() }, |_, _| {}).unwrap(), [NACH_60; 2], 1e-9);
        // Unglaubwürdiges bleibt gesperrt
        for (e, wort) in [
            (e(None, None, Some(TAG_0 + 50400.0)), "nach der Aufnahme"),
            (e(None, None, Some(TAG_0 - 86400.0)), "lang"),
            (e(None, Some(1e6), None), "für das Gewicht"),
            (e(Some(0.0), None, None), "unglaubwürdig"),
        ] {
            let r = mit("e_unsinn", e, |_, _| {}).unwrap_err();
            assert!(r.contains(wort), "{r}");
        }
        // Philips mit fertigem Faktor (0,004) und Umrechnung in Bq/ml (2): Eigene Werte rechnen über die Bq/ml neu
        let philips = |faktor: bool, umrechnung: bool| {
            move |_: u16, o: &mut O| {
                setze(o, t::UNITS, VR::CS, "CNTS");
                setze(o, Tag(0x7053, 0x0010), VR::LO, "Philips PET Private Group");
                if faktor {
                    setze(o, Tag(0x7053, 0x1000), VR::DS, "0.004");
                }
                if umrechnung {
                    setze(o, Tag(0x7053, 0x1009), VR::DS, "2");
                }
            }
        };
        // Der fertige Faktor (0,004) passt nicht zur eigenen Rechnung (2 / 3618,8): ablehnen
        assert!(mit("ph_uneinig", e(Some(80.0), None, None), philips(true, true)).unwrap_err().contains("passt nicht"));
        let passend = |k: u16, o: &mut O| {
            philips(true, true)(k, o);
            setze(o, Tag(0x7053, 0x1000), VR::DS, &format!("{:.10}", 2.0 / NACH_60));
        };
        nah(mit("ph_datei", Eigene::default(), philips(true, true)).unwrap(), [250.0; 2], 1e-9);
        nah(mit("ph_80", e(Some(80.0), None, None), passend).unwrap(), [3166.42725302051 / 2.0; 2], 1e-9);
        assert!(mit("ph_nur_faktor", e(Some(80.0), None, None), philips(true, false)).unwrap_err().contains("fertige SUV"));
        // Fertige SUV in der Datei lassen sich nicht nachrechnen
        assert!(mit("e_gml", e(Some(80.0), None, None), |_, o| setze(o, t::UNITS, VR::CS, "GML")).unwrap_err().contains("fertige SUV"));
    }

    #[test]
    fn injektion_bei_bezug_auf_die_gabe() {
        // Bei ADMIN hat das Gerät auf 12:00 korrigiert. War die Injektion schon um 11:00, sind die Werte nicht 5285,7
        let admin = |k: u16, o: &mut O| {
            setze(o, t::DECAY_CORRECTION, VR::CS, "ADMIN");
            setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.6572560" } else { "1.4606367" });
        };
        let elf = Eigene { injektion: Some(TAG_0 + 39600.0), ..Eigene::default() };
        nah(mit("admin_elf", elf, admin).unwrap(), [NACH_60; 2], 1e-9);
        // Cu-64 mit Uhrzeit ohne Datum: Tag vom Benutzer. 2^(3600/45700) und 2^(4800/45700)
        let cu = |k: u16, o: &mut O| {
            admin(k, o);
            setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.0755201" } else { "1.0561201" });
            isotop(o, |r| {
                r.remove_element(t::RADIOPHARMACEUTICAL_START_DATE_TIME);
                setze(r, t::RADIONUCLIDE_HALF_LIFE, VR::DS, "45700");
            });
        };
        nah(mit("cu", Eigene { injektion: Some(TAG_0 + 43200.0), ..Eigene::default() }, cu).unwrap(), [INJEKTION; 2], 1e-9);
        // Eine Stunde früher gespritzt, als das Gerät annahm
        nah(mit("cu_frueher", Eigene { injektion: Some(TAG_0 + 39600.0), ..Eigene::default() }, cu).unwrap(), [5004.839577813864; 2], 2e-3);
    }

    #[test]
    fn falsches_nuklid() {
        // F-18 gespritzt, Ga-68 am Gerät gewählt
        let ga = |faktor: bool, anteil: bool| {
            move |k: u16, o: &mut O| {
                setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.24566178" } else { "1.01540665" });
                // Schwerpunkt von 180 s bei 67,83 min: 89,77 s
                setze(o, t::FRAME_REFERENCE_TIME, VR::DS, if k >= 3 { "1289770" } else { "89770" });
                if !faktor {
                    o.remove_element(t::DECAY_FACTOR);
                }
                isotop(o, |r| {
                    setze(r, t::RADIONUCLIDE_HALF_LIFE, VR::DS, "4069.8");
                    if anteil {
                        setze(r, t::RADIONUCLIDE_POSITRON_FRACTION, VR::DS, "0.8888");
                    }
                });
            }
        };
        let f18 = Eigene { nuklid: nuklid("F-18"), ..Eigene::default() };
        let soll = [3966.2446217444854, 4288.19207194894];
        nah(mit("f18_ga68", f18, ga(true, true)).unwrap(), soll, 1e-7);
        // Ohne eigene Angabe rechnet Temnora mit Ga-68 weiter, beide Betten gleich
        let falsch = mit("nur_ga68", Eigene::default(), ga(true, true)).unwrap();
        assert!((falsch[0] / falsch[1] - 1.0).abs() < 1e-9 && (falsch[0] / soll[0] - 1.0).abs() > 0.2);
        assert!(mit("ga_ohne_anteil", f18, ga(true, false)).unwrap_err().contains("Positronenanteil"));
        // Ohne Zerfallsfaktor ist die Korrektur bei 180 s Ga-68 (1,5 %) nicht genau genug bekannt
        let siemens = |k: u16, o: &mut O| {
            ga(false, true)(k, o);
            setze(o, t::MANUFACTURER, VR::LO, "SIEMENS");
        };
        assert!(mit("ga_ohne_faktor", f18, siemens).unwrap_err().contains("herausrechnen"));
        // Ohne Zerfallskorrektur des Geräts nur Anteil und Zerfall
        let keine = |k: u16, o: &mut O| {
            ga(true, true)(k, o);
            keine_korrektur(o);
        };
        nah(mit("ga_none", f18, keine).unwrap(), [3906.0652409373074, 3442.5011325160813], 1e-7);
        // Dasselbe Nuklid ändert nichts, auch wenn die Tabelle leicht abweicht (6584 statt 6586,2 s)
        nah(mit("f18_f18", f18, |_, _| {}).unwrap(), [NACH_60; 2], 1e-12);
        // Halbwertszeit fehlt: Der Zerfallsfaktor über zwei Betten belegt F-18, aber nicht Ga-68
        let ohne = |_: u16, o: &mut O| isotop(o, |r| { r.remove_element(t::RADIONUCLIDE_HALF_LIFE); });
        nah(mit("hwz_f18", f18, ohne).unwrap(), [NACH_60; 2], 1e-3);
        let g = Eigene { nuklid: nuklid("Ga-68"), ..Eigene::default() };
        assert!(mit("hwz_ga68", g, ohne).unwrap_err().contains("nachweisbar"));
    }

    #[test]
    fn nicht_nachweisbares() {
        let mit_nuklid = |n| Eigene { nuklid: nuklid(n), ..Eigene::default() };
        // Nur eine Uhrzeit: Für F-18 heißt das „heute“, für Zr-89 nicht
        let nur_uhrzeit = |_: u16, o: &mut O| {
            keine_korrektur(o);
            isotop(o, |r| {
                r.remove_element(t::RADIOPHARMACEUTICAL_START_DATE_TIME);
                setze(r, t::RADIONUCLIDE_POSITRON_FRACTION, VR::DS, "0.9686");
            });
        };
        assert!(mit("zr_uhrzeit", mit_nuklid("Zr-89"), nur_uhrzeit).unwrap_err().contains("Datum der Injektion"));
        let anteil = |a: &'static str, art: &'static str| move |_: u16, o: &mut O| {
            keine_korrektur(o);
            setze(o, t::SERIES_TYPE, VR::CS, art);
            isotop(o, |r| setze(r, t::RADIONUCLIDE_POSITRON_FRACTION, VR::DS, a));
        };
        assert!(mit("anteil_gut", mit_nuklid("Ga-68"), anteil("0.967", "WHOLE BODY\\IMAGE")).is_ok());
        assert!(mit("anteil_1", mit_nuklid("Ga-68"), anteil("1", "WHOLE BODY\\IMAGE")).unwrap_err().contains("Positronenanteil"));
        // Halbwertszeit fehlt, Betten im Abstand von 5 min: F-18 und Ga-68 nicht sicher zu trennen
        let fuenf = |a: Option<&'static str>, minuten: u32| move |k: u16, o: &mut O| {
            let spaet = k >= 3;
            setze(o, t::ACQUISITION_TIME, VR::TM, &if spaet { format!("13{minuten:02}00") } else { "130000".into() });
            let f = 2f64.powf(if spaet { minuten as f64 * 60.0 } else { 0.0 } / 6586.2);
            setze(o, t::DECAY_FACTOR, VR::DS, &format!("{f:.6}"));
            o.remove_element(t::FRAME_REFERENCE_TIME);
            isotop(o, |r| {
                r.remove_element(t::RADIONUCLIDE_HALF_LIFE);
                if let Some(a) = a {
                    setze(r, t::RADIONUCLIDE_POSITRON_FRACTION, VR::DS, a);
                }
            });
        };
        assert!(mit("betten_5", mit_nuklid("Ga-68"), fuenf(None, 5)).is_err());
        assert!(mit("betten_5_f", mit_nuklid("F-18"), fuenf(None, 5)).is_err());
        assert!(mit("betten_30", mit_nuklid("F-18"), fuenf(None, 30)).is_ok());
        assert!(mit("betten_30_a", mit_nuklid("F-18"), fuenf(Some("0.8888"), 30)).unwrap_err().contains("Positronenanteil"));
        // Getriggert mit anderem Nuklid
        let gated = |k: u16, o: &mut O| {
            setze(o, t::SERIES_TYPE, VR::CS, "GATED\\IMAGE");
            setze(o, t::DECAY_CORRECTION, VR::CS, "ADMIN");
            setze(o, t::DECAY_FACTOR, VR::DS, if k >= 3 { "1.6572560" } else { "1.4606367" });
            isotop(o, |r| setze(r, t::RADIONUCLIDE_POSITRON_FRACTION, VR::DS, "0.9686"));
        };
        assert!(mit("gated_ga", mit_nuklid("Ga-68"), gated).unwrap_err().contains("Getriggerte"));
        // Gerät: F-18, auf die Gabe um 12:00 korrigiert, Datum fehlt. Wirklich Zr-89 am Vortag um 12:00. Das eigene Datum
        // gilt nur für die Injektion, nicht für die Korrektur des Geräts
        let admin_uhr = |_: u16, o: &mut O| {
            setze(o, t::DECAY_CORRECTION, VR::CS, "ADMIN");
            setze(o, t::DECAY_FACTOR, VR::DS, "1");
            setze(o, t::MANUFACTURER, VR::LO, "Philips");
            isotop(o, |r| {
                r.remove_element(t::RADIOPHARMACEUTICAL_START_DATE_TIME);
                setze(r, t::RADIONUCLIDE_POSITRON_FRACTION, VR::DS, "0.9686");
            });
        };
        let zr = |injektion| Eigene { injektion, ..mit_nuklid("Zr-89") };
        nah(mit("zr_vortag", zr(Some(TAG_0 - 43200.0)), admin_uhr).unwrap(), [1470.5512354018717, 1663.5965258778047], 1e-6);
        assert!(mit("zr_ohne_tag", zr(None), admin_uhr).unwrap_err().contains("Datum der Injektion"));
        // Wechselnde Uhrzeit: Mit nur einem neuen Datum bleibt offen, welche gilt
        let s = serie("uhr_wechselt", &|k, o| if k >= 3 {
            isotop(o, |r| {
                setze(r, t::RADIOPHARMACEUTICAL_START_TIME, VR::TM, "121500");
                setze(r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229121500");
            });
        });
        assert_eq!(s.dateiwerte().unwrap().injektion, (Some(TAG_0), None));
    }
}

#[test]
fn pet_mit_suv_geht_vor() {
    // Gleich bis auf das fehlende Gewicht: ohne SUV kommt nach hinten, auch wenn die Serie zuerst steht
    let ohne = serie("wahl-ohne", &|_, o| {
        o.remove_element(t::PATIENT_WEIGHT);
    });
    let s = vec![ohne, serie("wahl-mit", &|_, _| {})];
    assert_eq!(temnora::anordnung::passende(&s, 0, temnora::anordnung::Rolle::Pet), [1, 0]);
}
