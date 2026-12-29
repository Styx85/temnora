//! Farbtabellen für Messwerte. Sie ändern nur die Anzeige, nie die Werte.
use crate::bild::Fenster;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Farbe {
    #[default]
    Grau,
    /// „Hot Iron“ aus DICOM PS3.6, Anhang B.1.1 (UID 1.2.840.10008.1.5.1): schwarz, rot, gelb, weiß
    Glut,
}

impl Farbe {
    pub const ALLE: [(&'static str, &'static str, Farbe); 2] = [("grau", "Grau", Farbe::Grau), ("glut", "Glut (Hot Iron)", Farbe::Glut)];

    pub fn aus(id: &str) -> Option<Self> {
        Self::ALLE.iter().find(|x| x.0 == id).map(|x| x.2)
    }

    pub fn rgb(self, stufe: u8) -> [u8; 3] {
        let i = stufe as i32;
        match self {
            Farbe::Grau => [stufe; 3],
            Farbe::Glut => {
                let gruen = if i == 255 { 255 } else { 2 * (i - 128) };
                [2 * i, gruen, 4 * (i - 191)].map(|x| x.clamp(0, 255) as u8)
            }
        }
    }
}

/// Anteil des Fensters, über den eine Überlagerung von durchsichtig auf voll geht
const ANLAUF: f64 = 0.2;

/// Farbpunkte (RGBA) zu Messwerten. Eine Überlagerung ist an der unteren Fenstergrenze durchsichtig und nimmt über das
/// untere Fünftel des Fensters zu, damit das Bild darunter sichtbar bleibt. Wo nichts gemessen ist, ist sie immer durchsichtig.
pub fn faerbe(werte: &[f32], f: Fenster, umgekehrt: bool, farbe: Farbe, ueberlagert: bool) -> Vec<u8> {
    let tabelle: Vec<[u8; 3]> = (0..=255u8).map(|i| farbe.rgb(if umgekehrt { 255 - i } else { i })).collect();
    let unten = f.mitte - f.breite / 2.0;
    werte
        .iter()
        .flat_map(|w| {
            if !w.is_finite() {
                return [0, 0, 0, if ueberlagert { 0 } else { 255 }];
            }
            let t = ((*w as f64 - unten) / f.breite).clamp(0.0, 1.0);
            let [r, g, b] = tabelle[(t * 255.0).round() as usize];
            [r, g, b, if ueberlagert { ((t / ANLAUF).min(1.0) * 255.0).round() as u8 } else { 255 }]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_iron_wie_im_standard() {
        // Einträge aus PS3.6, Tabelle B.1.1.2-2
        for (i, soll) in [
            (0, [0, 0, 0]),
            (1, [2, 0, 0]),
            (64, [128, 0, 0]),
            (127, [254, 0, 0]),
            (128, [255, 0, 0]),
            (129, [255, 2, 0]),
            (160, [255, 64, 0]),
            (191, [255, 126, 0]),
            (192, [255, 128, 4]),
            (224, [255, 192, 132]),
            (254, [255, 252, 252]),
            (255, [255, 255, 255]),
        ] {
            assert_eq!(Farbe::Glut.rgb(i), soll, "Eintrag {i}");
        }
    }

    #[test]
    fn durchsichtig_nur_unten_und_ohne_messwert() {
        let f = Fenster { mitte: 2.5, breite: 5.0 };
        let b = faerbe(&[-1.0, 0.0, 0.5, 1.0, 5.0, 99.0, f32::NAN], f, false, Farbe::Glut, true);
        assert_eq!(b.chunks(4).map(|p| p[3]).collect::<Vec<_>>(), [0, 0, 128, 255, 255, 255, 0]);
        assert_eq!(b[16..19], [255, 255, 255]);
        let b = faerbe(&[0.0, 5.0, f32::NAN], f, true, Farbe::Grau, false);
        assert_eq!(b, [255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
    }
}
