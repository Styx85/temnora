//! Drehen in Vierteln und Spiegeln des Einzelbilds. Gerechnet wird nur die Darstellung: Messwerte, Orte und Längen
//! bleiben in Bildkoordinaten.

pub type Punkt = (f64, f64);

/// Zeilen der Matrix Bild → Bildschirm; genau eine Zahl je Zeile ist ±1
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drehung([[i8; 2]; 2]);

impl Default for Drehung {
    fn default() -> Self {
        Drehung([[1, 0], [0, 1]])
    }
}

impl Drehung {
    /// Weitere Änderung, so wie das Bild gerade zu sehen ist
    pub fn danach(self, d: Drehung) -> Self {
        let (a, b) = (d.0, self.0);
        Drehung(std::array::from_fn(|z| std::array::from_fn(|s| a[z][0] * b[0][s] + a[z][1] * b[1][s])))
    }

    /// Im Uhrzeigersinn; y zeigt auf dem Bildschirm nach unten
    pub const RECHTS: Drehung = Drehung([[0, -1], [1, 0]]);
    pub const LINKS: Drehung = Drehung([[0, 1], [-1, 0]]);
    /// Links und rechts vertauschen
    pub const WAAGERECHT: Drehung = Drehung([[-1, 0], [0, 1]]);
    /// Oben und unten vertauschen
    pub const SENKRECHT: Drehung = Drehung([[1, 0], [0, -1]]);

    pub fn an(self, p: Punkt) -> Punkt {
        let m = self.0.map(|z| z.map(f64::from));
        (m[0][0] * p.0 + m[0][1] * p.1, m[1][0] * p.0 + m[1][1] * p.1)
    }

    pub fn zurueck(self, p: Punkt) -> Punkt {
        let m = self.0;
        Drehung([[m[0][0], m[1][0]], [m[0][1], m[1][1]]]).an(p)
    }

    pub fn gespiegelt(self) -> bool {
        let m = self.0;
        m[0][0] * m[1][1] - m[0][1] * m[1][0] < 0
    }

    /// Breite und Höhe eines Rechtecks nach der Drehung
    pub fn masse(self, (b, h): Punkt) -> Punkt {
        if self.0[0][0] == 0 { (h, b) } else { (b, h) }
    }

    /// Angaben an den Bildrändern (links, rechts, oben, unten) so, wie die Ränder jetzt liegen
    pub fn raender<T: Clone>(self, r: [T; 4]) -> [T; 4] {
        let rand = |nach: Punkt| {
            let (x, y) = self.zurueck(nach);
            let i = if x < -0.5 { 0 } else if x > 0.5 { 1 } else if y < 0.0 { 2 } else { 3 };
            r[i].clone()
        };
        [rand((-1.0, 0.0)), rand((1.0, 0.0)), rand((0.0, -1.0)), rand((0.0, 1.0))]
    }

    /// Grad im Uhrzeigersinn, bei gespiegelten Bildern nach dem Spiegeln von links nach rechts
    pub fn grad(self) -> u32 {
        // Wohin „unten im Bild“ zeigt; das Spiegeln von links nach rechts ändert daran nichts
        match self.an((0.0, 1.0)) {
            (_, y) if y > 0.5 => 0,
            (x, _) if x < -0.5 => 90,
            (_, y) if y < -0.5 => 180,
            _ => 270,
        }
    }

    /// Kennzeichnung im Bild, None: wie aufgenommen
    pub fn text(self) -> Option<String> {
        match (self.gespiegelt(), self.grad()) {
            (false, 0) => None,
            (false, g) => Some(format!("Bild um {g}° gedreht")),
            (true, 0) => Some("Bild gespiegelt".into()),
            (true, g) => Some(format!("Bild gespiegelt und um {g}° gedreht")),
        }
    }
}

/// Bild → Fläche
#[derive(Debug, Clone, Copy)]
pub struct Abbildung {
    pub drehung: Drehung,
    /// Bildschirmpunkte je Bildpunkt entlang der Zeile und der Spalte
    pub skala: Punkt,
    /// Mitte des Bildes auf der Fläche und in Bildpunkten
    pub mitte: Punkt,
    pub bildmitte: Punkt,
}

impl Abbildung {
    pub fn hin(&self, p: Punkt) -> Punkt {
        let (x, y) = self.drehung.an(((p.0 - self.bildmitte.0) * self.skala.0, (p.1 - self.bildmitte.1) * self.skala.1));
        (self.mitte.0 + x, self.mitte.1 + y)
    }

    pub fn zurueck(&self, p: Punkt) -> Punkt {
        let (x, y) = self.drehung.zurueck((p.0 - self.mitte.0, p.1 - self.mitte.1));
        (self.bildmitte.0 + x / self.skala.0, self.bildmitte.1 + y / self.skala.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ränder eines axialen Bildes: links steht rechts vom Patienten
    const AXIAL: [&str; 4] = ["R", "L", "A", "P"];

    #[test]
    fn raender_folgen_dem_bild() {
        let d = Drehung::default();
        assert_eq!(d.raender(AXIAL), AXIAL);
        // Nach rechts gedreht kommt die linke Kante nach oben
        assert_eq!(d.danach(Drehung::RECHTS).raender(AXIAL), ["P", "A", "R", "L"]);
        assert_eq!(d.danach(Drehung::LINKS).raender(AXIAL), ["A", "P", "L", "R"]);
        assert_eq!(d.danach(Drehung::WAAGERECHT).raender(AXIAL), ["L", "R", "A", "P"]);
        assert_eq!(d.danach(Drehung::SENKRECHT).raender(AXIAL), ["R", "L", "P", "A"]);
        // Spiegeln wirkt auf das gedrehte Bild, wie es zu sehen ist
        assert_eq!(d.danach(Drehung::RECHTS).danach(Drehung::WAAGERECHT).raender(AXIAL), ["A", "P", "R", "L"]);
    }

    #[test]
    fn kennzeichnung() {
        let d = Drehung::default();
        assert_eq!(d.text(), None);
        let r = d.danach(Drehung::RECHTS);
        assert_eq!(r.text().as_deref(), Some("Bild um 90° gedreht"));
        assert_eq!(r.danach(Drehung::RECHTS).grad(), 180);
        assert_eq!(d.danach(Drehung::LINKS).grad(), 270);
        assert_eq!(r.danach(Drehung::LINKS), d);
        assert_eq!(d.danach(Drehung::WAAGERECHT).text().as_deref(), Some("Bild gespiegelt"));
        // Beide Spiegelungen zusammen sind eine halbe Drehung, keine Spiegelung
        assert_eq!(d.danach(Drehung::WAAGERECHT).danach(Drehung::SENKRECHT).text().as_deref(), Some("Bild um 180° gedreht"));
    }

    #[test]
    fn hin_und_zurueck() {
        for schritte in [vec![], vec![Drehung::RECHTS], vec![Drehung::LINKS, Drehung::SENKRECHT], vec![Drehung::WAAGERECHT]] {
            let drehung = schritte.into_iter().fold(Drehung::default(), Drehung::danach);
            let a = Abbildung { drehung, skala: (2.0, 3.0), mitte: (100.0, 50.0), bildmitte: (8.0, 4.0) };
            let p = a.zurueck(a.hin((3.0, 7.0)));
            assert!((p.0 - 3.0).abs() < 1e-9 && (p.1 - 7.0).abs() < 1e-9);
        }
        // Nach rechts gedreht liegt die linke obere Bildecke rechts oben
        let a = Abbildung { drehung: Drehung::RECHTS, skala: (2.0, 3.0), mitte: (100.0, 50.0), bildmitte: (8.0, 4.0) };
        assert_eq!(a.hin((0.0, 0.0)), (112.0, 34.0));
        assert_eq!(Drehung::RECHTS.masse((16.0, 24.0)), (24.0, 16.0));
    }
}
