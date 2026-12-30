//! Ordner für Bilder aus dem PACS. Sie enthalten Patientendaten und verschwinden mit dem Schließen;
//! was nach einem Absturz liegen bleibt, räumt der nächste Start auf.
use anyhow::{Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SPERRE: &str = "temnora.sperre";
static ZAEHLER: AtomicU32 = AtomicU32::new(0);
/// Ordner dieses Programmlaufs; None nach dem Beenden
static OFFEN: Mutex<Option<Vec<PathBuf>>> = Mutex::new(Some(Vec::new()));

pub struct Ordner {
    pfad: PathBuf,
    /// Solange gesperrt, wird der Ordner benutzt
    sperre: Option<File>,
}

impl Ordner {
    /// Legt unter `wurzel` einen neuen, nur für den Benutzer lesbaren Ordner an.
    pub fn neu(wurzel: &Path) -> Result<Self> {
        let zeit = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let pfad = wurzel.join(format!("{}-{zeit}-{}", std::process::id(), ZAEHLER.fetch_add(1, Ordering::Relaxed)));
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(wurzel).context("Zwischenspeicher nicht anlegbar")?;
        b.recursive(false);
        {
            let mut offen = OFFEN.lock().unwrap_or_else(|e| e.into_inner());
            let offen = offen.as_mut().context("Temnora wird beendet")?;
            b.create(&pfad).context("Zwischenspeicher nicht anlegbar")?;
            offen.push(pfad.clone());
        }
        let sperre = File::create(pfad.join(SPERRE)).context("Zwischenspeicher nicht beschreibbar")?;
        sperre.try_lock().context("Zwischenspeicher nicht sperrbar")?;
        Ok(Ordner { pfad, sperre: Some(sperre) })
    }

    pub fn pfad(&self) -> &Path {
        &self.pfad
    }
}

impl Drop for Ordner {
    fn drop(&mut self) {
        // Windows löscht keine offenen Dateien
        self.sperre.take();
        loesche(&self.pfad);
        if let Some(o) = OFFEN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            o.retain(|p| *p != self.pfad);
        }
    }
}

/// Creates a file for downloaded images, but not once the program is closing. `beende` waits for this lock, so afterwards
/// no new patient data can appear, not even where an open file keeps the folder from being renamed (Windows).
pub fn erzeuge(p: &Path) -> std::io::Result<File> {
    let offen = OFFEN.lock().unwrap_or_else(|e| e.into_inner());
    if offen.is_none() {
        return Err(std::io::Error::other("Temnora wird beendet"));
    }
    File::create(p)
}

/// Is the program closing? Downloads stop then
pub fn endet() -> bool {
    OFFEN.lock().unwrap_or_else(|e| e.into_inner()).is_none()
}

/// Die Sperrdatei zuletzt: Bricht das Löschen ab, erkennt der nächste Start den Rest noch als eigenen Ordner.
fn loesche(ordner: &Path) {
    for e in std::fs::read_dir(ordner).into_iter().flatten().flatten().filter(|e| e.file_name() != SPERRE) {
        let _ = std::fs::remove_file(e.path());
    }
    // Schlägt fehl, solange noch etwas darin liegt; dann bleibt auch die Sperrdatei
    if std::fs::read_dir(ordner).is_ok_and(|d| d.flatten().all(|e| e.file_name() == SPERRE)) {
        let _ = std::fs::remove_file(ordner.join(SPERRE));
        let _ = std::fs::remove_dir(ordner);
    }
}

/// Beim Beenden des Programms: löscht alle Ordner dieses Laufs, auch wenn noch Arbeitsfäden darin schreiben.
pub fn beende() {
    let mut offen = OFFEN.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    for p in &mut offen {
        // Unter neuem Namen findet kein Arbeitsfaden den Ordner mehr. Windows erlaubt das nicht bei offenen Dateien.
        let neu = p.with_extension("ende");
        if std::fs::rename(&*p, &neu).is_ok() {
            *p = neu;
        }
    }
    for _ in 0..20 {
        offen.iter().for_each(|p| loesche(p));
        if offen.iter().all(|p| !p.exists()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Entfernt liegen gebliebene Ordner. Angefasst wird nur, was eine freie Sperrdatei von Temnora enthält.
pub fn raeume_auf(wurzel: &Path) {
    for e in std::fs::read_dir(wurzel).into_iter().flatten().flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(f) = File::open(e.path().join(SPERRE)) else { continue };
        // Ein zweites Temnora könnte den Ordner gerade erst anlegen und noch nicht gesperrt haben
        let jung = f.metadata().and_then(|m| m.modified()).is_ok_and(|z| z.elapsed().is_ok_and(|d| d < Duration::from_secs(60)));
        if !jung && f.try_lock().is_ok() {
            loesche(&e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raeumt_nur_eigene_verlassene_ordner() {
        let w = std::env::temp_dir().join(format!("temnora-test-{}", std::process::id()));
        let a = Ordner::neu(&w).unwrap();
        std::fs::write(a.pfad().join("x.dcm"), "x").unwrap();
        // Verlassen: Sperrdatei vorhanden, aber nicht gesperrt. Fremd: ohne Sperrdatei.
        for (n, sperre) in [("alt", true), ("jung", true), ("fremd", false)] {
            std::fs::create_dir(w.join(n)).unwrap();
            std::fs::write(w.join(n).join("y.dcm"), "y").unwrap();
            if sperre {
                let f = File::create(w.join(n).join(SPERRE)).unwrap();
                f.set_modified(SystemTime::now() - Duration::from_secs(if n == "alt" { 3600 } else { 0 })).unwrap();
            }
        }
        raeume_auf(&w);
        assert!(a.pfad().join("x.dcm").exists() && w.join("fremd/y.dcm").exists() && w.join("jung").exists() && !w.join("alt").exists());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(a.pfad()).unwrap().permissions()) & 0o777, 0o700);
        let p = a.pfad().to_path_buf();
        drop(a);
        assert!(!p.exists());
        std::fs::remove_dir_all(&w).unwrap();
    }
}
