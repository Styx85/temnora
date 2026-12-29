//! Messkugeln in der Bildfläche: setzen, verschieben, rechnen lassen und anzeigen.
//! Kugeln liegen im Patienten und erscheinen deshalb in jeder Schicht, die sie schneiden.
use super::*;
use crate::geometrie::{V3, skalar};
use crate::voi::{Abgrenzung, Kugel, Messung, messe};
use crate::volumen::Volumen;

pub type Ergebnis = Result<Messung, String>;

#[derive(Default)]
enum Laden {
    #[default]
    Nicht,
    Laeuft,
    Fertig(Arc<Volumen>),
    Fehler(String),
}

#[derive(Clone, Copy)]
enum Griff {
    /// Halbmesser der Kugel mit dieser Nummer ändern
    Groesse(usize),
    /// Verschieben, mit dem Abstand vom Zeiger zur Mitte
    Mitte(usize, V3),
}

pub struct Stand {
    je_serie: RefCell<HashMap<usize, Vec<Kugel>>>,
    /// Ergebnisse mit den Kugeln und der Abgrenzung, zu denen sie gehören
    ergebnisse: RefCell<Vec<(Kugel, Abgrenzung, Ergebnis)>>,
    laden: RefCell<Laden>,
    /// Wartet auf das Volumen; Abbrechen beendet auch das Laden, wenn es sonst niemand braucht
    wartet: RefCell<Option<glib::JoinHandle<()>>>,
    art: Cell<Abgrenzung>,
    rechnet: Cell<bool>,
    griff: Cell<Option<Griff>>,
    /// Auch ohne Kugeln laden, z. B. für die MPR
    gewuenscht: Cell<bool>,
}

impl Default for Stand {
    fn default() -> Self {
        Stand {
            je_serie: RefCell::default(),
            ergebnisse: RefCell::default(),
            laden: RefCell::default(),
            wartet: RefCell::default(),
            art: Cell::new(Abgrenzung::Alles),
            rechnet: Cell::default(),
            griff: Cell::default(),
            gewuenscht: Cell::default(),
        }
    }
}

/// Lage des gezeigten Bildes: Umrechnung zwischen Bildkoordinaten und Patient
struct Ebene {
    lage: crate::geometrie::Lage,
    /// Abstand der Spalten und der Zeilen in mm
    schritt: (f64, f64),
}

impl Ebene {
    fn von(b: &Bild) -> Option<Self> {
        let (zeilen, spalten) = b.abstand.filter(|_| !b.am_detektor)?;
        Some(Ebene { lage: b.lage?, schritt: (spalten, zeilen) })
    }

    /// Bildkoordinate 0,5 ist die Mitte des ersten Bildpunkts, dort liegt der Ort des Bildes
    fn ort(&self, p: Punkt) -> V3 {
        let (x, y) = ((p.0 - 0.5) * self.schritt.0, (p.1 - 0.5) * self.schritt.1);
        std::array::from_fn(|i| self.lage.ort[i] + self.lage.rechts[i] * x + self.lage.unten[i] * y)
    }

    /// Bildkoordinate und Abstand von der Ebene in mm
    fn punkt(&self, o: V3) -> (Punkt, f64) {
        let d: V3 = std::array::from_fn(|i| o[i] - self.lage.ort[i]);
        let x = skalar(d, self.lage.rechts) / self.schritt.0 + 0.5;
        let y = skalar(d, self.lage.unten) / self.schritt.1 + 0.5;
        ((x, y), skalar(d, self.lage.normale()))
    }
}

fn abstand(a: V3, b: V3) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// Halbmesser des Kreises, in dem die Kugel die Ebene schneidet
pub(crate) fn schnitt(k: &Kugel, tiefe: f64) -> Option<f64> {
    let q = k.radius * k.radius - tiefe * tiefe;
    (q > 0.0).then(|| q.sqrt())
}

pub(crate) fn beschreibe(m: &Messung, einheit: &str, art: Abgrenzung) -> String {
    let mut z = Vec::new();
    if m.suv {
        z.push(format!("SUVmax {}", komma(m.max, 2)));
        z.push(format!("SUVmean {}", komma(m.mittel, 2)));
        z.push(match &m.peak {
            Ok(p) if p.am_rand => format!("SUVpeak {} (am Rand heißer)", komma(p.wert, 2)),
            Ok(p) => format!("SUVpeak {}", komma(p.wert, 2)),
            Err(e) => format!("SUVpeak: {e}"),
        });
    } else {
        z.push(format!("Max {} · Min {} {einheit}", zahl(m.max), zahl(m.min)));
        z.push(format!("Mittel {} {einheit}", zahl(m.mittel)));
    }
    z.push(format!("Volumen {} ml", komma(m.ml, if m.ml < 10.0 { 2 } else { 1 })));
    if let Some(t) = m.tlg {
        z.push(format!("TLG {}", komma(t, 1)));
    }
    match art {
        Abgrenzung::Alles => {}
        Abgrenzung::Anteil(a) => z.push(format!("ab {} % vom Maximum", zahl(a * 100.0))),
        Abgrenzung::Suv(s) => z.push(format!("ab SUV {}", zahl(s))),
    }
    if m.gebiete > 1 {
        z.push(format!("{} getrennte Gebiete zusammen", m.gebiete));
    }
    if m.punkte < 50 {
        z.push(format!("Volumen ungenau: nur {} Bildpunkte", m.punkte));
    }
    if m.abgeschnitten {
        z.push("Kugel ragt aus den Bildern heraus".into());
    }
    if m.ohne_wert > 0 {
        z.push("Teile der Kugel ohne Messwerte".into());
    }
    z.join("\n")
}

impl Innen {
    fn kugeln_hier(&self) -> Vec<Kugel> {
        self.serie.get().and_then(|s| self.kugeln.je_serie.borrow().get(&s).cloned()).unwrap_or_default()
    }

    pub(super) fn kugel_ergebnisse(&self) -> Vec<(Kugel, Option<Ergebnis>)> {
        let (e, art) = (self.kugeln.ergebnisse.borrow(), self.art_hier());
        let suche = |k: &Kugel| e.iter().find(|x| x.0 == *k && x.1 == art).map(|x| x.2.clone());
        self.kugeln_hier().into_iter().map(|k| (k, suche(&k))).collect()
    }

    /// Beim Wechsel der Serie: Speicher freigeben, laufendes Laden beenden
    pub(super) fn kugeln_serie_gewechselt(&self) {
        let k = &self.kugeln;
        if let Some(w) = k.wartet.take() {
            w.abort();
        }
        k.laden.replace(Laden::Nicht);
        k.ergebnisse.borrow_mut().clear();
        k.griff.set(None);
        if k.gewuenscht.get() || !self.kugeln_hier().is_empty() {
            self.lade_volumen();
        }
    }

    pub(super) fn kugeln_von(&self, serie: usize) -> Vec<Kugel> {
        self.kugeln.je_serie.borrow().get(&serie).cloned().unwrap_or_default()
    }

    pub(super) fn alle_kugeln(&self) -> HashMap<usize, Vec<Kugel>> {
        self.kugeln.je_serie.borrow().clone()
    }

    pub(super) fn kugel_loslassen(&self) {
        self.kugeln.griff.set(None);
    }

    pub(super) fn aendere_kugeln<R>(&self, serie: usize, f: impl FnOnce(&mut Vec<Kugel>) -> R) -> R {
        f(self.kugeln.je_serie.borrow_mut().entry(serie).or_default())
    }

    /// Ein Anteil vom Maximum oder eine SUV-Schwelle hat bei HU keinen Sinn: Im CT zählt immer die ganze Kugel
    pub(super) fn abgrenzung(&self, serie: usize) -> Abgrenzung {
        let ct = self.serien.borrow().get(serie).is_some_and(|s| s.modalitaet == "CT");
        if ct { Abgrenzung::Alles } else { self.kugeln.art.get() }
    }

    fn art_hier(&self) -> Abgrenzung {
        self.serie.get().map_or(Abgrenzung::Alles, |s| self.abgrenzung(s))
    }

    pub(super) fn verlange_volumen(&self, an: bool) {
        self.kugeln.gewuenscht.set(an);
        if an && matches!(*self.kugeln.laden.borrow(), Laden::Nicht) {
            self.lade_volumen();
        }
    }

    pub(super) fn volumenstand(&self) -> Volumenstand {
        match &*self.kugeln.laden.borrow() {
            Laden::Nicht | Laden::Laeuft => Volumenstand::Laedt,
            Laden::Fertig(v) => Volumenstand::Da(v.clone()),
            Laden::Fehler(e) => Volumenstand::Fehler(e.clone()),
        }
    }

    pub(super) fn kugeln_vergessen(&self) {
        self.kugeln.je_serie.borrow_mut().clear();
        self.kugeln_serie_gewechselt();
    }

    pub(super) fn loesche_kugeln(&self) {
        let bild = self.bild.borrow();
        let (Some(e), Some(s)) = (bild.as_deref().and_then(Ebene::von), self.serie.get()) else { return };
        if let Some(k) = self.kugeln.je_serie.borrow_mut().get_mut(&s) {
            k.retain(|k| schnitt(k, e.punkt(k.mitte).1).is_none());
        }
        self.kugeln.griff.set(None);
    }

    pub(super) fn setze_abgrenzung(&self, a: Abgrenzung) {
        self.kugeln.art.set(a);
        self.miss_kugeln();
        self.melde();
    }

    fn lade_volumen(&self) {
        let k = &self.kugeln;
        let Some(serie) = self.serie.get() else { return };
        let (serien, eigene) = (self.serien.borrow().clone(), self.eigene.borrow().get(&serie).copied().unwrap_or_default());
        k.laden.replace(Laden::Laeuft);
        let schwach = self.obj().downgrade();
        let wartet = glib::spawn_future_local(async move {
            let r = crate::vorrat::hole(&serien, serie, eigene).await;
            let Some(a) = schwach.upgrade() else { return };
            let i = a.imp();
            // Ab hier ist nichts mehr abzubrechen
            i.kugeln.wartet.take();
            i.kugeln.laden.replace(match r {
                Ok(v) => Laden::Fertig(v),
                Err(e) => Laden::Fehler(e),
            });
            i.melde();
            i.miss_kugeln();
        });
        if let Some(alt) = k.wartet.replace(Some(wartet)) {
            alt.abort();
        }
    }

    /// Rechnet neben der Oberfläche; Ergebnisse überholter Kugeln werden nie angezeigt
    pub(super) fn miss_kugeln(&self) {
        self.obj().queue_draw();
        let kugeln = self.kugeln_hier();
        if kugeln.is_empty() || self.kugeln.rechnet.get() {
            return;
        }
        let v = match &*self.kugeln.laden.borrow() {
            Laden::Fertig(v) => v.clone(),
            Laden::Nicht => return drop(glib::idle_add_local_once(glib::clone!(#[weak(rename_to = a)] self.obj(), move || {
                if matches!(*a.imp().kugeln.laden.borrow(), Laden::Nicht) {
                    a.imp().lade_volumen();
                }
            }))),
            _ => return,
        };
        let art = self.art_hier();
        self.kugeln.rechnet.set(true);
        let (schwach, w) = (self.obj().downgrade(), v.clone());
        glib::spawn_future_local(async move {
            let gemessen = kugeln.clone();
            let r = gio::spawn_blocking(move || kugeln.into_iter().map(|k| (k, art, messe(&w, k, art))).collect::<Vec<_>>()).await;
            let Some(a) = schwach.upgrade() else { return };
            let i = a.imp();
            i.kugeln.rechnet.set(false);
            let gleich = matches!(&*i.kugeln.laden.borrow(), Laden::Fertig(x) if Arc::ptr_eq(x, &v));
            if gleich {
                i.kugeln.ergebnisse.replace(
                    r.unwrap_or_else(|_| gemessen.iter().map(|k| (*k, art, Err("Messung fehlgeschlagen".into()))).collect()),
                );
            }
            // Inzwischen geändert: noch einmal
            if !gleich || i.kugeln_hier() != gemessen || i.art_hier() != art {
                i.miss_kugeln();
            }
            // Die drei Ebenen zeigen das Ergebnis auch
            i.melde();
            a.queue_draw();
        });
    }

    /// Drücken: Rand einer Kugel greifen, sonst ihr Inneres, sonst eine neue anlegen
    pub(super) fn kugel_beginnt(&self, p: Punkt) {
        self.obj().halte_film_an();
        let bild = self.bild.borrow();
        let (Some(s), Some(q), Some(sx)) = (self.serie.get(), self.ins_bild(p), self.abbildung().map(|a| a.skala.0)) else { return };
        let Some(e) = bild.as_deref().and_then(Ebene::von) else { return };
        let ort = e.ort(q);
        let je_mm = sx / e.schritt.0;
        let mut alle = self.kugeln.je_serie.borrow_mut();
        let k = alle.entry(s).or_default();
        // Abstand vom Zeiger zur Mitte in der Bildebene, von oben liegender zu unten liegender Kugel
        let treffer = k.iter().enumerate().rev().find_map(|(i, k)| {
            let tiefe = e.punkt(k.mitte).1;
            let r = schnitt(k, tiefe)?;
            let d = (abstand(ort, k.mitte).powi(2) - tiefe * tiefe).max(0.0).sqrt();
            let rand = (d - r).abs() * je_mm <= 6.0 && r * je_mm > 12.0;
            if rand {
                Some(Griff::Groesse(i))
            } else {
                (d < r).then(|| Griff::Mitte(i, std::array::from_fn(|a| k.mitte[a] - ort[a])))
            }
        });
        self.kugeln.griff.set(Some(treffer.unwrap_or_else(|| {
            k.push(Kugel { mitte: ort, radius: 0.0 });
            Griff::Groesse(k.len() - 1)
        })));
    }

    pub(super) fn kugel_gezogen(&self, p: Punkt) {
        let bild = self.bild.borrow();
        let (Some(s), Some(q), Some(g)) = (self.serie.get(), self.ins_bild(p), self.kugeln.griff.get()) else { return };
        let Some(e) = bild.as_deref().and_then(Ebene::von) else { return };
        let ort = e.ort(q);
        let (Griff::Groesse(i) | Griff::Mitte(i, _)) = g;
        if let Some(k) = self.kugeln.je_serie.borrow_mut().get_mut(&s).and_then(|k| k.get_mut(i)) {
            match g {
                Griff::Groesse(_) => k.radius = abstand(ort, k.mitte),
                Griff::Mitte(_, d) => k.mitte = std::array::from_fn(|a| ort[a] + d[a]),
            }
        }
        self.obj().queue_draw();
    }

    pub(super) fn kugel_fertig(&self) {
        if self.kugeln.griff.take().is_none() {
            return;
        }
        if let Some(k) = self.serie.get().and_then(|s| self.kugeln.je_serie.borrow_mut().get_mut(&s).map(std::mem::take)) {
            // Ein Klick ohne Ziehen ist keine Kugel
            let k = k.into_iter().filter(|k| k.radius >= 1.0).collect();
            self.kugeln.je_serie.borrow_mut().insert(self.serie.get().unwrap_or(0), k);
        }
        self.miss_kugeln();
    }

    /// Warum das Werkzeug hier nicht geht; steht im Bild
    pub(super) fn kugel_hinweis(&self) -> Option<String> {
        if self.werkzeug.get() != Werkzeug::Kugel && self.kugeln_hier().is_empty() {
            return None;
        }
        let bild = self.bild.borrow();
        if Ebene::von(bild.as_deref()?).is_none() {
            return Some("Messkugel geht hier nicht: Lage oder Abstand der Bildpunkte fehlt".into());
        }
        match &*self.kugeln.laden.borrow() {
            Laden::Fehler(e) => Some(format!("Messkugel geht hier nicht: {e}")),
            _ => None,
        }
    }

    pub(super) fn zeichne_kugeln(&self, s: &gtk::Snapshot, b: &Bild, ab: &crate::drehung::Abbildung) {
        let Some(e) = Ebene::von(b) else { return };
        let farbe = gdk::RGBA::new(0.3, 0.8, 1.0, 1.0);
        let laedt = matches!(&*self.kugeln.laden.borrow(), Laden::Laeuft | Laden::Nicht);
        let fehler = matches!(&*self.kugeln.laden.borrow(), Laden::Fehler(_));
        for (k, erg) in self.kugel_ergebnisse() {
            let ((x, y), tiefe) = e.punkt(k.mitte);
            let Some(r) = schnitt(&k, tiefe) else { continue };
            let m = ab.hin((x, y));
            let (x, y, r) = (m.0 as f32, m.1 as f32, (r / e.schritt.0 * ab.skala.0) as f32);
            let pfad = gsk::PathBuilder::new();
            pfad.add_circle(&graphene::Point::new(x, y), r);
            let pfad = pfad.to_path();
            s.append_stroke(&pfad, &gsk::Stroke::new(3.5), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.6));
            s.append_stroke(&pfad, &gsk::Stroke::new(1.5), &farbe);
            let text = match erg {
                _ if self.kugeln.griff.get().is_some() => format!("Ø {} mm", komma(2.0 * k.radius, 1)),
                Some(Ok(m)) => {
                    let mut t = beschreibe(&m, &b.einheit, self.art_hier());
                    if m.suv && self.angaben_geaendert() {
                        t += &format!("\n{GEAENDERT}");
                    }
                    t
                }
                Some(Err(e)) => e,
                None if fehler => continue,
                None if laedt => "Bilder werden geladen …".into(),
                None => "misst …".into(),
            };
            let p = self.obj().create_pango_layout(Some(&text));
            // Neben die Kugel, aber nie aus der Fläche hinaus
            let (tw, th) = p.pixel_size();
            let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
            let tx = if x + r + 10.0 + tw as f32 <= w { x + r + 10.0 } else { x - r - 10.0 - tw as f32 };
            let ty = (y - th as f32 / 2.0).min(h - th as f32 - 4.0).max(4.0);
            schriftzug(s, &p, tx.max(4.0), ty, &farbe);
        }
    }
}
