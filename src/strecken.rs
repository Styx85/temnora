//! Strecken im Patienten, gemessen in den Feldern und den drei Ebenen. Beide Enden liegen in einer Ebene; zu sehen ist
//! eine Strecke nur dort, wo beide Enden in der gezeigten Schicht liegen. Eine schräg dazu liegende erschiene sonst kürzer.
use crate::ansicht::{komma, schriftzug};
use crate::geometrie::{V3, skalar};
use gtk::prelude::*;
use gtk::{gdk, graphene, gsk};

type Punkt = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strecke {
    /// Serie, in der gemessen wurde; ihr Bezugssystem gilt
    pub serie: usize,
    pub enden: [V3; 2],
    /// In einer dicken Schicht gemessen: Was zu sehen ist, kann in verschiedener Tiefe liegen, der Abstand also größer sein
    pub projektion: bool,
}

/// Gezeigte Schicht: ein Ort darin, Blickrichtung und halbe Dicke in mm
#[derive(Debug, Clone, Copy)]
pub struct Schicht {
    pub ort: V3,
    pub normale: V3,
    pub halb: f64,
}

impl Strecke {
    pub fn mm(&self) -> f64 {
        let [a, b] = self.enden;
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
    }

    /// Gehören beide Enden genau zur gezeigten Ebene? Nach dem Blättern beim Ziehen nicht mehr
    pub fn in_ebene(&self, ort: V3, normale: V3) -> bool {
        self.enden.iter().all(|e| (skalar(*e, normale) - skalar(ort, normale)).abs() < 0.01)
    }

    pub fn text(&self) -> String {
        format!("{} mm{}", komma(self.mm(), 1), if self.projektion { " in der Projektion" } else { "" })
    }

    pub fn liegt_in(&self, s: &Schicht) -> bool {
        self.enden.iter().all(|e| (skalar(*e, s.normale) - skalar(s.ort, s.normale)).abs() <= s.halb + 1e-3)
    }
}

/// Liegt etwas zwischen diesen Ecken (mit `rand` darum) in der Fläche? Was nicht zu sehen ist, löscht die Taste nicht
pub fn in_flaeche([a, b]: [Punkt; 2], rand: f64, (l, o, br, h): (f64, f64, f64, f64)) -> bool {
    a.0.min(b.0) - rand < l + br && a.0.max(b.0) + rand > l && a.1.min(b.1) - rand < o + h && a.1.max(b.1) + rand > o
}

/// `flaeche`: links, oben, Breite, Höhe; die Zahl bleibt darin
pub fn zeichne(o: &impl IsA<gtk::Widget>, s: &gtk::Snapshot, [a, b]: [Punkt; 2], text: &str, flaeche: (f64, f64, f64, f64)) {
    let farbe = gdk::RGBA::new(0.3, 1.0, 0.5, 1.0);
    let [a, b] = [a, b].map(|p| graphene::Point::new(p.0 as f32, p.1 as f32));
    let pfad = gsk::PathBuilder::new();
    pfad.move_to(a.x(), a.y());
    pfad.line_to(b.x(), b.y());
    pfad.add_circle(&a, 3.0);
    pfad.add_circle(&b, 3.0);
    let pfad = pfad.to_path();
    s.append_stroke(&pfad, &gsk::Stroke::new(3.5), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.6));
    s.append_stroke(&pfad, &gsk::Stroke::new(1.5), &farbe);
    let p = o.create_pango_layout(Some(text));
    let ((tw, th), (l, ob, br, h)) = (p.pixel_size(), flaeche);
    let x = (b.x() + 8.0).min((l + br) as f32 - tw as f32 - 4.0).max(l as f32 + 4.0);
    let y = (b.y() + 4.0).min((ob + h) as f32 - th as f32 - 4.0).max(ob as f32 + 4.0);
    schriftzug(s, &p, x, y, &farbe);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laenge_und_sichtbarkeit() {
        let s = Strecke { serie: 0, enden: [[0.0, 0.0, 10.0], [30.0, 40.0, 10.0]], projektion: false };
        assert_eq!(s.mm(), 50.0);
        assert_eq!((s.text().as_str(), Strecke { projektion: true, ..s }.text().as_str()), ("50,0 mm", "50,0 mm in der Projektion"));
        // Beim Ziehen geblättert: Ein Ende liegt noch in der alten Schicht
        let (z, zwei) = ([0.0, 0.0, 1.0], Strecke { enden: [[0.0, 0.0, 10.0], [10.0, 0.0, 20.0]], ..s });
        assert!(s.in_ebene([5.0, 5.0, 10.0], z) && !s.in_ebene([5.0, 5.0, 15.0], z));
        assert!(!zwei.in_ebene([0.0, 0.0, 10.0], z) && !zwei.in_ebene([0.0, 0.0, 20.0], z));
        let axial = |z: f64| Schicht { ort: [5.0, 5.0, z], normale: [0.0, 0.0, 1.0], halb: 2.5 };
        assert!(s.liegt_in(&axial(10.0)) && s.liegt_in(&axial(12.5)));
        assert!(!s.liegt_in(&axial(13.0)));
        // Quer zur Strecke: Dort wäre sie verkürzt
        assert!(!s.liegt_in(&Schicht { ort: [0.0, 0.0, 10.0], normale: [0.0, 1.0, 0.0], halb: 2.5 }));
    }
}
