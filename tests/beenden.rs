//! Eigene Datei, weil `beende` für das ganze Programm gilt.
use temnora::zwischenspeicher::{Ordner, beende};

#[test]
fn beim_beenden_bleibt_nichts_liegen() {
    let w = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("beenden");
    let _ = std::fs::remove_dir_all(&w);
    let o = Ordner::neu(&w).unwrap();
    let p = o.pfad().to_path_buf();
    // Ein Arbeitsfaden schreibt weiter, während das Programm endet
    let q = p.clone();
    std::thread::spawn(move || (0..).try_for_each(|i: u32| std::fs::write(q.join(format!("{i}.dcm")), "x")));
    std::thread::sleep(std::time::Duration::from_millis(20));
    beende();
    assert!(!p.exists());
    assert!(Ordner::neu(&w).is_err(), "nach dem Ende kein neuer Ordner");
}
