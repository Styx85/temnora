//! Messkugeln in den Feldern. Sie gehören zu einer Serie (in der Fusion dem PET), liegen im Patienten und erscheinen
//! deshalb in jedem Feld mit demselben Bezugssystem; die Bildansicht verwahrt sie.
use super::*;
use crate::ansicht::kugeln::{Ergebnis, beschreibe, schnitt};
use crate::strecken::{self, Schicht, Strecke};
use crate::voi::{Abgrenzung, Kugel, messe};
use std::sync::Weak;

#[derive(Clone, Copy)]
enum Griff {
    /// Halbmesser ändern
    Groesse,
    /// Verschieben, mit dem Ort beim Drücken
    Mitte(V3),
}

struct Gemessen {
    serie: usize,
    /// Andere PET-Angaben bedeuten ein neues Volumen und neue Werte
    volumen: Weak<Volumen>,
    kugel: Kugel,
    art: Abgrenzung,
    ergebnis: Ergebnis,
}

#[derive(Default)]
pub struct Stand {
    /// Serie und Nummer der gegriffenen Kugel
    griff: Cell<Option<(usize, usize, Griff)>>,
    ergebnisse: RefCell<Vec<Gemessen>>,
    rechnet: Cell<bool>,
    /// Strecke, die gerade gezogen wird
    strecke: Cell<Option<Strecke>>,
}

impl Innen {
    /// Serien, deren Kugeln in diesem Feld am richtigen Ort liegen
    fn kugelserien(&self, i: usize) -> Vec<usize> {
        let (felder, serien) = (self.felder.borrow(), self.serien.borrow());
        let Some(hier) = felder.get(i).map(|f| f.serie.get()) else { return Vec::new() };
        let mut alle: Vec<usize> = self.gruppe(i).into_iter().flat_map(|j| felder[j].inhalte().map(|f| f.serie.get()).collect::<Vec<_>>()).collect();
        alle.retain(|s| *s == hier || gleicher_bezug(&serien, hier, *s));
        alle.sort_unstable();
        alle.dedup();
        alle
    }

    /// Ebene, die gerade zu sehen ist: ein Ort darin und die Blickrichtung; bei der MIP gibt es keine Tiefe
    fn ebene(&self, i: usize) -> Option<(V3, V3)> {
        let felder = self.felder.borrow();
        let f = felder.get(i)?;
        let [r, u] = f.achsen();
        let ort = f.bild.borrow().as_ref().map(|b| b.0.ort)?;
        Some((ort, kreuz(r, u)))
    }

    /// Mitte auf der Fläche, Halbmesser im Bild in mm und Abstand von der Ebene; None: dort nicht zu sehen
    fn kugelkreis(&self, i: usize, k: &Kugel) -> Option<(Punkt, f64, f64)> {
        let mitte = self.auf_flaeche(i, k.mitte)?;
        if self.felder.borrow().get(i)?.ist_mip() {
            return Some((mitte, k.radius, 0.0));
        }
        let (ort, n) = self.ebene(i)?;
        let tiefe = skalar(k.mitte, n) - skalar(ort, n);
        Some((mitte, schnitt(k, tiefe)?, tiefe))
    }

    /// Ort unter einer Stelle, genau in der gezeigten Schicht: Der gewählte Ort kann bis zu einer halben daneben liegen
    fn in_schicht(&self, i: usize, p: Punkt) -> Option<V3> {
        let (ort, (eben, n)) = (self.ort_bei(i, p)?, self.ebene(i)?);
        let weg = skalar(eben, n) - skalar(ort, n);
        Some(std::array::from_fn(|k| ort[k] + n[k] * weg))
    }

    /// Seitlich genau die Stelle, in der Tiefe der Bildpunkt, von dem das Maximum stammt
    fn in_mip(&self, i: usize, p: Punkt) -> Option<V3> {
        let (ort, herd) = (self.ort_bei(i, p)?, self.treffer(i, p)?);
        let [r, u] = self.felder.borrow().get(i)?.achsen();
        let n = kreuz(r, u);
        let weg = skalar(herd, n) - skalar(ort, n);
        Some(std::array::from_fn(|k| ort[k] + n[k] * weg))
    }

    fn schicht(&self, i: usize) -> Option<Schicht> {
        let (ort, normale) = self.ebene(i)?;
        let felder = self.felder.borrow();
        let f = felder.get(i).filter(|f| !f.ist_mip())?;
        Some(Schicht { ort, normale, halb: schichtabstand(&*f.volumen()?, normale) / 2.0 })
    }

    pub(super) fn strecke_beginnt(&self, i: usize, p: Punkt) {
        let felder = self.felder.borrow();
        // In der Projektion der MIP wären Strecken zu kurz
        let neu = felder.get(i).filter(|f| !f.ist_mip()).and_then(|f| Some(Strecke { serie: f.serie.get(), enden: [self.in_schicht(i, p)?; 2], projektion: false }));
        self.kugeln.strecke.set(neu);
    }

    pub(super) fn strecke_gezogen(&self, i: usize, p: Punkt) {
        if let (Some(mut s), Some(ort)) = (self.kugeln.strecke.get(), self.in_schicht(i, p)) {
            s.enden[1] = ort;
            self.kugeln.strecke.set(self.eben(i, &s).then_some(s));
            self.obj().queue_draw();
        }
    }

    /// Wer beim Ziehen blättert, misst sonst über zwei Schichten
    fn eben(&self, i: usize, s: &Strecke) -> bool {
        self.ebene(i).is_some_and(|(ort, n)| s.in_ebene(ort, n))
    }

    /// Angefangenes gehört zu den alten Bildern
    pub(super) fn vergiss_angefangenes(&self) {
        self.kugeln.strecke.set(None);
        self.kugeln.griff.set(None);
    }

    pub(super) fn strecke_fertig(&self, i: usize) {
        if let (Some(s), Some(q)) = (self.kugeln.strecke.take().filter(|s| s.mm() >= 1.0 && self.eben(i, s)), self.quelle.upgrade()) {
            q.aendere_strecken(|alle| alle.push(s));
        }
        self.obj().queue_draw();
    }

    fn strecken_hier(&self, i: usize, alle: Vec<Strecke>) -> Vec<Strecke> {
        let (Some(schicht), serien) = (self.schicht(i), self.kugelserien(i)) else { return Vec::new() };
        alle.into_iter().filter(|s| serien.contains(&s.serie) && s.liegt_in(&schicht)).collect()
    }

    pub(super) fn zeichne_strecken(&self, s: &gtk::Snapshot, i: usize) {
        let Some(q) = self.quelle.upgrade() else { return };
        let mut alle = q.strecken();
        alle.extend(self.kugeln.strecke.get());
        for x in self.strecken_hier(i, alle) {
            if let (Some(a), Some(b)) = (self.auf_flaeche(i, x.enden[0]), self.auf_flaeche(i, x.enden[1])) {
                strecken::zeichne(&*self.obj(), s, [a, b], &x.text(), self.flaeche(i));
            }
        }
    }

    /// Drücken: Rand einer Kugel greifen, sonst ihr Inneres, sonst eine neue anlegen
    pub(super) fn kugel_beginnt(&self, i: usize, p: Punkt) {
        self.kugeln.griff.set(None);
        let (Some(q), Some((_, je))) = (self.quelle.upgrade(), self.ausschnitt(i)) else { return };
        let alle = self.kugelserien(i).into_iter().flat_map(|s| q.kugeln_von(s).into_iter().enumerate().map(move |(n, k)| (s, n, k)));
        let treffer = alle.collect::<Vec<_>>().into_iter().rev().find_map(|(s, n, k)| {
            let (m, r, _) = self.kugelkreis(i, &k)?;
            let (d, r) = ((p.0 - m.0).hypot(p.1 - m.1), r * je);
            if (d - r).abs() <= 6.0 && r > 12.0 {
                Some((s, n, Griff::Groesse))
            } else {
                (d < r).then_some((s, n, Griff::Mitte(k.mitte)))
            }
        });
        let neu = || {
            let felder = self.felder.borrow();
            let f = felder.get(i)?;
            let serie = f.oberster().serie.get();
            // Ein PET ohne gemeinsames Bezugssystem ist nicht zu sehen, also auch nicht zu messen
            if serie != f.serie.get() && !gleicher_bezug(&self.serien.borrow(), f.serie.get(), serie) {
                return None;
            }
            f.oberster().volumen()?;
            let mitte = if f.ist_mip() { self.in_mip(i, p)? } else { self.in_schicht(i, p)? };
            q.aendere_kugeln(serie, |k| {
                k.push(Kugel { mitte, radius: 0.0 });
                Some((serie, k.len() - 1, Griff::Groesse))
            })
        };
        self.kugeln.griff.set(treffer.or_else(neu));
        self.obj().queue_draw();
    }

    /// `p`: Zeiger, `weg`: seit dem Drücken
    pub(super) fn kugel_gezogen(&self, i: usize, p: Punkt, weg: Punkt) {
        let (Some((s, n, griff)), Some(q), Some((_, je))) = (self.kugeln.griff.get(), self.quelle.upgrade(), self.ausschnitt(i)) else { return };
        let Some([r, u]) = self.felder.borrow().get(i).map(|f| f.achsen()) else { return };
        let Some(mut k) = q.kugeln_von(s).get(n).copied() else { return };
        match griff {
            Griff::Mitte(vorher) => k.mitte = std::array::from_fn(|a| vorher[a] + (r[a] * weg.0 + u[a] * weg.1) / je),
            Griff::Groesse => {
                let Some(m) = self.auf_flaeche(i, k.mitte) else { return };
                let tiefe = match self.ebene(i) {
                    Some((ort, n)) if !self.felder.borrow()[i].ist_mip() => skalar(k.mitte, n) - skalar(ort, n),
                    _ => 0.0,
                };
                k.radius = ((p.0 - m.0).hypot(p.1 - m.1) / je).hypot(tiefe);
            }
        }
        q.aendere_kugeln(s, |alle| alle[n] = k);
        self.obj().queue_draw();
    }

    pub(super) fn kugel_fertig(&self, i: usize) {
        let (Some((s, n, griff)), Some(q)) = (self.kugeln.griff.take(), self.quelle.upgrade()) else { return };
        // In der MIP ist die Tiefe nicht zu sehen: Nach dem Verschieben gilt die des Maximums an der neuen Stelle, sonst
        // läge der Kreis auf einem Herd und die Kugel weit davor oder dahinter
        if let Griff::Mitte(vorher) = griff
            && self.felder.borrow().get(i).is_some_and(|f| f.ist_mip())
            && let Some(k) = q.kugeln_von(s).get(n).filter(|k| k.mitte != vorher)
        {
            let neu = self.auf_flaeche(i, k.mitte).and_then(|p| self.in_mip(i, p)).unwrap_or(vorher);
            q.aendere_kugeln(s, |alle| alle[n].mitte = neu);
        }
        // Ein Klick ohne Ziehen ist keine Kugel
        q.aendere_kugeln(s, |k| k.retain(|k| k.radius >= 1.0));
        self.obj().queue_draw();
    }

    /// Löscht, was im Feld zu sehen ist; in der MIP nichts, dort liegt alles übereinander. Zahl der gelöschten Messungen
    pub(super) fn loesche_messungen(&self, i: usize) -> usize {
        self.kugeln.griff.set(None);
        let Some(q) = self.quelle.upgrade().filter(|_| self.felder.borrow().get(i).is_some_and(|f| !f.ist_mip())) else { return 0 };
        let (Some((_, je)), flaeche) = (self.ausschnitt(i), self.flaeche(i)) else { return 0 };
        let weg = |s: usize| {
            q.aendere_kugeln(s, |k| {
                let vorher = k.len();
                k.retain(|k| !self.kugelkreis(i, k).is_some_and(|(m, r, _)| strecken::in_flaeche([m, m], r * je, flaeche)));
                vorher - k.len()
            })
        };
        let kugeln: usize = self.kugelserien(i).into_iter().map(weg).sum();
        let mut weg = self.strecken_hier(i, q.strecken());
        weg.retain(|s| matches!(s.enden.map(|e| self.auf_flaeche(i, e)), [Some(a), Some(b)] if strecken::in_flaeche([a, b], 0.0, flaeche)));
        q.aendere_strecken(|alle| alle.retain(|s| !weg.contains(s)));
        let n = kugeln + weg.len();
        self.obj().queue_draw();
        n
    }

    fn volumen_von(&self, serie: usize) -> Option<Arc<Volumen>> {
        self.felder.borrow().iter().flat_map(Feld::inhalte).find(|f| f.serie.get() == serie).and_then(|f| f.volumen())
    }

    pub(super) fn kugel_ergebnis(&self, serie: usize, k: &Kugel) -> Option<Ergebnis> {
        let (v, art) = (self.volumen_von(serie)?, self.quelle.upgrade()?.abgrenzung(serie));
        let e = self.kugeln.ergebnisse.borrow();
        e.iter().find(|e| e.serie == serie && e.kugel == *k && e.art == art && std::ptr::eq(e.volumen.as_ptr(), Arc::as_ptr(&v))).map(|e| e.ergebnis.clone())
    }

    /// Rechnet fehlende Ergebnisse neben der Oberfläche. Beim Zeichnen gerufen: So fehlt nach keiner Änderung etwas
    fn miss_kugeln(&self, alle: &[(usize, Kugel)]) {
        if self.kugeln.rechnet.get() || self.kugeln.griff.get().is_some() {
            return;
        }
        let Some(q) = self.quelle.upgrade() else { return };
        let fehlt: Vec<_> = alle.iter().filter(|(s, k)| self.kugel_ergebnis(*s, k).is_none()).filter_map(|(s, k)| Some((*s, *k, self.volumen_von(*s)?, q.abgrenzung(*s)))).collect();
        if fehlt.is_empty() {
            return;
        }
        self.kugeln.ergebnisse.borrow_mut().retain(|e| e.volumen.strong_count() > 0 && alle.contains(&(e.serie, e.kugel)));
        self.kugeln.rechnet.set(true);
        let schwach = self.obj().downgrade();
        glib::spawn_future_local(async move {
            let wer: Vec<_> = fehlt.iter().map(|(s, k, v, art)| (*s, *k, Arc::downgrade(v), *art)).collect();
            let r = gio::spawn_blocking(move || fehlt.into_iter().map(|(_, k, v, art)| messe(&v, k, art)).collect::<Vec<_>>()).await;
            crate::vorrat::raeume();
            let Some(o) = schwach.upgrade() else { return };
            let ich = o.imp();
            ich.kugeln.rechnet.set(false);
            let r = r.unwrap_or_else(|_| wer.iter().map(|_| Err("Messung fehlgeschlagen".into())).collect());
            ich.kugeln.ergebnisse.borrow_mut().extend(wer.into_iter().zip(r).map(|((serie, kugel, volumen, art), ergebnis)| Gemessen { serie, volumen, kugel, art, ergebnis }));
            o.queue_draw();
        });
    }

    pub(super) fn kugeln_messen(&self) {
        let Some(q) = self.quelle.upgrade() else { return };
        let mut serien: Vec<usize> = self.felder.borrow().iter().flat_map(Feld::inhalte).map(|f| f.serie.get()).collect();
        serien.sort_unstable();
        serien.dedup();
        let alle: Vec<_> = serien.into_iter().flat_map(|s| q.kugeln_von(s).into_iter().map(move |k| (s, k))).collect();
        if !alle.is_empty() {
            self.miss_kugeln(&alle);
        }
    }

    pub(super) fn zeichne_kugeln(&self, s: &gtk::Snapshot, i: usize) {
        let (Some(q), Some((_, je))) = (self.quelle.upgrade(), self.ausschnitt(i)) else { return };
        let farbe = gdk::RGBA::new(0.3, 0.8, 1.0, 1.0);
        let felder = self.felder.borrow();
        let (mip, oben) = (felder[i].ist_mip(), felder[i].oberster().serie.get());
        // Zahlen stehen dort, wo die gemessene Serie zu sehen ist; in der MIP nur, wenn kein anderes Feld die Kugel zeigt
        let sonst = |serie: usize, k: &Kugel| felder.iter().enumerate().any(|(j, f)| self.zu_sehen(j) && !f.ist_mip() && f.oberster().serie.get() == serie && self.kugelkreis(j, k).is_some());
        let (l, o, b, h) = self.flaeche(i);
        for serie in self.kugelserien(i) {
            for (n, k) in q.kugeln_von(serie).into_iter().enumerate() {
                let Some((m, r, _)) = self.kugelkreis(i, &k) else { continue };
                let (x, y, r) = (m.0 as f32, m.1 as f32, (r * je) as f32);
                let pfad = gsk::PathBuilder::new();
                pfad.add_circle(&graphene::Point::new(x, y), r);
                let pfad = pfad.to_path();
                s.append_stroke(&pfad, &gsk::Stroke::new(3.5), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.6));
                s.append_stroke(&pfad, &gsk::Stroke::new(1.5), &farbe);
                if serie != oben || mip && sonst(serie, &k) {
                    continue;
                }
                let gegriffen = self.kugeln.griff.get().is_some_and(|g| (g.0, g.1) == (serie, n));
                let text = match self.kugel_ergebnis(serie, &k) {
                    _ if gegriffen => format!("Ø {} mm", komma(2.0 * k.radius, 1)),
                    Some(Ok(m)) => {
                        let v = self.volumen_von(serie);
                        let mut t = beschreibe(&m, v.as_ref().map_or("", |v| &v.einheit), q.abgrenzung(serie));
                        if m.suv && q.eigene_von(serie).aendert_suv() {
                            t += &format!("\n{GEAENDERT}");
                        }
                        t
                    }
                    Some(Err(e)) => e,
                    None if self.volumen_von(serie).is_none() => "Ohne Messwert: Bilder nicht geladen".into(),
                    None => "misst …".into(),
                };
                let p = self.obj().create_pango_layout(Some(&text));
                // Neben die Kugel, aber nie aus dem Feld hinaus
                let (tw, th) = p.pixel_size();
                let (tw, th, links, oben, rechts, unten) = (tw as f32, th as f32, l as f32 + 4.0, o as f32 + 4.0, (l + b) as f32 - 4.0, (o + h) as f32 - 4.0);
                let tx = if x + r + 10.0 + tw <= rechts { x + r + 10.0 } else { x - r - 10.0 - tw };
                let ty = (y - th / 2.0).min(unten - th).max(oben);
                crate::ansicht::schriftzug(s, &p, tx.max(links), ty, &farbe);
            }
        }
    }

    /// Alle Kugeln der gezeigten Serien, für Prüfungen
    pub(super) fn alle_kugeln(&self) -> Vec<(usize, Kugel, Option<Ergebnis>)> {
        let Some(q) = self.quelle.upgrade() else { return Vec::new() };
        let n = self.felder.borrow().len();
        let mut serien: Vec<usize> = (0..n).flat_map(|i| self.kugelserien(i)).collect();
        serien.sort_unstable();
        serien.dedup();
        serien.into_iter().flat_map(|s| q.kugeln_von(s).into_iter().map(move |k| (s, k))).map(|(s, k)| (s, k, self.kugel_ergebnis(s, &k))).collect()
    }
}
