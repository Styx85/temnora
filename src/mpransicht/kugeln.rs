//! Messkugeln in den drei Ebenen: dieselben wie im Einzelbild, das sie verwahrt und misst.
use super::*;
use crate::ansicht::GEAENDERT;
use crate::ansicht::kugeln::{beschreibe, schnitt};
use crate::strecken::{self, Schicht, Strecke};
use crate::voi::Kugel;

#[derive(Clone, Copy)]
pub enum Griff {
    /// Halbmesser der Kugel mit dieser Nummer ändern
    Groesse(usize),
    /// Verschieben, mit dem Ort beim Drücken
    Mitte(usize, V3),
}

impl Innen {
    /// Mitte auf der Fläche, Halbmesser im Bild in mm und Abstand von der Ebene; None: dort nicht zu sehen
    fn kugelkreis(&self, i: usize, k: &Kugel) -> Option<(Punkt, f64, f64)> {
        let bild = self.felder[i].bild.borrow();
        let s = &bild.as_ref()?.0;
        let n = s.normale();
        let tiefe = skalar(k.mitte, n) - skalar(s.ort, n);
        Some((self.auf_flaeche(i, s, k.mitte), schnitt(k, tiefe)?, tiefe))
    }

    fn je_mm(&self, i: usize) -> Option<f64> {
        self.felder[i].bild.borrow().as_ref().map(|b| self.abbildung(i, &b.0).2)
    }

    fn in_schicht(&self, i: usize, p: Punkt) -> Option<V3> {
        let bild = self.felder[i].bild.borrow();
        let s = &bild.as_ref()?.0;
        let (x, y) = self.im_bild(i, s, p);
        Some(s.ort_von(x, y))
    }

    /// In einer dicken Schicht als MIP oder MinIP der Ort, dessen Wert hier zu sehen ist; sonst der Ort selbst
    fn extrem(&self, i: usize, ort: V3) -> V3 {
        let (bild, v) = (self.felder[i].bild.borrow(), self.volumen.borrow());
        let (Some((s, _)), Some(v)) = (bild.as_ref(), v.as_ref()) else { return ort };
        if s.dicke <= 0.0 || s.art == Art::Mittel {
            return ort;
        }
        let (n, schritt) = (s.normale(), v.gitter.schritt.iter().copied().fold(f64::INFINITY, f64::min) / 2.0);
        let weit = (s.dicke / 2.0 / schritt).floor() as i64;
        let faktoren = Self::faktoren(v);
        let wert = |t: i64| {
            let o: V3 = std::array::from_fn(|k| ort[k] + n[k] * t as f64 * schritt);
            let x = v.gitter.index(o).map(f64::round);
            let innen = (0..3).all(|k| x[k] >= 0.0 && x[k] < v.masse[k] as f64);
            let w = innen.then(|| v.wert(x.map(|x| x as usize))).flatten()? * faktoren.map_or(1.0, |f| f[x[2] as usize]);
            Some((if s.art == Art::Max { w } else { -w }, o))
        };
        // Bei gleichen Werten der nächste an der Mitte
        let mut wege: Vec<i64> = (-weit..=weit).collect();
        wege.sort_by_key(|t| t.abs());
        let bester = wege.into_iter().filter_map(wert).reduce(|a, b| if b.0 > a.0 { b } else { a });
        bester.map_or(ort, |b| b.1)
    }

    fn schicht(&self, i: usize) -> Option<Schicht> {
        let (bild, v) = (self.felder[i].bild.borrow(), self.volumen.borrow());
        let (s, v) = (&bild.as_ref()?.0, v.as_ref()?);
        Some(Schicht { ort: s.ort, normale: s.normale(), halb: v.gitter.schritt[self.blaetterachse(v, i)].max(s.dicke) / 2.0 })
    }

    pub(super) fn strecke_beginnt(&self, i: usize, p: Punkt) {
        let serie = self.quelle.upgrade().and_then(|q| q.gezeigte_serie()).map(|s| s.1);
        // Bis 5 mm fällt die Tiefe kaum ins Gewicht: 30 mm wären höchstens 30,4
        let dick = self.felder[i].bild.borrow().as_ref().is_some_and(|b| b.0.dicke > 5.0);
        self.strecke.set(serie.zip(self.in_schicht(i, p)).map(|(serie, ort)| Strecke { serie, enden: [ort; 2], projektion: dick }));
    }

    pub(super) fn strecke_gezogen(&self, i: usize, p: Punkt) {
        if let (Some(mut s), Some(ort)) = (self.strecke.get(), self.in_schicht(i, p)) {
            s.enden[1] = ort;
            self.strecke.set(self.eben(i, &s).then_some(s));
            self.obj().queue_draw();
        }
    }

    /// Wer beim Ziehen blättert oder dreht, misst sonst über zwei Schichten
    fn eben(&self, i: usize, s: &Strecke) -> bool {
        self.felder[i].bild.borrow().as_ref().is_some_and(|b| s.in_ebene(b.0.ort, b.0.normale()))
    }

    pub(super) fn strecke_fertig(&self, i: usize) {
        if let (Some(s), Some(q)) = (self.strecke.take().filter(|s| s.mm() >= 1.0 && self.eben(i, s)), self.quelle.upgrade()) {
            q.aendere_strecken(|alle| alle.push(s));
        }
        self.obj().queue_draw();
    }

    fn strecken_hier(&self, i: usize, q: &Ansicht) -> Vec<Strecke> {
        let (Some(schicht), Some(serie)) = (self.schicht(i), q.gezeigte_serie().map(|s| s.1)) else { return Vec::new() };
        q.strecken().into_iter().chain(self.strecke.get()).filter(|s| s.serie == serie && s.liegt_in(&schicht)).collect()
    }

    pub(super) fn zeichne_strecken(&self, s: &gtk::Snapshot, i: usize, flaeche: (f64, f64, f64, f64), q: &Ansicht) {
        for x in self.strecken_hier(i, q) {
            if let Some((schnitt, _)) = &*self.felder[i].bild.borrow() {
                strecken::zeichne(&*self.obj(), s, x.enden.map(|e| self.auf_flaeche(i, schnitt, e)), &x.text(), flaeche);
            }
        }
    }

    pub(super) fn kugel_beginnt(&self, i: usize, p: Punkt) {
        self.griff.set(None);
        let (Some(q), Some(je)) = (self.quelle.upgrade(), self.je_mm(i)) else { return };
        let Some(serie) = q.gezeigte_serie().map(|s| s.1) else { return };
        let treffer = q.kugeln_von(serie).iter().enumerate().rev().find_map(|(n, k)| {
            let (m, r, _) = self.kugelkreis(i, k)?;
            let (d, r) = ((p.0 - m.0).hypot(p.1 - m.1), r * je);
            if (d - r).abs() <= 6.0 && r > 12.0 { Some(Griff::Groesse(n)) } else { (d < r).then_some(Griff::Mitte(n, k.mitte)) }
        });
        let neu = || {
            let mitte = self.extrem(i, self.in_schicht(i, p)?);
            q.aendere_kugeln(serie, |k| {
                k.push(Kugel { mitte, radius: 0.0 });
                Some(Griff::Groesse(k.len() - 1))
            })
        };
        self.griff.set(treffer.or_else(neu));
        self.obj().queue_draw();
    }

    /// `p`: Zeiger, `weg`: seit dem Drücken
    pub(super) fn kugel_gezogen(&self, i: usize, p: Punkt, weg: Punkt) {
        let (Some(griff), Some(q), Some(je)) = (self.griff.get(), self.quelle.upgrade(), self.je_mm(i)) else { return };
        let Some(serie) = q.gezeigte_serie().map(|s| s.1) else { return };
        let (Griff::Groesse(n) | Griff::Mitte(n, _)) = griff;
        let Some(mut k) = q.kugeln_von(serie).get(n).copied() else { return };
        {
            let bild = self.felder[i].bild.borrow();
            let Some((s, _)) = bild.as_ref() else { return };
            match griff {
                Griff::Mitte(_, vorher) => k.mitte = std::array::from_fn(|a| vorher[a] + (s.rechts[a] * weg.0 + s.unten[a] * weg.1) / je),
                Griff::Groesse(_) => {
                    let m = self.auf_flaeche(i, s, k.mitte);
                    let tiefe = skalar(k.mitte, s.normale()) - skalar(s.ort, s.normale());
                    k.radius = ((p.0 - m.0).hypot(p.1 - m.1) / je).hypot(tiefe);
                }
            }
        }
        q.aendere_kugeln(serie, |alle| alle[n] = k);
        self.obj().queue_draw();
    }

    pub(super) fn kugel_fertig(&self) {
        if let (Some(_), Some(q)) = (self.griff.take(), self.quelle.upgrade()) {
            q.kugeln_fertig();
            self.obj().queue_draw();
        }
    }

    /// Löscht, was in der Ebene unter dem Zeiger zu sehen ist; Zahl der gelöschten Messungen
    pub(super) fn loesche_messungen(&self, i: usize) -> usize {
        self.griff.set(None);
        let Some((q, serie)) = self.quelle.upgrade().and_then(|q| q.gezeigte_serie().map(|s| (q, s.1))) else { return 0 };
        self.obj().queue_draw();
        let (Some(je), flaeche) = (self.je_mm(i), self.flaechen()[i]) else { return 0 };
        let mut weg = self.strecken_hier(i, &q);
        weg.retain(|s| self.felder[i].bild.borrow().as_ref().is_some_and(|b| strecken::in_flaeche(s.enden.map(|e| self.auf_flaeche(i, &b.0, e)), 0.0, flaeche)));
        q.aendere_strecken(|alle| alle.retain(|s| !weg.contains(s)));
        weg.len()
            + q.aendere_kugeln(serie, |k| {
                let vorher = k.len();
                k.retain(|k| !self.kugelkreis(i, k).is_some_and(|(m, r, _)| strecken::in_flaeche([m, m], r * je, flaeche)));
                vorher - k.len()
            })
    }

    pub(super) fn zeichne_kugeln(&self, s: &gtk::Snapshot, i: usize, flaeche: (f64, f64, f64, f64), q: &Ansicht) {
        let (Some(je), Some(serie)) = (self.je_mm(i), q.gezeigte_serie().map(|s| s.1)) else { return };
        let farbe = gdk::RGBA::new(0.3, 0.8, 1.0, 1.0);
        for (n, (k, ergebnis)) in q.kugel_ergebnisse().into_iter().enumerate() {
            let Some((m, r, _)) = self.kugelkreis(i, &k) else { continue };
            let (x, y, r) = (m.0 as f32, m.1 as f32, (r * je) as f32);
            let pfad = gsk::PathBuilder::new();
            pfad.add_circle(&graphene::Point::new(x, y), r);
            let pfad = pfad.to_path();
            s.append_stroke(&pfad, &gsk::Stroke::new(3.5), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.6));
            s.append_stroke(&pfad, &gsk::Stroke::new(1.5), &farbe);
            // Zahlen nur einmal, in der ersten Ebene, die diese Kugel schneidet
            if (0..i).any(|j| self.gross.get().is_none() && self.kugelkreis(j, &k).is_some()) {
                continue;
            }
            let gegriffen = matches!(self.griff.get(), Some(Griff::Groesse(g) | Griff::Mitte(g, _)) if g == n);
            let text = match ergebnis {
                _ if gegriffen => format!("Ø {} mm", komma(2.0 * k.radius, 1)),
                Some(Ok(m)) => {
                    let v = self.volumen.borrow();
                    let mut t = beschreibe(&m, v.as_ref().map_or("", |v| &v.einheit), q.abgrenzung(serie));
                    if m.suv && q.eigene_von(serie).aendert_suv() {
                        t += &format!("\n{GEAENDERT}");
                    }
                    t
                }
                Some(Err(e)) => e,
                None => "misst …".into(),
            };
            let p = self.obj().create_pango_layout(Some(&text));
            let (tw, th) = p.pixel_size();
            let (l, o, b, h) = flaeche;
            let (tw, th, links, oben, rechts, unten) = (tw as f32, th as f32, l as f32 + 4.0, o as f32 + 4.0, (l + b) as f32 - 4.0, (o + h) as f32 - 4.0);
            let tx = if x + r + 10.0 + tw <= rechts { x + r + 10.0 } else { x - r - 10.0 - tw };
            schriftzug(s, &p, tx.max(links), (y - th / 2.0).min(unten - th).max(oben), &farbe);
        }
    }
}
