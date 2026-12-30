//! `cargo run --example testdaten -- ORDNER` legt ein künstliches CT, eine MR-Serie und zwei Röntgenbilder an,
//! daneben in `ORDNER-pet` ein PET und in `ORDNER-petct` dasselbe PET mit drei CT-Serien,
//! in `ORDNER-ohne` ebenso, aber ohne Körpergewicht.
use temnora::testdaten::{Vorlage, ct_zum_pet, pet, roentgen, rumpf, schreibe};
fn main() -> anyhow::Result<()> {
    let p = std::path::PathBuf::from(std::env::args().nth(1).expect("Zielordner angeben"));
    std::fs::create_dir_all(&p)?;
    let ct = Vorlage { serie: 1, modalitaet: "CT", name: "Thorax nativ 5 mm", fenster: Some(("40", "400")), achse: "-1024" };
    schreibe(&p, &ct, 512, 60, rumpf)?;
    let mr = Vorlage { serie: 2, modalitaet: "MR", name: "T1 axial", fenster: None, achse: "0" };
    schreibe(&p, &mr, 256, 30, |x, y, z| if x * x + y * y < 0.6 { (400.0 + 300.0 * (x * 9.0).sin() * (y * 9.0 + z * 4.0).cos()) as i16 } else { 0 })?;
    roentgen(&p, 3, "Thorax p.a.", 2048, true)?;
    roentgen(&p, 4, "Thorax p.a. (Speicherfolie)", 2048, false)?;
    let mut q = p.clone().into_os_string();
    q.push("-pet");
    std::fs::create_dir_all(&q)?;
    pet(q.as_ref(), 5)?;
    for (name, gewicht) in [("-petct", true), ("-ohne", false)] {
        let mut q = p.clone().into_os_string();
        q.push(name);
        std::fs::create_dir_all(&q)?;
        for pfad in pet(q.as_ref(), 5)?.into_iter().filter(|_| !gewicht) {
            let mut o = dicom_object::open_file(&pfad)?;
            o.remove_element(dicom_dictionary_std::tags::PATIENT_WEIGHT);
            o.write_to_file(&pfad)?;
        }
        ct_zum_pet(q.as_ref(), 6)?;
    }
    Ok(())
}
