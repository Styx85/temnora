//! Messkugeln in den drei Ebenen: dieselben wie im Einzelbild, das sie verwahrt und misst.
use super::*;
use crate::ansicht::GEAENDERT;
use crate::ansicht::kugeln::{beschreibe, schnitt};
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
            let bild = self.felder[i].bild.borrow();
            let s = &bild.as_ref()?.0;
            let (x, y) = self.im_bild(i, s, p);
            q.aendere_kugeln(serie, |k| {
                k.push(Kugel { mitte: s.ort_von(x, y), radius: 0.0 });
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

    /// Löscht, was in der Ebene unter dem Zeiger zu sehen ist; Zahl der gelöschten Kugeln
    pub(super) fn loesche_kugeln(&self, i: usize) -> usize {
        self.griff.set(None);
        let Some((q, serie)) = self.quelle.upgrade().and_then(|q| q.gezeigte_serie().map(|s| (q, s.1))) else { return 0 };
        self.obj().queue_draw();
        q.aendere_kugeln(serie, |k| {
            let vorher = k.len();
            k.retain(|k| self.kugelkreis(i, k).is_none());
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
