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

/// Um wie viel feiner ein grobes Bild gerechnet wird, wenn ein Bildpunkt so breit auf dem Schirm steht. Den Rest der
/// Vergrößerung macht die Grafikkarte; dann liegen benachbarte Werte schon so eng, dass keine falschen Farben entstehen.
pub fn feinheit(breite_am_schirm: f64, [b, h]: [usize; 2]) -> usize {
    let k = if breite_am_schirm < 1.5 { 1 } else if breite_am_schirm < 3.0 { 2 } else { 4 };
    if b * h * k * k > 4_000_000 { 1 } else { k }
}

/// `k`-fach feineres Bild, nur für die Anzeige. Kubisch (Catmull und Rom), aber nie über oder unter den beiden Werten,
/// zwischen denen ein Punkt liegt: Es entstehen keine neuen Maxima. Neben Lücken gilt der nächste Messpunkt.
pub fn verfeinere(werte: &[f32], [b, h]: [usize; 2], k: usize) -> Vec<f32> {
    if k <= 1 || b * h == 0 {
        return werte.to_vec();
    }
    // Lage jedes feinen Punkts: linker Nachbar und Anteil bis zum rechten
    let lagen: Vec<(isize, f32)> = (0..k).map(|j| (j as f32 + 0.5) / k as f32 - 0.5).map(|x| (x.floor() as isize, x - x.floor())).collect();
    let zwischen = |n: usize, j: usize, wert: &dyn Fn(usize) -> f32| {
        let (links, t) = lagen[j % k];
        let i = (j / k) as isize + links;
        let w: [f32; 4] = std::array::from_fn(|d| wert((i + d as isize - 1).clamp(0, n as isize - 1) as usize));
        if !w.iter().all(|w| w.is_finite()) {
            return wert(j / k);
        }
        let kubisch = w[1] + 0.5 * t * (w[2] - w[0] + t * (2.0 * w[0] - 5.0 * w[1] + 4.0 * w[2] - w[3] + t * (3.0 * (w[1] - w[2]) + w[3] - w[0])));
        kubisch.clamp(w[1].min(w[2]), w[1].max(w[2]))
    };
    let breit: Vec<f32> = werte.chunks(b).flat_map(|z| (0..b * k).map(move |x| (z, x))).map(|(z, x)| zwischen(b, x, &|i| z[i])).collect();
    (0..h * k).flat_map(|y| (0..b * k).map(move |x| (x, y))).map(|(x, y)| zwischen(h, y, &|i| breit[i * b * k + x])).collect()
}

/// Dasselbe für fertige Graustufen
pub fn verfeinere_grau(g: Vec<u8>, masse: [usize; 2], k: usize) -> Vec<u8> {
    if k <= 1 {
        return g;
    }
    let werte: Vec<f32> = g.into_iter().map(f32::from).collect();
    verfeinere(&werte, masse, k).into_iter().map(|w| w.round() as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verfeinern_erfindet_keine_werte() {
        // Eine Rampe bleibt eine Rampe: Punkt j liegt bei (j + 0,5) / 4 - 0,5
        let rampe: Vec<f32> = (0..3).flat_map(|_| (0..8).map(|x| x as f32 * 10.0)).collect();
        let f = verfeinere(&rampe, [8, 3], 4);
        assert_eq!(f.len(), 32 * 12);
        for x in 8..24 {
            assert!((f[5 * 32 + x] - ((x as f32 + 0.5) / 4.0 - 0.5) * 10.0).abs() < 1e-4, "{x}");
        }
        // Ein einzelner heißer Punkt: nie heißer als gemessen, nie unter null, sein Höchstwert bleibt am Ort
        let mut punkt = vec![1.0f32; 49];
        punkt[3 * 7 + 3] = 10.0;
        let f = verfeinere(&punkt, [7, 7], 4);
        assert!(f.iter().all(|w| (1.0..=10.0).contains(w)));
        let (ort, max) = f.iter().enumerate().fold((0, 0.0), |a, (i, w)| if *w > a.1 { (i, *w) } else { a });
        assert!(max > 8.5 && (12..16).contains(&(ort % 28)) && (12..16).contains(&(ort / 28)), "{max} bei {ort}");
        // Symmetrisch, also ohne Versatz
        assert!((0..28).all(|y| (0..28).all(|x| (f[y * 28 + x] - f[(27 - y) * 28 + 27 - x]).abs() < 1e-5)));
        // Lücken bleiben Lücken und breiten sich nicht aus
        let mut luecke = vec![5.0f32; 25];
        luecke[12] = f32::NAN;
        assert_eq!(verfeinere(&luecke, [5, 5], 2).iter().filter(|w| w.is_nan()).count(), 4);
        assert_eq!(verfeinere(&luecke, [5, 5], 1).len(), 25);
    }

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
