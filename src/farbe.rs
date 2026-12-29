//! Farbtabellen für Messwerte. Sie ändern nur die Anzeige, nie die Werte.
use crate::bild::Fenster;
use crate::farbtabellen;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Farbe {
    #[default]
    Grau,
    /// „Hot Iron“ aus DICOM PS3.6, Anhang B.1.1 (UID 1.2.840.10008.1.5.1): schwarz, rot, gelb, weiß
    Glut,
    /// „Hot Metal Blue“: schwarz, blau, rot, gelb, weiß
    Stahl,
    /// „PET“: schwarz, grün, blau, violett, orange, weiß
    Pet,
    /// „PET 20 Step“: 20 feste Stufen
    Stufen,
    Fruehling,
    Sommer,
    Herbst,
    Winter,
    /// Eigene Festlegung: schwarz, violett, blau, türkis, grün, gelb, rot, weiß
    Regenbogen,
    /// Eigene Festlegung: blau, türkis, grün, gelb, rot
    Spektrum,
}

impl Farbe {
    /// Mit englischem Namen aus DICOM PS3.6, Anhang B.1; die Regenbogen sind nicht genormt und hier selbst festgelegt
    pub const ALLE: [(&'static str, &'static str, Farbe); 11] = [
        ("grau", "Grau", Farbe::Grau),
        ("glut", "Hot Iron", Farbe::Glut),
        ("stahl", "Hot Metal Blue", Farbe::Stahl),
        ("pet", "PET", Farbe::Pet),
        ("stufen", "PET 20 Step", Farbe::Stufen),
        ("fruehling", "Spring", Farbe::Fruehling),
        ("sommer", "Summer", Farbe::Sommer),
        ("herbst", "Fall", Farbe::Herbst),
        ("winter", "Winter", Farbe::Winter),
        ("regenbogen", "Regenbogen", Farbe::Regenbogen),
        ("spektrum", "Regenbogen ohne Schwarz und Weiß", Farbe::Spektrum),
    ];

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
            Farbe::Stahl => aus_hex(farbtabellen::HOT_METAL_BLUE, stufe),
            Farbe::Pet => aus_hex(farbtabellen::PET, stufe),
            Farbe::Stufen => farbtabellen::PET_20.iter().rev().find(|x| x.0 <= stufe).map_or([0; 3], |x| x.1),
            // Im Standard als Strecken angegeben
            Farbe::Fruehling => [255, stufe, 255 - stufe],
            Farbe::Sommer => [0, 255 - ((i * 127 + 127) / 255) as u8, (2 * (i - 128)).clamp(0, 254) as u8],
            Farbe::Herbst => [255, 255 - stufe, 0],
            Farbe::Winter => [(i - 128).clamp(0, 127) as u8, stufe, 255 - ((i * 127 + 127) / 255) as u8],
            Farbe::Regenbogen => strecken([[0, 0, 0], [128, 0, 192], [0, 0, 255], [0, 255, 255], [0, 255, 0], [255, 255, 0], [255, 0, 0], [255, 255, 255]], stufe),
            Farbe::Spektrum => strecken([[0, 0, 255], [0, 255, 255], [0, 255, 0], [255, 255, 0], [255, 0, 0]], stufe),
        }
    }
}

/// Gleich lange Strecken zwischen den Farben
fn strecken<const N: usize>(farben: [[u8; 3]; N], stufe: u8) -> [u8; 3] {
    let t = stufe as f64 / 255.0 * (N - 1) as f64;
    let i = (t as usize).min(N - 2);
    std::array::from_fn(|k| (farben[i][k] as f64 + (farben[i + 1][k] as f64 - farben[i][k] as f64) * (t - i as f64)).round() as u8)
}

fn aus_hex(tabelle: &str, stufe: u8) -> [u8; 3] {
    let i = stufe as usize * 6;
    [0, 2, 4].map(|k| u8::from_str_radix(&tabelle[i + k..i + k + 2], 16).unwrap_or(0))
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

    /// Einträge aus PS3.6, Tabellen B.1.2.2-2 bis B.1.8.2-2; dazwischen an den Knicken
    #[test]
    fn tabellen_wie_im_standard() {
        assert_eq!((farbtabellen::PET.len(), farbtabellen::HOT_METAL_BLUE.len()), (1536, 1536));
        for (farbe, i, soll) in [
            (Farbe::Pet, 1, [0, 2, 1]),
            (Farbe::Pet, 63, [0, 128, 125]),
            (Farbe::Pet, 128, [128, 0, 255]),
            (Farbe::Pet, 192, [255, 128, 0]),
            (Farbe::Pet, 255, [255, 255, 255]),
            (Farbe::Stahl, 85, [0, 0, 167]),
            (Farbe::Stahl, 102, [50, 0, 200]),
            (Farbe::Stahl, 153, [190, 64, 0]),
            (Farbe::Stahl, 170, [255, 96, 0]),
            (Farbe::Stahl, 254, [255, 253, 252]),
            (Farbe::Stufen, 12, [0, 0, 0]),
            (Farbe::Stufen, 13, [96, 0, 80]),
            (Farbe::Stufen, 242, [255, 0, 0]),
            (Farbe::Stufen, 243, [255, 255, 255]),
            (Farbe::Fruehling, 0, [255, 0, 255]),
            (Farbe::Fruehling, 255, [255, 255, 0]),
            (Farbe::Sommer, 0, [0, 255, 0]),
            (Farbe::Sommer, 255, [0, 128, 254]),
            (Farbe::Herbst, 0, [255, 255, 0]),
            (Farbe::Herbst, 255, [255, 0, 0]),
            (Farbe::Winter, 0, [0, 0, 255]),
            (Farbe::Winter, 255, [127, 255, 128]),
            // Nicht aus dem Standard
            (Farbe::Regenbogen, 0, [0, 0, 0]),
            (Farbe::Regenbogen, 255, [255, 255, 255]),
            (Farbe::Spektrum, 0, [0, 0, 255]),
            (Farbe::Spektrum, 255, [255, 0, 0]),
        ] {
            assert_eq!(farbe.rgb(i), soll, "{farbe:?} {i}");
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
