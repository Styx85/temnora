//! Eigene Datei, weil `beende` für das ganze Programm gilt.
use std::io::Write;
use temnora::zwischenspeicher::{Ordner, beende, endet, erzeuge};

#[test]
fn beim_beenden_bleibt_nichts_liegen() {
    let w = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("beenden");
    let _ = std::fs::remove_dir_all(&w);
    let o = Ordner::neu(&w).unwrap();
    let p = o.pfad().to_path_buf();
    // Ein Arbeitsfaden schreibt weiter, während das Programm endet
    let q = p.clone();
    let faden = std::thread::spawn(move || (0..).try_for_each(|i: u32| erzeuge(&q.join(format!("{i}.dcm")))?.write_all(b"x")));
    std::thread::sleep(std::time::Duration::from_millis(20));
    // One download is still open when the program closes
    let mut halb = erzeuge(&p.join("halb.teil")).unwrap();
    halb.write_all(b"x").unwrap();
    assert!(!endet());
    beende();
    assert!(endet() && !p.exists());
    // Renaming or deleting must not leave anything behind under another name either
    assert_eq!(std::fs::read_dir(&w).unwrap().count(), 0);
    assert!(faden.join().unwrap().is_err() && erzeuge(&w.join("neu.dcm")).is_err());
    assert!(Ordner::neu(&w).is_err(), "nach dem Ende kein neuer Ordner");
}
