//! Schichten einer Serie zu einem geprüften Volumen zusammensetzen. Was kein gleichmäßiges, gerades Gitter ergibt,
//! wird mit Begründung abgelehnt: Längen, Volumen und schräge Schnitte wären sonst falsch.
use crate::bild::Bild;
use crate::geometrie::{Lage, V3, skalar};
use crate::modell::{BildRef, Serie};
use crate::tags;
use anyhow::{Context, Result, bail, ensure};
use dicom_dictionary_std::tags as t;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Größter Speicherbedarf der Messwerte
const GRENZE: usize = 2 << 30;
/// Abweichung einer Schicht vom Raster in mm: Orte sind oft auf 0,1 mm gerundet, auch der Ort der ersten Schicht
const RUNDUNG: f64 = 0.1;

pub struct Volumen {
    /// Bildpunkte je Zeile, Zeilen je Schicht, Schichten
    pub masse: [usize; 3],
    /// Messwerte, erst Spalte, dann Zeile, dann Schicht; NaN, wo die Datei keinen Wert hat (Füllwert)
    pub werte: Vec<f32>,
    pub einheit: String,
    pub gitter: Gitter,
    /// Kennung des Bezugssystems; nur bei gleicher Kennung passen zwei Volumen aufeinander
    pub bezug: String,
    /// Zu jeder Schicht die Nummer des Bildes in der Serie
    pub bilder: Vec<usize>,
    /// Nur bei PET: Faktor von Messwert zu SUVbw je Schicht oder warum es keinen SUV gibt
    pub suv: Option<Result<Vec<f64>, String>>,
    /// Einschränkungen aus allen Schichten, z. B. nicht gezeigte Grafik
    pub hinweise: Vec<&'static str>,
    /// Aufnahme eines Tiers: Die Richtungen bedeuten etwas anderes
    pub tier: bool,
}

/// Lage des Volumens im Patienten. Indizes zählen ab der Mitte des ersten Bildpunkts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gitter {
    pub ort: V3,
    /// Einheitsvektoren entlang Zeile, Spalte und Schichtfolge; immer rechtshändig
    pub achsen: [V3; 3],
    /// Abstand der Punkte in mm entlang dieser Achsen
    pub schritt: V3,
}

impl Gitter {
    pub fn ort(&self, i: V3) -> V3 {
        std::array::from_fn(|k| self.ort[k] + (0..3).map(|a| self.achsen[a][k] * self.schritt[a] * i[a]).sum::<f64>())
    }

    pub fn index(&self, p: V3) -> V3 {
        let d = [p[0] - self.ort[0], p[1] - self.ort[1], p[2] - self.ort[2]];
        std::array::from_fn(|a| skalar(d, self.achsen[a]) / self.schritt[a])
    }

    /// Rauminhalt eines Punkts in ml
    pub fn ml(&self) -> f64 {
        self.schritt.iter().product::<f64>() / 1000.0
    }
}

fn laenge(v: V3) -> f64 {
    skalar(v, v).sqrt()
}

/// Reihenfolge der Schichten, Ort der ersten und Schichtabstand
fn raster(lagen: &[Lage]) -> Result<(Vec<usize>, [V3; 3], f64)> {
    ensure!(lagen.len() >= 2, "Für ein Volumen sind mindestens zwei Schichten nötig");
    let l0 = lagen[0];
    for l in lagen {
        ensure!(
            (laenge(l.rechts) - 1.0).abs() < 1e-3 && (laenge(l.unten) - 1.0).abs() < 1e-3 && skalar(l.rechts, l.unten).abs() < 1e-3,
            "Richtungsangaben der Bilder sind ungenau"
        );
        let gleich = |a: V3, b: V3| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3);
        ensure!(gleich(l.rechts, l0.rechts) && gleich(l.unten, l0.unten), "Die Schichten sind unterschiedlich ausgerichtet");
    }
    let norm = |v: V3| v.map(|x| x / laenge(v));
    let rechts = norm(l0.rechts);
    // Rundungsreste entfernen, damit die Achsen genau senkrecht stehen
    let s = skalar(l0.unten, rechts);
    let unten = norm(std::array::from_fn(|i| l0.unten[i] - s * rechts[i]));
    let n = crate::geometrie::kreuz(rechts, unten);
    let tiefe = |i: usize| skalar(lagen[i].ort, n);
    let mut folge: Vec<usize> = (0..lagen.len()).collect();
    folge.sort_by(|a, b| tiefe(*a).total_cmp(&tiefe(*b)));
    let luecken: Vec<f64> = folge.windows(2).map(|w| tiefe(w[1]) - tiefe(w[0])).collect();
    ensure!(
        luecken.iter().all(|d| *d > 0.01),
        "Mehrere Bilder an derselben Stelle (Phasen, Zeitpunkte oder doppelte Bilder)"
    );
    let mut sortiert = luecken.clone();
    sortiert.sort_by(f64::total_cmp);
    let ueblich = sortiert[(sortiert.len() - 1) / 2];
    let toleranz = |abstand: f64| RUNDUNG.max(abstand * 0.05).min(abstand * 0.25);
    for (i, d) in luecken.iter().enumerate() {
        let fehlend = (d / ueblich).round();
        if fehlend >= 2.0 && (d - fehlend * ueblich).abs() < 2.0 * toleranz(ueblich) {
            bail!("Zwischen Schicht {} und {} fehlen Schichten ({:.1} statt {ueblich:.1} mm)", i + 1, i + 2, d);
        }
    }
    let abstand = luecken.iter().sum::<f64>() / luecken.len() as f64;
    let anfang = lagen[folge[0]].ort;
    for (k, i) in folge.iter().enumerate() {
        let d: V3 = std::array::from_fn(|x| lagen[*i].ort[x] - anfang[x]);
        let tief = skalar(d, n);
        ensure!((tief - k as f64 * abstand).abs() <= toleranz(abstand), "Die Schichtabstände sind ungleich");
        let quer = laenge(std::array::from_fn(|x| d[x] - tief * n[x]));
        ensure!(quer <= RUNDUNG, "Die Schichten sind gegeneinander versetzt (gekippte Aufnahme)");
    }
    Ok((folge, [rechts, unten, n], abstand))
}

/// Was in allen Schichten gleich sein muss
#[derive(PartialEq, Clone)]
struct Art {
    breite: usize,
    hoehe: usize,
    einheit: String,
    bezug: String,
    tier: bool,
}

struct Schicht {
    hinweise: Vec<&'static str>,
    art: Art,
    abstand: (f64, f64),
    werte: Vec<f32>,
}

fn schicht(o: &dicom_object::DefaultDicomObject, r: &BildRef) -> Result<Schicht> {
    let b = Bild::lade(o, r.rahmen)?;
    ensure!(!b.am_detektor, "Projektionsaufnahmen ergeben kein Volumen");
    let werte = b.werte().context("Farbbilder ergeben kein Volumen")?;
    Ok(Schicht {
        hinweise: b.hinweise.clone(),
        abstand: b.abstand.context("Der Abstand der Bildpunkte fehlt")?,
        art: Art {
            breite: b.breite,
            hoehe: b.hoehe,
            einheit: b.einheit,
            bezug: tags::text(o, t::FRAME_OF_REFERENCE_UID).unwrap_or_default(),
            tier: b.tier,
        },
        werte,
    })
}

impl Volumen {
    /// Lädt alle Bilder der Serie. `fortschritt` bekommt (geladen, gesamt) und läuft in Arbeitsfäden.
    pub fn lade(serie: &Serie, abbruch: &AtomicBool, fortschritt: impl Fn(usize, usize) + Sync) -> Result<Self> {
        let bilder = &serie.bilder;
        // Erst die Lage prüfen: Das geht ohne Bildpunkte und erspart vergebliches Laden
        let lagen: Vec<Lage> = bilder.iter().map(|b| b.lage).collect::<Option<_>>().context("Nicht alle Bilder haben eine Lage im Patienten")?;
        let (folge, achsen, abstand) = raster(&lagen)?;

        // Bilder derselben Datei zusammen, damit große Mehrbilddateien nur einmal gelesen werden
        let mut dateien: Vec<Vec<usize>> = Vec::new();
        for (platz, i) in folge.iter().enumerate() {
            match dateien.iter_mut().rev().find(|d| bilder[folge[d[0]]].pfad == bilder[*i].pfad) {
                Some(d) => d.push(platz),
                None => dateien.push(vec![platz]),
            }
        }
        let n = folge.len();
        // Ziel: erstes fertiges Bild bestimmt die Größe, alle weiteren müssen dazu passen
        type Ziel = Option<(Art, (f64, f64), Vec<f32>, Vec<&'static str>)>;
        let ziel: Mutex<Result<Ziel>> = Mutex::new(Ok(None));
        let (naechste, fertig, schluss) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
        let arbeite = || -> Result<()> {
            while !abbruch.load(Ordering::Relaxed) && !schluss.load(Ordering::Relaxed) {
                let Some(plaetze) = dateien.get(naechste.fetch_add(1, Ordering::Relaxed)) else { break };
                let o = dicom_object::open_file(bilder[folge[plaetze[0]]].pfad.as_path()).context("Datei nicht lesbar")?;
                for &platz in plaetze {
                    if abbruch.load(Ordering::Relaxed) || schluss.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    let s = schicht(&o, &bilder[folge[platz]]).with_context(|| format!("Schicht {}", platz + 1))?;
                    let je = s.werte.len();
                    let mut z = ziel.lock().unwrap_or_else(|e| e.into_inner());
                    let Ok(z) = z.as_mut() else { return Ok(()) };
                    if z.is_none() {
                        let bytes = je.checked_mul(n).and_then(|x| x.checked_mul(4)).filter(|b| *b <= GRENZE);
                        ensure!(bytes.is_some(), "Das Volumen ist zu groß für den Arbeitsspeicher");
                        *z = Some((s.art.clone(), s.abstand, vec![f32::NAN; je * n], Vec::new()));
                    }
                    let Some((art, ab, werte, hinweise)) = z else { unreachable!("eben gesetzt") };
                    ensure!((art.breite, art.hoehe) == (s.art.breite, s.art.hoehe), "Die Schichten sind verschieden groß");
                    ensure!(art.einheit == s.art.einheit, "Die Schichten haben verschiedene Einheiten");
                    ensure!(art.tier == s.art.tier, "Die Schichten sind verschieden ausgerichtet");
                    s.hinweise.iter().for_each(|h| if !hinweise.contains(h) { hinweise.push(h) });
                    ensure!(art.bezug == s.art.bezug, "Die Schichten gehören zu verschiedenen Bezugssystemen");
                    let gleich = |a: f64, b: f64| (a - b).abs() <= 1e-4 * a;
                    ensure!(gleich(ab.0, s.abstand.0) && gleich(ab.1, s.abstand.1), "Der Abstand der Bildpunkte wechselt");
                    werte[platz * je..(platz + 1) * je].copy_from_slice(&s.werte);
                    fortschritt(fertig.fetch_add(1, Ordering::Relaxed) + 1, n);
                }
            }
            Ok(())
        };
        let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
        std::thread::scope(|s| {
            for _ in 0..faeden {
                s.spawn(|| {
                    // Eine kaputte Datei darf das Programm nicht beenden
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&arbeite));
                    if let Err(e) = r.unwrap_or_else(|_| Err(anyhow::anyhow!("Bilddaten beschädigt"))) {
                        schluss.store(true, Ordering::Relaxed);
                        let mut z = ziel.lock().unwrap_or_else(|e| e.into_inner());
                        if z.is_ok() {
                            *z = Err(e);
                        }
                    }
                });
            }
        });
        ensure!(!abbruch.load(Ordering::Relaxed), "Abgebrochen");
        let (art, ab, werte, hinweise) = ziel.into_inner().unwrap_or_else(|e| e.into_inner())?.context("Keine Bilder")?;
        Ok(Volumen {
            masse: [art.breite, art.hoehe, n],
            werte,
            einheit: art.einheit,
            gitter: Gitter { ort: lagen[folge[0]].ort, achsen, schritt: [ab.1, ab.0, abstand] },
            bezug: art.bezug,
            hinweise,
            tier: art.tier,
            suv: serie.suv().map(|r| r.map(|f| folge.iter().map(|i| f[*i]).collect())),
            bilder: folge,
        })
    }

    /// Messwert eines Punkts; None außerhalb und wo die Datei keinen Wert hat
    pub fn wert(&self, i: [usize; 3]) -> Option<f64> {
        let [b, h, t] = self.masse;
        (i[0] < b && i[1] < h && i[2] < t).then(|| self.werte[(i[2] * h + i[1]) * b + i[0]] as f64).filter(|w| w.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axial(orte: &[V3]) -> Vec<Lage> {
        orte.iter().map(|o| Lage { ort: *o, rechts: [1.0, 0.0, 0.0], unten: [0.0, 1.0, 0.0] }).collect()
    }
    fn z(w: &[f64]) -> Vec<Lage> {
        axial(&w.iter().map(|z| [-10.0, 5.0, *z]).collect::<Vec<_>>())
    }
    fn fehler(l: &[Lage]) -> String {
        raster(l).err().map(|e| e.to_string()).unwrap_or_default()
    }

    #[test]
    fn reihenfolge_und_abstand() {
        let (f, a, d) = raster(&z(&[6.0, 0.0, 3.0])).unwrap();
        assert_eq!((f, a[2], d), (vec![1, 2, 0], [0.0, 0.0, 1.0], 3.0));
        // Auf Zehntel gerundete Orte bei 3,27 mm Abstand
        let gerundet: Vec<f64> = (0..200).map(|i| (i as f64 * 32.7).round() / 10.0).collect();
        assert!((raster(&z(&gerundet)).unwrap().2 - 3.27).abs() < 1e-3);
        assert!((raster(&z(&(0..50).map(|i| (i as f64 * 6.25).round() / 10.0).collect::<Vec<_>>())).unwrap().2 - 0.625).abs() < 2e-3);
    }

    #[test]
    fn ungeeignete_schichten() {
        assert!(fehler(&z(&[0.0])).contains("mindestens zwei"));
        assert!(fehler(&z(&[0.0, 3.0, 9.0, 12.0, 15.0])).contains("Zwischen Schicht 2 und 3 fehlen"));
        assert!(fehler(&z(&[0.0, 3.0, 12.0, 15.0, 18.0])).contains("fehlen"));
        assert!(fehler(&z(&[0.0, 3.0, 3.0, 6.0])).contains("derselben Stelle"));
        assert!(fehler(&z(&[0.0, 3.0, 7.0, 10.0, 13.0])).contains("ungleich"));
        assert!(fehler(&z(&[0.0, 0.08, 0.24, 0.32])).contains("fehlen"), "auch bei sehr dünnen Schichten");
        // Zwei Bereiche mit 3 und 5 mm
        assert!(fehler(&z(&[0.0, 3.0, 6.0, 11.0, 16.0, 21.0])).contains("ungleich"));
        // Gekippte Gantry: jede Schicht rückt in der Bildebene weiter
        assert!(fehler(&axial(&[[0.0, 0.0, 0.0], [0.0, 1.0, 3.0], [0.0, 2.0, 6.0]])).contains("versetzt"));
        let mut l = z(&[0.0, 3.0, 6.0]);
        l[2].rechts = [0.9998, 0.02, 0.0];
        l[2].unten = [-0.02, 0.9998, 0.0];
        assert!(fehler(&l).contains("ausgerichtet"));
    }

    #[test]
    fn index_und_ort() {
        // Koronar: Spalten nach links, Zeilen nach unten (fußwärts), Schichten nach vorn oder hinten
        let l: Vec<Lage> = (0..3).map(|i| Lage { ort: [10.0, 20.0 + 4.0 * i as f64, 30.0], rechts: [1.0, 0.0, 0.0], unten: [0.0, 0.0, -1.0] }).collect();
        let (f, achsen, d) = raster(&l).unwrap();
        assert_eq!((f, achsen[2]), (vec![0, 1, 2], [0.0, 1.0, 0.0]));
        let g = Gitter { ort: l[0].ort, achsen, schritt: [2.0, 3.0, d] };
        assert_eq!(g.ort([1.0, 2.0, 1.0]), [12.0, 24.0, 24.0]);
        assert_eq!(g.index([12.0, 24.0, 24.0]), [1.0, 2.0, 1.0]);
        assert!((g.ml() - 0.024).abs() < 1e-12);
    }
}
