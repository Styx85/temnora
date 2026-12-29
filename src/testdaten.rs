//! Künstliche DICOM-Dateien für Tests und Bildschirmfotos (keine echten Patienten).
use anyhow::Result;
use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
use dicom_dictionary_std::{tags as t, uids};
use dicom_object::{FileMetaTableBuilder, InMemDicomObject};
use std::path::{Path, PathBuf};

fn s(o: &mut InMemDicomObject, tag: Tag, vr: VR, v: &str) {
    o.put(DataElement::new(tag, vr, PrimitiveValue::from(v)));
}
fn us(o: &mut InMemDicomObject, tag: Tag, v: u16) {
    o.put(DataElement::new(tag, VR::US, PrimitiveValue::from(v)));
}

pub struct Vorlage<'a> {
    pub serie: u32,
    pub modalitaet: &'a str,
    pub name: &'a str,
    pub fenster: Option<(&'a str, &'a str)>,
    pub achse: &'a str,
}

/// Schreibt `schichten` axiale Bilder eines Phantoms. `wert(x, y, z)` liefert den gespeicherten Wert.
pub fn schreibe(
    ordner: &Path,
    v: &Vorlage,
    groesse: u16,
    schichten: u16,
    wert: impl Fn(f64, f64, f64) -> i16,
) -> Result<Vec<PathBuf>> {
    let mut pfade = Vec::new();
    for z in 0..schichten {
        let mut o = InMemDicomObject::new_empty();
        let uid = format!("1.2.826.0.1.3680043.10.9999.{}.{}", v.serie, z + 1);
        s(&mut o, t::SOP_CLASS_UID, VR::UI, uids::CT_IMAGE_STORAGE);
        s(&mut o, t::SOP_INSTANCE_UID, VR::UI, &uid);
        s(&mut o, t::STUDY_INSTANCE_UID, VR::UI, "1.2.826.0.1.3680043.10.9999");
        s(&mut o, t::SERIES_INSTANCE_UID, VR::UI, &format!("1.2.826.0.1.3680043.10.9999.{}", v.serie));
        s(&mut o, t::STUDY_DATE, VR::DA, "20261229");
        s(&mut o, t::STUDY_DESCRIPTION, VR::LO, "Phantom Test");
        s(&mut o, t::SERIES_DESCRIPTION, VR::LO, v.name);
        s(&mut o, t::PATIENT_NAME, VR::PN, "Muster^Erika");
        s(&mut o, t::PATIENT_ID, VR::LO, "TEST-1");
        s(&mut o, t::MODALITY, VR::CS, v.modalitaet);
        s(&mut o, t::SERIES_NUMBER, VR::IS, &v.serie.to_string());
        s(&mut o, t::INSTANCE_NUMBER, VR::IS, &(z + 1).to_string());
        s(&mut o, t::IMAGE_POSITION_PATIENT, VR::DS, &format!("-200\\-200\\{}", 300 - z as i32 * 5));
        s(&mut o, t::IMAGE_ORIENTATION_PATIENT, VR::DS, "1\\0\\0\\0\\1\\0");
        s(&mut o, t::PIXEL_SPACING, VR::DS, &format!("{0}\\{0}", 400.0 / groesse as f64));
        s(&mut o, t::RESCALE_SLOPE, VR::DS, "1");
        s(&mut o, t::RESCALE_INTERCEPT, VR::DS, v.achse);
        if let Some((c, w)) = v.fenster {
            s(&mut o, t::WINDOW_CENTER, VR::DS, c);
            s(&mut o, t::WINDOW_WIDTH, VR::DS, w);
        }
        s(&mut o, t::PHOTOMETRIC_INTERPRETATION, VR::CS, "MONOCHROME2");
        us(&mut o, t::SAMPLES_PER_PIXEL, 1);
        us(&mut o, t::ROWS, groesse);
        us(&mut o, t::COLUMNS, groesse);
        us(&mut o, t::BITS_ALLOCATED, 16);
        us(&mut o, t::BITS_STORED, 16);
        us(&mut o, t::HIGH_BIT, 15);
        us(&mut o, t::PIXEL_REPRESENTATION, 1);
        let g = groesse as f64;
        let px: Vec<u16> = (0..groesse as usize * groesse as usize)
            .map(|i| {
                let (x, y) = ((i % groesse as usize) as f64 + 0.5, (i / groesse as usize) as f64 + 0.5);
                wert(x / g * 2.0 - 1.0, y / g * 2.0 - 1.0, (z as f64 + 0.5) / schichten as f64 * 2.0 - 1.0) as u16
            })
            .collect();
        o.put(DataElement::new(t::PIXEL_DATA, VR::OW, PrimitiveValue::U16(px.into())));
        let datei = o.with_meta(
            FileMetaTableBuilder::new()
                .transfer_syntax(uids::EXPLICIT_VR_LITTLE_ENDIAN)
                .media_storage_sop_class_uid(uids::CT_IMAGE_STORAGE)
                .media_storage_sop_instance_uid(uid),
        )?;
        let p = ordner.join(format!("s{}_{:03}.dcm", v.serie, z + 1));
        datei.write_to_file(&p)?;
        pfade.push(p);
    }
    Ok(pfade)
}

/// Rumpf mit Lungen, Wirbelsäule und einem Herd, in HU + 1024
pub fn rumpf(x: f64, y: f64, z: f64) -> i16 {
    let e = |cx: f64, cy: f64, cz: f64, rx: f64, ry: f64, rz: f64| {
        ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) + ((z - cz) / rz).powi(2) < 1.0
    };
    let hu = if e(0.32, -0.1, 0.0, 0.07, 0.07, 0.3) {
        60
    } else if e(0.0, 0.38, 0.0, 0.11, 0.1, 9.0) {
        700
    } else if e(-0.35, 0.0, 0.0, 0.24, 0.38, 0.9) || e(0.35, 0.0, 0.0, 0.24, 0.38, 0.9) {
        -850
    } else if e(0.0, 0.0, 0.0, 0.8, 0.6, 9.0) {
        45
    } else if e(0.0, 0.0, 0.0, 0.85, 0.65, 9.0) {
        -100
    } else {
        -1000
    };
    hu + 1024
}

/// Künstliche Thoraxaufnahme (p.a.) als 12-Bit-Röntgenbild. Links im Patienten ist rechts im Bild.
/// Mit `tabelle` bringt die Datei eine Kontrasttabelle (VOI-LUT) mit, sonst ein Fenster und MONOCHROME1.
pub fn roentgen(ordner: &Path, serie: u32, name: &str, groesse: u16, tabelle: bool) -> Result<PathBuf> {
    let v = Vorlage { serie, modalitaet: "DX", name, fenster: None, achse: "0" };
    let p = schreibe(ordner, &v, groesse, 1, |x, y, _| {
        let w = thorax(x, y);
        if tabelle { w } else { 4095 - w }
    })?
    .remove(0);
    let mut o = dicom_object::open_file(&p)?;
    for x in [t::IMAGE_POSITION_PATIENT, t::IMAGE_ORIENTATION_PATIENT, t::PIXEL_SPACING] {
        o.remove_element(x);
    }
    let klasse = uids::DIGITAL_X_RAY_IMAGE_STORAGE_FOR_PRESENTATION;
    s(&mut o, t::SOP_CLASS_UID, VR::UI, klasse);
    o.meta_mut().media_storage_sop_class_uid = klasse.into();
    s(&mut o, t::VIEW_POSITION, VR::CS, "PA");
    s(&mut o, t::PATIENT_ORIENTATION, VR::CS, "L\\F");
    s(&mut o, t::IMAGER_PIXEL_SPACING, VR::DS, &format!("{0:.5}\\{0:.5}", 430.0 / groesse as f64));
    us(&mut o, t::BITS_STORED, 12);
    us(&mut o, t::HIGH_BIT, 11);
    us(&mut o, t::PIXEL_REPRESENTATION, 0);
    if tabelle {
        // S-förmig wie eine Filmkennlinie
        let l: Vec<u16> = (0..4096).map(|i| (4095.0 / (1.0 + (-(i as f64 - 2048.0) / 480.0).exp())).round() as u16).collect();
        let mut r = InMemDicomObject::new_empty();
        r.put(DataElement::new(t::LUT_DESCRIPTOR, VR::US, PrimitiveValue::U16(vec![4096, 0, 12].into())));
        r.put(DataElement::new(t::LUT_DATA, VR::OW, PrimitiveValue::U16(l.into())));
        o.put(DataElement::new(t::VOILUT_SEQUENCE, VR::SQ, dicom_core::value::DataSetSequence::from(vec![r])));
    } else {
        s(&mut o, t::PHOTOMETRIC_INTERPRETATION, VR::CS, "MONOCHROME1");
        s(&mut o, t::WINDOW_CENTER, VR::DS, "2048");
        s(&mut o, t::WINDOW_WIDTH, VR::DS, "3200");
    }
    o.write_to_file(&p)?;
    Ok(p)
}

/// Helligkeit 0…4095 (Knochen hell), x und y von -1 bis 1
pub fn thorax(x: f64, y: f64) -> i16 {
    // 1 innerhalb der Ellipse, am Rand weich auslaufend
    let e = |cx: f64, cy: f64, rx: f64, ry: f64, weich: f64| {
        let r = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
        ((1.0 - r) / weich + 0.5).clamp(0.0, 1.0)
    };
    // Seitenmarke „L“ neben der linken Schulter
    if (0.86..0.88).contains(&x) && (-0.9..-0.8).contains(&y) || (0.86..0.92).contains(&x) && (-0.82..-0.8).contains(&y) {
        return 4095;
    }
    let koerper = e(0.0, 0.35, 0.86, 1.15, 0.08).max(e(0.0, -0.9, 0.2, 0.5, 0.1));
    // Lungen, unten von den Zwerchfellkuppeln begrenzt; rechts steht das Zwerchfell höher
    let rechts = e(-0.38, -0.08, 0.31, 0.68, 0.1) * (1.0 - e(-0.4, 0.85, 0.42, 0.5, 0.04));
    let links = e(0.38, -0.08, 0.31, 0.68, 0.1) * (1.0 - e(0.4, 0.92, 0.42, 0.5, 0.04));
    let herz = e(0.13, 0.24, 0.27, 0.25, 0.08).max(e(0.0, -0.1, 0.12, 0.75, 0.2));
    let lunge = (rechts + links) * (1.0 - herz);
    let mut d = 2350.0 * koerper - 1500.0 * lunge + 350.0 * herz;
    // Rippen
    for i in 0..9 {
        let mitte = -0.68 + i as f64 * 0.135 + 0.35 * (x.abs() - 0.35).powi(2) + 0.12 * x.abs();
        let nah = (1.0 - ((y - mitte) / 0.022).powi(2)).max(0.0);
        d += 330.0 * nah * koerper * ((x.abs() - 0.08) / 0.05).clamp(0.0, 1.0) * ((0.74 - x.abs()) / 0.05).clamp(0.0, 1.0);
    }
    // Schlüsselbeine, Wirbelsäule, Rundherd rechts oben im Patienten
    let bein = -0.66 - 0.18 * (x.abs() - 0.1);
    if (0.08..0.62).contains(&x.abs()) {
        d += 480.0 * (1.0 - ((y - bein) / 0.03).powi(2)).max(0.0);
    }
    d += 420.0 * e(0.0, 0.1, 0.075, 1.5, 0.2);
    d += 420.0 * e(-0.42, -0.32, 0.045, 0.045, 0.3);
    (d + 90.0).clamp(0.0, 4095.0) as i16
}

/// Beliebig liegendes Gitter axialer oder schräger Schichten mit Werten nach Ort im Patienten
#[derive(Clone)]
pub struct Raster<'a> {
    pub serie: u32,
    pub modalitaet: &'a str,
    /// Punkte je Zeile, Zeilen, Schichten
    pub masse: [u16; 3],
    pub ort: [f64; 3],
    /// Richtung von Zeile, Spalte und Schichtfolge
    pub achsen: [[f64; 3]; 3],
    pub schritt: [f64; 3],
}

impl Raster<'_> {
    pub fn punkt(&self, i: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| self.ort[k] + (0..3).map(|a| self.achsen[a][k] * self.schritt[a] * i[a]).sum::<f64>())
    }

    /// `wert(ort)` in Messwerten, `faktor(schicht)` ist deren Rescale Slope, `felder` ergänzt oder ändert Angaben.
    pub fn schreibe(
        &self,
        ordner: &Path,
        faktor: impl Fn(u16) -> f64,
        wert: impl Fn([f64; 3]) -> f64,
        felder: impl Fn(u16, &mut InMemDicomObject),
    ) -> Result<Vec<PathBuf>> {
        let v = Vorlage { serie: self.serie, modalitaet: self.modalitaet, name: "Raster", fenster: None, achse: "0" };
        let [b, h, n] = self.masse;
        let pfade = schreibe(ordner, &v, 1, n, |_, _, _| 0)?;
        let text = |w: &[f64]| w.iter().map(|x| format!("{x:.6}")).collect::<Vec<_>>().join("\\");
        for (k, p) in pfade.iter().enumerate() {
            let mut o = dicom_object::open_file(p)?;
            let f = faktor(k as u16);
            let px: Vec<u16> = (0..h)
                .flat_map(|j| (0..b).map(move |i| [i as f64, j as f64, k as f64]))
                .map(|i| (wert(self.punkt(i)) / f).round() as i16 as u16)
                .collect();
            us(&mut o, t::COLUMNS, b);
            us(&mut o, t::ROWS, h);
            s(&mut o, t::IMAGE_POSITION_PATIENT, VR::DS, &text(&self.punkt([0.0, 0.0, k as f64])));
            s(&mut o, t::IMAGE_ORIENTATION_PATIENT, VR::DS, &text(&[self.achsen[0], self.achsen[1]].concat()));
            s(&mut o, t::PIXEL_SPACING, VR::DS, &text(&[self.schritt[1], self.schritt[0]]));
            s(&mut o, t::RESCALE_SLOPE, VR::DS, &format!("{f}"));
            s(&mut o, t::FRAME_OF_REFERENCE_UID, VR::UI, "1.2.826.0.1.3680043.10.9999.77");
            o.put(DataElement::new(t::PIXEL_DATA, VR::OW, PrimitiveValue::U16(px.into())));
            felder(k as u16, &mut o);
            o.write_to_file(p)?;
        }
        Ok(pfade)
    }
}

/// Angaben einer PET-Aufnahme ohne Zerfallskorrektur: 370 MBq F-18 um 12:00, 70 kg, Aufnahme `minuten` später über 180 s
pub fn pet_ohne_korrektur(o: &mut InMemDicomObject, minuten: u32) {
    s(o, t::PATIENT_WEIGHT, VR::DS, "70");
    s(o, t::UNITS, VR::CS, "BQML");
    s(o, t::CORRECTED_IMAGE, VR::CS, "DCAL\\ATTN\\SCAT");
    s(o, t::DECAY_CORRECTION, VR::CS, "NONE");
    s(o, t::SERIES_DATE, VR::DA, "20261229");
    s(o, t::SERIES_TIME, VR::TM, "130000");
    s(o, t::ACQUISITION_DATE, VR::DA, "20261229");
    s(o, t::ACQUISITION_TIME, VR::TM, &format!("{:02}{:02}00", 12 + minuten / 60, minuten % 60));
    s(o, t::ACTUAL_FRAME_DURATION, VR::IS, "180000");
    let mut r = InMemDicomObject::new_empty();
    s(&mut r, t::RADIONUCLIDE_TOTAL_DOSE, VR::DS, "370000000");
    s(&mut r, t::RADIONUCLIDE_HALF_LIFE, VR::DS, "6586.2");
    s(&mut r, t::RADIOPHARMACEUTICAL_START_DATE_TIME, VR::DT, "20261229120000");
    let folge = dicom_core::value::DataSetSequence::from(vec![r]);
    o.put(DataElement::new(t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE, VR::SQ, folge));
}

/// Künstliches PET ohne Zerfallskorrektur aus zwei Betten (60 und 80 min nach Injektion, je 180 s). Im Körper SUV 1,
/// eine Läsion mit SUV 10 (Halbmesser 15 mm) bei (40; 0; 40) und eine mit SUV 6 (12 mm) über der Bettgrenze bei (-50; 0; 0).
pub fn pet(ordner: &Path, serie: u32) -> Result<Vec<PathBuf>> {
    let r = Raster {
        serie,
        modalitaet: "PT",
        masse: [100, 100, 61],
        ort: [-198.0, -198.0, -90.0],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        schritt: [4.0, 4.0, 3.0],
    };
    let nah = |p: [f64; 3], m: [f64; 3], r: f64| (0..3).map(|i| (p[i] - m[i]).powi(2)).sum::<f64>() <= r * r;
    // Aktivität bei SUV 1, unabhängig vom SUV-Rechenteil bestimmt (siehe tests/voi.rs)
    let eins = |z: f64| if z < -0.5 { 3584.713075720293 } else { 3159.4173050228164 };
    let suv = |p: [f64; 3]| match p {
        p if nah(p, [40.0, 0.0, 40.0], 15.0) => 10.0,
        p if nah(p, [-50.0, 0.0, 0.0], 12.0) => 6.0,
        [x, y, _] if (x / 160.0).powi(2) + (y / 110.0).powi(2) <= 1.0 => 1.0,
        _ => 0.0,
    };
    r.schreibe(ordner, |k| 1.0 + 0.01 * k as f64, |p| suv(p) * eins(p[2]), |k, o| {
        s(o, t::SERIES_DESCRIPTION, VR::LO, "PET Phantom");
        pet_ohne_korrektur(o, if k < 30 { 60 } else { 80 });
    })
}

/// Drei CT-Serien zum künstlichen PET, mit denselben Läsionen am selben Ort (100 HU und 300 HU, Körper 0, Luft -1000):
/// Ganzkörper mit 5 mm (-120 bis 130 mm), Lungenserie mit 1,5 mm und umgekehrter Schichtfolge (60 bis -30 mm) und kleinerem
/// Bildfeld, dazu eine Aufnahme in einem anderen Bezugssystem.
pub fn ct_zum_pet(ordner: &Path, serie: u32) -> Result<()> {
    let nah = |p: [f64; 3], m: [f64; 3], r: f64| (0..3).map(|i| (p[i] - m[i]).powi(2)).sum::<f64>() <= r * r;
    let hu = |p: [f64; 3]| match p {
        p if nah(p, [40.0, 0.0, 40.0], 15.0) => 100.0,
        p if nah(p, [-50.0, 0.0, 0.0], 12.0) => 300.0,
        [x, y, _] if (x / 160.0).powi(2) + (y / 110.0).powi(2) <= 1.0 => 0.0,
        _ => -1000.0,
    };
    let ganz = Raster {
        serie,
        modalitaet: "CT",
        masse: [256, 256, 51],
        // Bildmitte bei (10; -6), beim PET bei (0; 0)
        ort: [-194.0, -210.0, -120.0],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        schritt: [1.6, 1.6, 5.0],
    };
    let mut lunge = Raster { serie: serie + 1, masse: [200, 200, 61], ort: [-120.0, -100.0, 60.0], schritt: [1.2, 1.2, 1.5], ..ganz.clone() };
    lunge.achsen[2] = [0.0, 0.0, -1.0];
    let fremd = Raster { serie: serie + 2, masse: [128, 128, 40], schritt: [3.2, 3.2, 5.0], ..ganz.clone() };
    for (r, name, kern, bezug) in [(ganz, "CT Ganzkörper 5 mm", "B30f", "77"), (lunge, "CT Thorax Lunge", "B70f", "77"), (fremd, "CT anderes Bezugssystem", "B30f", "78")] {
        r.schreibe(ordner, |_| 1.0, hu, |_, o| {
            s(o, t::SERIES_DESCRIPTION, VR::LO, name);
            s(o, t::CONVOLUTION_KERNEL, VR::SH, kern);
            s(o, t::FRAME_OF_REFERENCE_UID, VR::UI, &format!("1.2.826.0.1.3680043.10.9999.{bezug}"));
        })?;
    }
    Ok(())
}
