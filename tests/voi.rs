//! Messen in der Kugel. Prüfwerte stammen aus Kugelformel, direkter Aufzählung und Integral (Python), nicht aus Temnora.
use dicom_core::{DataElement, PrimitiveValue, VR};
use dicom_dictionary_std::tags as t;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use temnora::modell::lies_pfade;
use temnora::testdaten::{Raster, pet_ohne_korrektur};
use temnora::voi::{Abgrenzung::*, Kugel, Messung, messe};
use temnora::volumen::{Gitter, Volumen};

type V3 = [f64; 3];

/// Volumen um den Nullpunkt mit Werten nach Ort, je Schicht mit eigenem SUV-Faktor gespeichert
fn volumen(schritt: V3, halb: f64, suv: bool, f: impl Fn(V3) -> f64) -> Volumen {
    let masse = schritt.map(|s| 2 * (halb / s).ceil() as usize + 1);
    let ort: V3 = std::array::from_fn(|a| -((masse[a] / 2) as f64) * schritt[a]);
    let gitter = Gitter { ort, achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], schritt };
    let faktor = |k: usize| if suv { 0.5 + 0.25 * (k % 4) as f64 } else { 1.0 };
    let mut werte = Vec::new();
    for k in 0..masse[2] {
        for j in 0..masse[1] {
            for i in 0..masse[0] {
                werte.push((f(gitter.ort([i as f64, j as f64, k as f64])) / faktor(k)) as f32);
            }
        }
    }
    Volumen {
        masse,
        werte,
        einheit: "Bq/ml".into(),
        gitter,
        bezug: String::new(),
        bilder: (0..masse[2]).collect(),
        suv: suv.then(|| Ok((0..masse[2]).map(faktor).collect())),
        hinweise: Vec::new(),
        tier: false, fassungen: Default::default(),
        koerper: None
    }
}

fn abstand(a: V3, b: V3) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}
fn kugel(mitte: V3, radius: f64) -> Kugel {
    Kugel { mitte, radius }
}
#[track_caller]
fn nah(a: f64, b: f64, anteil: f64) {
    assert!((a - b).abs() <= anteil * b.abs(), "{a} statt {b}");
}

#[test]
fn kugelvolumen() {
    // Halbmesser, Bildpunkte, Mitte, Anzahl laut Aufzählung, 4/3·π·r³ in ml
    for (r, s, c, n, ml) in [
        (15.0, [4.0, 4.0, 3.0], [1.0, 0.7, 0.4], 293, 14.1372),
        (25.0, [4.0, 4.0, 3.0], [1.0, 0.7, 0.4], 1364, 65.4498),
        (15.0, [1.5, 2.5, 5.0], [0.3, 0.9, 1.1], 759, 14.1372),
        (25.0, [1.5, 2.5, 5.0], [0.3, 0.9, 1.1], 3487, 65.4498),
    ] {
        let m = messe(&volumen(s, 40.0, true, |_| 2.0), kugel(c, r), Alles).unwrap();
        assert_eq!(m.punkte, n);
        nah(m.ml, ml, 0.01);
        nah(m.mittel, 2.0, 1e-6);
        nah(m.tlg.unwrap(), 2.0 * m.ml, 1e-6);
        nah(m.peak.unwrap().wert, 2.0, 1e-6);
        assert!(!m.abgeschnitten && m.ohne_wert == 0);
    }
}

/// Läsion mit SUV 10 und 15 mm Halbmesser um (1; 0,7; 0,4), Umgebung 1, sehr heißer Nachbar bei x = 50
fn laesion(p: V3) -> f64 {
    if abstand(p, [50.0, 0.0, 0.0]) <= 12.0 {
        100.0
    } else if abstand(p, [1.0, 0.7, 0.4]) <= 15.0 {
        10.0
    } else {
        1.0
    }
}

#[test]
fn isokontur_und_schwelle() {
    let v = volumen([4.0, 4.0, 3.0], 70.0, true, laesion);
    let k = kugel([1.0, 0.7, 0.4], 30.0);
    for art in [Anteil(0.41), Suv(4.0)] {
        let m = messe(&v, k, art).unwrap();
        assert_eq!(m.punkte, 293, "{art:?}: nur die Läsion, nicht der Nachbar");
        nah(m.ml, 14.1372, 0.01);
        assert!((m.max - 10.0).abs() < 1e-5 && (m.min - 10.0).abs() < 1e-5 && (m.mittel - 10.0).abs() < 1e-5);
        nah(m.tlg.unwrap(), 141.372, 0.01);
        nah(m.peak.unwrap().wert, 10.0, 1e-6);
    }
    // Alles: dieselbe Läsion plus Umgebung mit SUV 1
    let m = messe(&v, k, Alles).unwrap();
    nah(m.mittel, (293.0 * 10.0 + (m.punkte - 293) as f64) / m.punkte as f64, 1e-6);
    // Unter 10 % vom Maximum zählt die Umgebung mit, knapp darüber nicht
    assert_eq!(messe(&v, k, Anteil(0.0999)).unwrap().punkte, m.punkte);
    assert_eq!(messe(&v, k, Anteil(0.1001)).unwrap().punkte, 293);
    assert_eq!(messe(&v, k, Anteil(1.0)).unwrap().max, m.max);
    assert!(messe(&v, k, Suv(11.0)).unwrap_err().contains("Schwelle"));
    // Größere Kugel erreicht den Nachbarn: Das Maximum und damit die 41 % beziehen sich dann auf ihn
    nah(messe(&v, kugel([1.0, 0.7, 0.4], 50.0), Anteil(0.41)).unwrap().min, 100.0, 1e-6);
}

#[test]
fn peak_liegt_nicht_am_maximum() {
    // Ein einzelner Punkt mit 30 (Rauschen) und eine Fläche mit 20 um x = -20
    let f = |p: V3| if p == [20.0, 0.0, 0.0] { 30.0 } else if abstand(p, [-20.0, 0.0, 0.0]) <= 12.0 { 20.0 } else { 1.0 };
    let m = messe(&volumen([4.0; 3], 60.0, true, f), kugel([0.0; 3], 40.0), Alles).unwrap();
    assert!((m.max - 30.0).abs() < 1e-5 && m.max_ort == [20.0, 0.0, 0.0]);
    let p = m.peak.unwrap();
    // Um das Maximum: ein Punkt von 64 mm³ in 1000 mm³, also nur 1 + 29 · 0,064 = 2,86
    nah(p.wert, 20.0, 1e-6);
    assert!(abstand(p.ort, [-20.0, 0.0, 0.0]) <= 8.0 && !p.am_rand);
    // Isokontur nur um den Rauschpunkt: SUVpeak gehört zu ihm, nicht zur Fläche. Etwa 1 + 29 · 0,064 = 2,86
    let m = messe(&volumen([4.0; 3], 60.0, true, f), kugel([0.0; 3], 40.0), Anteil(0.9)).unwrap();
    let p = m.peak.unwrap();
    assert!(m.punkte == 1 && p.wert < 2.9 && abstand(p.ort, [20.0, 0.0, 0.0]) <= 4.0, "{p:?}");

    // Gaußförmige Läsion, 10 in der Mitte, Sigma 8 mm: Mittel über 1 cm³ laut Integral 8,37557
    for s in [[2.0; 3], [1.5, 1.5, 3.0]] {
        let g = volumen(s, 30.0, true, |p| 10.0 * (-abstand(p, [0.0; 3]).powi(2) / 128.0).exp());
        let p = messe(&g, kugel([3.0, 1.0, 0.0], 20.0), Alles).unwrap().peak.unwrap();
        nah(p.wert, 8.375568894687419, 0.01);
        assert!(abstand(p.ort, [0.0; 3]) < 1.0);
        // Heißer außerhalb: Hinweis, dass die Kugel zu knapp sitzt
        assert!(messe(&g, kugel([12.0, 0.0, 0.0], 12.0), Alles).unwrap().peak.unwrap().am_rand);
    }
}

#[test]
fn peak_zwischen_groben_punkten() {
    // Gaußförmiger Herd (Sigma 6 mm, Spitze 10) genau zwischen den Punkten, 4×4×5 mm. Nur um Bildpunktmitten gesucht kämen
    // 5,96 heraus; laut unabhängiger Prüfung mit frei liegender Kugel sind es 6,94
    let m = [2.0, 2.0, 2.5];
    let g = volumen([4.0, 4.0, 5.0], 40.0, true, |p| 10.0 * (-abstand(p, m).powi(2) / 72.0).exp());
    let p = messe(&g, kugel([0.0; 3], 25.0), Alles).unwrap().peak.unwrap();
    nah(p.wert, 6.94, 0.01);
    assert!(abstand(p.ort, m) < 1.0 && !p.am_rand);
}

#[test]
fn getrennte_gebiete_und_rundung() {
    let f = |p: V3| if abstand(p, [-16.0, 0.0, 0.0]) <= 8.0 { 10.0 } else if abstand(p, [16.0, 0.0, 0.0]) <= 8.0 { 8.0 } else { 0.5 };
    let v = volumen([4.0; 3], 40.0, true, f);
    // Je 33 Punkte im Abstand bis zwei Punkte (von Hand gezählt: 1 + 6 + 12 + 8 + 6)
    let m = messe(&v, kugel([0.0; 3], 30.0), Anteil(0.41)).unwrap();
    assert_eq!((m.punkte, m.gebiete), (66, 2));
    assert_eq!(messe(&v, kugel([-16.0, 0.0, 0.0], 14.0), Anteil(0.41)).unwrap().gebiete, 1);
    // Punkte genau auf dem Kugelrand, Gitter gedreht und verschoben: immer dieselben 33
    for i in 0..200 {
        let (s, c) = (i as f64 * 0.7).sin_cos();
        let mut v = volumen([4.0; 3], 20.0, false, |_| 1.0);
        v.gitter.achsen = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
        v.gitter.ort = [i as f64 * 1.37 - 100.0, 33.3, -712.9];
        let mitte = v.gitter.ort([5.0, 5.0, 5.0]);
        assert_eq!(messe(&v, kugel(mitte, 8.0), Alles).unwrap().punkte, 33);
    }
}

#[test]
fn nichts_ausserhalb_zaehlt() {
    // Außerhalb der Kugel steht überall ein riesiger Wert
    let f = |p: V3| if abstand(p, [0.0; 3]) <= 20.0 { 3.0 } else { 1e6 };
    let v = volumen([2.0; 3], 40.0, true, f);
    for art in [Alles, Anteil(0.41), Suv(2.0)] {
        let m = messe(&v, kugel([0.0; 3], 18.0), art).unwrap();
        nah(m.max, 3.0, 1e-6);
        nah(m.mittel, 3.0, 1e-6);
        nah(m.peak.unwrap().wert, 3.0, 1e-6);
    }
    // Heiß unmittelbar hinter dem Kugelrand, auch bei groben Punkten
    for (s, r) in [([4.0; 3], 6.3), ([5.3, 5.3, 5.0], 12.0), ([2.0, 2.0, 3.0], 12.0), ([4.0, 4.0, 3.0], 16.0)] {
        let v = volumen(s, 40.0, true, |p| if abstand(p, [0.0; 3]) <= r { 5.0 } else { 50.0 });
        let m = messe(&v, kugel([0.0; 3], r), Alles).unwrap();
        nah(m.max, 5.0, 1e-6);
        match m.peak {
            Ok(p) => nah(p.wert, 5.0, 1e-6),
            Err(e) => assert!(r < 13.0 && e.contains("wenig Platz"), "{s:?}: {e}"),
        }
    }
}

#[test]
fn ohne_suv_und_grenzfaelle() {
    let v = volumen([4.0, 4.0, 3.0], 40.0, false, |_| 500.0);
    let m = messe(&v, kugel([0.0; 3], 20.0), Anteil(0.41)).unwrap();
    assert_eq!((m.suv, m.max, m.tlg, m.peak), (false, 500.0, None, Err("Kein SUV".into())));
    assert!(messe(&v, kugel([0.0; 3], 20.0), Suv(4.0)).is_err());
    assert!(messe(&v, kugel([0.0; 3], 0.0), Alles).is_err());
    assert!(messe(&v, kugel([f64::NAN, 0.0, 0.0], 5.0), Alles).is_err());
    assert!(messe(&v, kugel([500.0, 0.0, 0.0], 5.0), Alles).unwrap_err().contains("kein Messwert"));
    for a in [0.0, 1.5, f64::NAN] {
        assert!(messe(&v, kugel([0.0; 3], 20.0), Anteil(a)).is_err());
    }
    assert!(messe(&volumen([4.0; 3], 40.0, true, |_| -1.0), kugel([0.0; 3], 20.0), Anteil(0.41)).unwrap_err().contains("positives"));
    // Zu klein für 1 cm³, und am Rand des Volumens
    let v = volumen([4.0; 3], 40.0, true, |_| 5.0);
    assert!(messe(&v, kugel([0.0; 3], 6.0), Alles).unwrap().peak.unwrap_err().contains("wenig Platz"));
    // Schicht dicker als die 1-cm³-Kugel
    let grob = volumen([4.0, 4.0, 15.0], 60.0, true, |_| 5.0);
    assert!(messe(&grob, kugel([0.0; 3], 40.0), Alles).unwrap().peak.unwrap_err().contains("zu grob"));
    for a in 0..3 {
        for seite in [-38.0, 38.0] {
            let mut mitte = [0.0; 3];
            mitte[a] = seite;
            let m = messe(&v, kugel(mitte, 10.0), Alles).unwrap();
            assert!(m.abgeschnitten);
            nah(m.mittel, 5.0, 1e-6);
        }
    }
    // Sehr feine Schichten: abgelehnt statt über das Polster hinaus gegriffen
    let fein = volumen([4.0, 4.0, 0.05], 12.0, true, |_| 5.0);
    let m = messe(&fein, kugel([0.0; 3], 10.0), Alles).unwrap();
    assert!(m.peak.unwrap_err().contains("zu fein"));
    // Gleichmäßiges Gewebe mit 10 % Rauschen: kein Hinweis auf Heißeres am Rand
    let hinweise = (0..12)
        .filter(|i| {
            let rauschen = |p: V3| 2.0 + 0.35 * ((p[0] * 12.9898 + p[1] * 78.233 + p[2] * 37.719 + *i as f64).sin() * 43758.5453).fract();
            let m = messe(&volumen([4.0, 4.0, 3.0], 24.0, true, rauschen), kugel([0.0; 3], 20.0), Alles).unwrap();
            m.peak.unwrap().am_rand
        })
        .count();
    assert!(hinweise <= 2, "{hinweise} von 12");
    // Anteil vom Maximum bei HU: Der Nullpunkt ist willkürlich
    let mut ct = volumen([4.0; 3], 40.0, false, |_| 50.0);
    for e in ["HU", "HU_MOD"] {
        ct.einheit = e.into();
        assert!(messe(&ct, kugel([0.0; 3], 20.0), Anteil(0.41)).unwrap_err().contains("HU"));
    }
}

#[test]
fn fuellwerte_zaehlen_nicht() {
    let v = volumen([4.0; 3], 40.0, true, |p| if p[0] > 0.0 { f64::NAN } else { 5.0 });
    let m = messe(&v, kugel([0.0; 3], 20.0), Alles).unwrap();
    nah(m.mittel, 5.0, 1e-6);
    nah(m.min, 5.0, 1e-6);
    let p = m.peak.unwrap();
    nah(p.wert, 5.0, 1e-6);
    // Die 1-cm³-Kugel endet vor den Füllwerten: Punkte mit Wert reichen bis x = 2
    assert!(m.ohne_wert > 0 && p.ort[0] <= 2.0 - 6.0 && !p.am_rand);
    // Herd bei x = 16, ab x = 20 fehlen Werte: Der gefundene Wert ist zu niedrig, und das steht dabei
    let herd = |p: V3| if p[0] >= 20.0 { f64::NAN } else { 1.0 + 9.0 * (-abstand(p, [16.0, 0.0, 0.0]).powi(2) / 128.0).exp() };
    let m = messe(&volumen([4.0; 3], 40.0, true, herd), kugel([8.0, 0.0, 0.0], 20.0), Alles).unwrap();
    assert!(m.peak.unwrap().am_rand);
}

#[test]
fn zwei_betten_ohne_zerfallskorrektur() {
    // Bett 1 nach 60 min, Bett 2 nach 80 min, je 180 s. SUV 1 entspricht dann laut Python 3584,713 und 3159,417 Bq/ml.
    // Zusätzlich hat jede Schicht einen eigenen Rescale-Faktor und die Schichten laufen fußwärts.
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("voi-betten");
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    let r = Raster {
        serie: 9,
        modalitaet: "PT",
        masse: [21, 21, 20],
        ort: [-40.0, -40.0, 30.0],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        schritt: [4.0, 4.0, 3.0],
    };
    // Grenze bei z = 1,5: die ersten zehn Schichten (z = 30 bis 3) gehören zu Bett 1
    let eins = |p: V3| if p[2] > 1.5 { 3584.713075720293 } else { 3159.4173050228164 };
    let lade = |stoere: bool| {
        r.schreibe(&p, |k| 0.2 + 0.01 * k as f64, eins, |k, o| {
            pet_ohne_korrektur(o, if k < 10 { 60 } else { 80 });
            if stoere && k == 3 {
                o.put(DataElement::new(t::PATIENT_WEIGHT, VR::DS, PrimitiveValue::Empty));
            }
        })
        .unwrap();
        let (s, _) = lies_pfade(std::slice::from_ref(&p), &AtomicBool::new(false), |_, _| {});
        Volumen::lade(&s[0], &AtomicBool::new(false), |_, _| {}).unwrap()
    };
    let miss = |v: &Volumen| -> Messung { messe(v, kugel([0.0, 0.0, 1.5], 20.0), Alles).unwrap() };
    let m = miss(&lade(false));
    assert!(m.suv && !m.abgeschnitten);
    for w in [m.mittel, m.max, m.min, m.peak.unwrap().wert] {
        nah(w, 1.0, 2e-4);
    }
    // Fehlt einer Schicht das Gewicht, gibt es keinen SUV, sondern Bq/ml
    let v = lade(true);
    let m = miss(&v);
    assert!(!m.suv && m.tlg.is_none() && m.max > 3000.0);
    assert!(v.suv.unwrap().unwrap_err().contains("Körpergewicht"));
}
