//! Lädt Bilder in Arbeitsfäden vor und hält sie in einem begrenzten Zwischenspeicher.
use crate::bild::Bild;
use crate::modell::Serie;
use anyhow::{Context, Result, anyhow};
use dicom_object::DefaultDicomObject;
use dicom_pixeldata::PixelDecoder;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// (Serie, Bild)
pub type Schluessel = (usize, usize);
pub type Ergebnis = Result<Arc<Bild>, String>;

#[derive(Default)]
struct Zustand {
    serien: Arc<Vec<Serie>>,
    /// Zählt neue Datenbestände, damit verspätete Ergebnisse verworfen werden
    bestand: u64,
    speicher: HashMap<Schluessel, Ergebnis>,
    bytes: usize,
    /// Wichtigstes zuerst
    wuensche: Vec<Schluessel>,
    in_arbeit: HashSet<Schluessel>,
    /// Ab diesem Rang passt nichts mehr in den Speicher (verhindert Laden und Verwerfen im Kreis)
    grenzrang: Option<usize>,
    ende: bool,
}

type Datei = (Arc<PathBuf>, Arc<DefaultDicomObject>);

struct Gemeinsam {
    /// Offene Mehrbilddatei, von allen Arbeitsfäden gemeinsam genutzt
    datei: Mutex<Option<Datei>>,
    zustand: Mutex<Zustand>,
    weckruf: Condvar,
    grenze: usize,
}

pub struct Lader {
    g: Arc<Gemeinsam>,
}

impl Gemeinsam {
    fn sperre(&self) -> MutexGuard<'_, Zustand> {
        self.zustand.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn oeffne(p: &Path) -> Result<DefaultDicomObject> {
    dicom_object::open_file(p).context("Datei nicht lesbar")
}

impl Gemeinsam {
    fn offene_datei(&self) -> MutexGuard<'_, Option<Datei>> {
        self.datei.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Die Sperre bleibt beim Öffnen gehalten, damit nicht jeder Faden dieselbe Datei liest.
    /// Hier nie `zustand` sperren: Die Reihenfolge ist überall zustand → datei.
    fn teile_datei(&self, p: &Arc<PathBuf>) -> Result<Arc<DefaultDicomObject>> {
        let mut d = self.offene_datei();
        if let Some((q, o)) = &*d
            && q == p
        {
            return Ok(o.clone());
        }
        *d = None;
        let o = Arc::new(oeffne(p)?);
        *d = Some((p.clone(), o.clone()));
        Ok(o)
    }
}

impl Lader {
    /// `fertig` wird aus einem Arbeitsfaden gerufen, sobald ein Bild bereitliegt.
    pub fn neu(faeden: usize, grenze: usize, fertig: impl Fn(Schluessel) + Send + Sync + 'static) -> Self {
        let g = Arc::new(Gemeinsam { datei: Mutex::default(), zustand: Mutex::default(), weckruf: Condvar::new(), grenze });
        let fertig = Arc::new(fertig);
        for _ in 0..faeden.max(1) {
            let (g, fertig) = (g.clone(), fertig.clone());
            std::thread::spawn(move || arbeite(&g, &*fertig));
        }
        Lader { g }
    }

    pub fn setze_serien(&self, serien: Arc<Vec<Serie>>) {
        let mut z = self.g.sperre();
        z.serien = serien;
        z.bestand += 1;
        z.speicher.clear();
        z.bytes = 0;
        z.wuensche.clear();
        z.grenzrang = None;
        z.in_arbeit.clear();
    }

    pub fn hole(&self, k: Schluessel) -> Option<Ergebnis> {
        self.g.sperre().speicher.get(&k).cloned()
    }

    pub fn wuensche(&self, w: Vec<Schluessel>) {
        let mut z = self.g.sperre();
        z.wuensche = w;
        z.grenzrang = None;
        drop(z);
        self.g.weckruf.notify_all();
    }

    pub fn belegt(&self) -> usize {
        self.g.sperre().bytes
    }
}

impl Drop for Lader {
    fn drop(&mut self) {
        self.g.sperre().ende = true;
        self.g.weckruf.notify_all();
    }
}

fn arbeite(g: &Gemeinsam, fertig: &(dyn Fn(Schluessel) + Send + Sync)) {
    loop {
        let (k, r, bestand, mehrfach) = {
            let mut z = g.sperre();
            loop {
                if z.ende {
                    return;
                }
                let naechster = z
                    .wuensche
                    .iter()
                    .enumerate()
                    .find(|(rang, k)| {
                        // Das gerade sichtbare Bild (Rang 0) wird immer geladen
                        (*rang == 0 || z.grenzrang.is_none_or(|g| *rang < g)) && !z.speicher.contains_key(k) && !z.in_arbeit.contains(k)
                    })
                    .map(|(_, k)| *k);
                let auftrag = naechster
                    .and_then(|k| {
                    let b = &z.serien.get(k.0)?.bilder;
                    let r = b.get(k.1)?.clone();
                    let mehrfach = r.rahmen > 0 || b.get(k.1 + 1).is_some_and(|n| n.pfad == r.pfad);
                    Some((k, r, z.bestand, mehrfach))
                });
                if let Some(a) = auftrag {
                    z.in_arbeit.insert(a.0);
                    break a;
                }
                if z.in_arbeit.is_empty() {
                    // Nichts mehr zu tun: große Datei freigeben
                    // try_lock: nie auf ein laufendes Öffnen warten, solange `zustand` gesperrt ist
                    if let Ok(mut d) = g.datei.try_lock() {
                        d.take();
                    }
                }
                z = g.weckruf.wait(z).unwrap_or_else(|e| e.into_inner());
            }
        };
        let ergebnis = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let o = if mehrfach { g.teile_datei(&r.pfad)? } else { Arc::new(oeffne(&r.pfad)?) };
            let d = o.decode_pixel_data_frame(r.rahmen).context("Bild lässt sich nicht entpacken")?;
            Bild::neu(&o, r.rahmen, &d)
        }))
        .unwrap_or_else(|_| {
            Err(anyhow!("Bilddaten beschädigt"))
        });
        let ergebnis: Ergebnis = ergebnis.map(Arc::new).map_err(|e| format!("{e:#}"));

        let mut z = g.sperre();
        if z.bestand != bestand {
            continue;
        }
        z.in_arbeit.remove(&k);
        z.bytes += ergebnis.as_ref().map_or(0, |b| b.bytes());
        z.speicher.insert(k, ergebnis);
        raeume(&mut z, g.grenze);
        drop(z);
        fertig(k);
    }
}

/// Entfernt zuerst Bilder, die niemand mehr wünscht, dann die am wenigsten dringenden.
fn raeume(z: &mut Zustand, grenze: usize) {
    if z.bytes <= grenze {
        return;
    }
    let rang: HashMap<Schluessel, usize> = z.wuensche.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    let rang = |k: &Schluessel| rang.get(k).copied().unwrap_or(usize::MAX);
    let mut k: Vec<Schluessel> = z.speicher.keys().copied().filter(|k| rang(k) != 0).collect();
    k.sort_by_key(|k| std::cmp::Reverse(rang(k)));
    for k in k {
        if z.bytes <= grenze {
            break;
        }
        if let Some(Ok(b)) = z.speicher.remove(&k) {
            z.bytes -= b.bytes();
        }
        if rang(&k) != usize::MAX {
            z.grenzrang = Some(rang(&k));
        }
    }
}
