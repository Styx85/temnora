//! Fenster von Hand eingeben: Mitte und Breite wie in der Radiologie üblich, für PET und Szintigrafie untere und obere Grenze
use crate::bild::Fenster;
use crate::zahlen::Zeichen;
use adw::prelude::*;

/// Zwei Zahlenfelder; `fenster` ist None, solange die Eingabe keinen Bereich ergibt
#[derive(Clone)]
pub struct Grenzen {
    pub kasten: gtk::Box,
    von: gtk::Entry,
    bis: gtk::Entry,
    zeichen: Zeichen,
    mitte_breite: bool,
}

impl Grenzen {
    pub fn neu(ist: Option<Fenster>, mitte_breite: bool) -> Self {
        let zeichen = Zeichen::system();
        let feld = |titel: &str, wert: Option<f64>| {
            let e = gtk::Entry::builder().width_chars(7).max_width_chars(9).hexpand(true).tooltip_text(titel).input_purpose(gtk::InputPurpose::Number).build();
            if let Some(w) = wert {
                e.set_text(&zeichen.text(w, if w.abs() >= 1000.0 { 0 } else if w.abs() >= 1.0 { 3 } else { 6 }));
            }
            e
        };
        let kasten = gtk::Box::builder().spacing(6).build();
        let schild = |t: &str| kasten.append(&gtk::Label::new(Some(t)));
        let (von, bis) = if mitte_breite {
            (feld("Mitte (Center, Level)", ist.map(|f| f.mitte)), feld("Breite (Width)", ist.map(|f| f.breite)))
        } else {
            (feld("Untere Grenze", ist.map(|f| f.unten())), feld("Obere Grenze", ist.map(|f| f.oben())))
        };
        if mitte_breite {
            schild("Mitte");
        }
        kasten.append(&von);
        schild(if mitte_breite { "Breite" } else { "bis" });
        kasten.append(&bis);
        Grenzen { kasten, von, bis, zeichen, mitte_breite }
    }

    pub fn fenster(&self) -> Option<Fenster> {
        aus_text(&self.von.text(), &self.bis.text(), &self.zeichen, self.mitte_breite)
    }

    /// Bei jeder Änderung: Ist die Eingabe brauchbar?
    pub fn bei_aenderung(&self, f: impl Fn(bool) + Clone + 'static) {
        for e in [&self.von, &self.bis] {
            let (g, f) = (self.schwach(), f.clone());
            e.connect_changed(move |_| {
                if let Some(g) = g() {
                    f(g.fenster().is_some());
                }
            });
        }
    }

    /// Eingabetaste in einem der Felder
    pub fn bei_eingabe(&self, f: impl Fn(Fenster) + Clone + 'static) {
        for e in [&self.von, &self.bis] {
            let (g, f) = (self.schwach(), f.clone());
            e.connect_activate(move |_| {
                if let Some(x) = g().and_then(|g| g.fenster()) {
                    f(x);
                }
            });
        }
    }

    /// Die Felder dürfen sich nicht über ihre eigenen Rückrufe am Leben halten
    pub fn schwach(&self) -> impl Fn() -> Option<Grenzen> + 'static {
        let (k, v, b, zeichen) = (self.kasten.downgrade(), self.von.downgrade(), self.bis.downgrade(), self.zeichen);
        let mitte_breite = self.mitte_breite;
        move || Some(Grenzen { kasten: k.upgrade()?, von: v.upgrade()?, bis: b.upgrade()?, zeichen, mitte_breite })
    }
}

pub(crate) fn zahl_mit_vorzeichen(s: &str, z: &Zeichen) -> Option<f64> {
    let s = s.trim();
    let (minus, s) = s.strip_prefix(['-', '−']).map_or((false, s), |s| (true, s));
    z.lies(s).ok().map(|v| if minus { -v } else { v })
}

fn aus_text(a: &str, b: &str, z: &Zeichen, mitte_breite: bool) -> Option<Fenster> {
    let (a, b) = (zahl_mit_vorzeichen(a, z)?, zahl_mit_vorzeichen(b, z)?);
    let f = if mitte_breite { Fenster { mitte: a, breite: b } } else { Fenster { mitte: (a + b) / 2.0, breite: b - a } };
    (a.is_finite() && b.is_finite() && f.breite >= 1e-6).then_some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_ein_echter_bereich_gilt() {
        let z = Zeichen { dezimal: ',', gruppe: Some('.') };
        assert_eq!(aus_text("0,5", "10,5", &z, false), Some(Fenster { mitte: 5.5, breite: 10.0 }));
        assert_eq!(aus_text("-150", "250", &z, false), Some(Fenster { mitte: 50.0, breite: 400.0 }));
        for (a, b) in [("5", "5"), ("6", "5"), ("", "5"), ("a", "5"), ("0", "")] {
            assert_eq!(aus_text(a, b, &z, false), None, "{a} bis {b}");
        }
        assert_eq!(aus_text("-600", "1.500", &z, true), Some(Fenster { mitte: -600.0, breite: 1500.0 }));
        for (a, b) in [("40", "0"), ("40", "-400"), ("", "400"), ("40", "")] {
            assert_eq!(aus_text(a, b, &z, true), None, "Mitte {a}, Breite {b}");
        }
    }
}
