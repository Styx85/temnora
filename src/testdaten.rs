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
