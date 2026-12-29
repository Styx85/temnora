//! Ein Einzelbild: Bildpunkte entpacken, in Messwerte umrechnen, fenstern, messen.
use crate::geometrie::Lage;
use crate::tags;
use anyhow::{Context, Result, bail, ensure};
use dicom_dictionary_std::tags as t;
use dicom_object::{DefaultDicomObject, InMemDicomObject};
use dicom_pixeldata::{DecodedPixelData, PhotometricInterpretation, PixelRepresentation, PlanarConfiguration};

pub enum Pixel {
    I16(Vec<i16>),
    U16(Vec<u16>),
    /// 32 Bit, mit oder ohne Vorzeichen
    Lang(Vec<i64>),
    Rgb(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fenster {
    pub mitte: f64,
    pub breite: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kennlinie {
    Linear,
    LinearExakt,
    Sigmoid,
}

pub struct Bild {
    pub breite: usize,
    pub hoehe: usize,
    pub pixel: Pixel,
    pub steigung: f64,
    pub achse: f64,
    /// Fenster aus der Datei, falls vorhanden
    pub fenster: Option<Fenster>,
    pub kennlinie: Kennlinie,
    /// MONOCHROME1: kleine Werte sind hell
    pub negativ: bool,
    /// Abstand der Bildpunkte in mm: (zwischen Zeilen, zwischen Spalten)
    pub abstand: Option<(f64, f64)>,
    /// Abstand gilt am Detektor (Röntgen), nicht im Patienten
    pub am_detektor: bool,
    pub einheit: String,
    pub lage: Option<Lage>,
    fuellwert: Option<i64>,
}

/// Formt gespeicherte Bits in eine Zahl um; Fremdbits über „bits stored“ werden entfernt.
fn wert(roh: u32, schieben: u32, bits: u32, vorzeichen: bool) -> i64 {
    let maske = if bits >= 32 { u32::MAX } else { (1 << bits) - 1 };
    let v = (roh >> schieben) & maske;
    if vorzeichen && bits < 64 && v >> (bits - 1) & 1 == 1 {
        v as i64 - (1i64 << bits)
    } else {
        v as i64
    }
}

/// Farbformat der entpackten Daten. Die Bibliothek meldet nach jedem Dekoder „RGB“, auch wenn
/// dieser nur entpackt hat; dann zählt die Angabe der Datei.
fn farbformat(ts: &str, datei: &str, gemeldet: &PhotometricInterpretation) -> Result<PhotometricInterpretation> {
    let ts = ts.trim_end_matches('\0');
    let aus_datei = || match datei {
        "RGB" | "YBR_RCT" | "YBR_ICT" => Ok(PhotometricInterpretation::Rgb),
        "YBR_FULL" => Ok(PhotometricInterpretation::YbrFull),
        x => bail!("Farbformat {x} wird in dieser Kompression nicht unterstützt"),
    };
    match ts {
        // RLE, JPEG verlustfrei, JPEG 2000
        "1.2.840.10008.1.2.5" | "1.2.840.10008.1.2.4.57" | "1.2.840.10008.1.2.4.70" | "1.2.840.10008.1.2.4.90"
        | "1.2.840.10008.1.2.4.91" => aus_datei(),
        // Anordnung der Farben ist hier nicht verlässlich bekannt
        "1.2.840.10008.1.2.4.80" | "1.2.840.10008.1.2.4.81" => bail!("Farbbilder in JPEG-LS werden nicht unterstützt"),
        _ => Ok(gemeldet.clone()),
    }
}

/// Bittiefe aus dem JPEG-Datenstrom (SOF-Kennung)
fn jpeg_bittiefe(d: &[u8]) -> Option<u8> {
    let mut i = 2;
    if d.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    loop {
        if *d.get(i)? != 0xFF {
            return None;
        }
        let m = *d.get(i + 1)?;
        match m {
            0xFF => i += 1, // Füllbyte
            0xC0..=0xCF if !matches!(m, 0xC4 | 0xC8 | 0xCC) => return d.get(i + 4).copied(),
            0xDA | 0xD9 => return None,
            _ => i += 2 + u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize,
        }
    }
}

/// Ein 8-Bit-JPEG in einem 16-Bit-Bild füllt nur den halben Puffer: lieber ablehnen als falsch zeigen.
fn pruefe_jpeg(o: &InMemDicomObject, belegt: u16) -> Result<()> {
    let teile = o.get(t::PIXEL_DATA).and_then(|e| e.fragments()).unwrap_or(&[]);
    for t in teile {
        if let Some(b) = jpeg_bittiefe(t) {
            ensure!((b > 8) == (belegt > 8), "JPEG mit {b} Bit passt nicht zu {belegt} Bit je Bildpunkt");
        }
    }
    Ok(())
}

impl Bild {
    /// `dekodiert` enthält genau das gewünschte Einzelbild als Nummer 0.
    pub fn neu(o: &DefaultDicomObject, rahmen: u32, dekodiert: &DecodedPixelData) -> Result<Self> {
        let (breite, hoehe) = (dekodiert.columns() as usize, dekodiert.rows() as usize);
        let daten = dekodiert.frame_data(0).context("Bilddaten unvollständig")?;
        let n = breite * hoehe;
        ensure!(n > 0, "Bild ohne Inhalt");
        let farben = dekodiert.samples_per_pixel() as usize;
        let art = if farben == 3 {
            let datei = tags::text(o, t::PHOTOMETRIC_INTERPRETATION).unwrap_or_default();
            farbformat(o.meta().transfer_syntax(), &datei, dekodiert.photometric_interpretation())?
        } else {
            dekodiert.photometric_interpretation().clone()
        };
        let art = &art;
        pruefe_jpeg(o, dekodiert.bits_allocated())?;

        let pixel = if farben == 3 {
            Pixel::Rgb(farbe(daten, n, art, dekodiert.planar_configuration(), dekodiert.bits_allocated())?)
        } else {
            ensure!(farben == 1, "{farben} Farbkanäle werden nicht unterstützt");
            ensure!(art.is_monochrome(), "Farbformat {art} wird noch nicht unterstützt");
            let bits = dekodiert.bits_stored() as u32;
            let belegt = dekodiert.bits_allocated() as u32;
            let hoch = dekodiert.high_bit() as u32;
            ensure!(bits >= 1 && bits <= belegt && hoch + 1 >= bits && hoch < belegt, "Ungültige Bittiefe");
            let sch = hoch + 1 - bits;
            let vz = dekodiert.pixel_representation() == PixelRepresentation::Signed;
            ensure!(daten.len() >= n * belegt as usize / 8, "Bilddaten unvollständig");
            match belegt {
                8 => Pixel::I16(daten[..n].iter().map(|&b| wert(b as u32, sch, bits, vz) as i16).collect()),
                16 => {
                    let w = daten[..n * 2]
                        .chunks_exact(2)
                        .map(|b| wert(u16::from_ne_bytes([b[0], b[1]]) as u32, sch, bits, vz));
                    if vz { Pixel::I16(w.map(|v| v as i16).collect()) } else { Pixel::U16(w.map(|v| v as u16).collect()) }
                }
                32 => Pixel::Lang(
                    daten[..n * 4]
                        .chunks_exact(4)
                        .map(|b| wert(u32::from_ne_bytes([b[0], b[1], b[2], b[3]]), sch, bits, vz))
                        .collect(),
                ),
                _ => bail!("{belegt} Bit je Bildpunkt werden nicht unterstützt"),
            }
        };

        let um = tags::gruppe(o, rahmen, t::PIXEL_VALUE_TRANSFORMATION_SEQUENCE);
        let steigung = tags::zahl(um, t::RESCALE_SLOPE).filter(|s| *s != 0.0).unwrap_or(1.0);
        let achse = tags::zahl(um, t::RESCALE_INTERCEPT).unwrap_or(0.0);

        let voi = tags::gruppe(o, rahmen, t::FRAME_VOILUT_SEQUENCE);
        let fenster = match (tags::zahl(voi, t::WINDOW_CENTER), tags::zahl(voi, t::WINDOW_WIDTH)) {
            (Some(mitte), Some(breite)) if breite > 0.0 => Some(Fenster { mitte, breite }),
            _ => None,
        };
        let kennlinie = match tags::text(voi, t::VOILUT_FUNCTION).as_deref() {
            Some("LINEAR_EXACT") => Kennlinie::LinearExakt,
            Some("SIGMOID") => Kennlinie::Sigmoid,
            _ => Kennlinie::Linear,
        };

        let paar = |v: Vec<f64>| (v.len() == 2 && v[0] > 0.0 && v[1] > 0.0).then(|| (v[0], v[1]));
        let im_patient = paar(tags::zahlen(tags::gruppe(o, rahmen, t::PIXEL_MEASURES_SEQUENCE), t::PIXEL_SPACING));
        let detektor = paar(tags::zahlen(o, t::IMAGER_PIXEL_SPACING));
        let lage = Lage::lies(o, rahmen);
        let modalitaet = tags::text(o, t::MODALITY).unwrap_or_default();
        let einheit = match modalitaet.as_str() {
            // HU nur, wenn die Umrechnung wirklich in der Datei steht
            "CT" if tags::zahl(um, t::RESCALE_SLOPE).is_some() && tags::zahl(um, t::RESCALE_INTERCEPT).is_some() => {
                match tags::text(um, t::RESCALE_TYPE).as_deref() {
                    None | Some("HU") => "HU".into(),
                    Some("US") => String::new(),
                    Some(x) => x.into(),
                }
            }
            "PT" => tags::text(o, t::UNITS).map(|u| if u == "BQML" { "Bq/ml".into() } else { u }).unwrap_or_default(),
            _ => String::new(),
        };
        // Bei Röntgenaufnahmen gilt der Abstand am Detektor, außer er wurde ausdrücklich kalibriert
        let projektion = matches!(modalitaet.as_str(), "CR" | "DX" | "MG" | "XA" | "RF" | "IO" | "PX" | "RG");
        let kalibriert = im_patient.is_some()
            && (tags::text(o, t::PIXEL_SPACING_CALIBRATION_TYPE).is_some()
                || detektor.is_some_and(|d| Some(d) != im_patient));
        let am_detektor = lage.is_none() && (projektion || detektor.is_some()) && !kalibriert;
        Ok(Bild {
            breite,
            hoehe,
            pixel,
            steigung,
            achse,
            fenster,
            kennlinie,
            negativ: *art == PhotometricInterpretation::Monochrome1,
            abstand: im_patient.or(detektor),
            am_detektor,
            einheit,
            lage,
            fuellwert: tags::ganz(o, t::PIXEL_PADDING_VALUE),
        })
    }

    pub fn bytes(&self) -> usize {
        match &self.pixel {
            Pixel::I16(v) => v.len() * 2,
            Pixel::U16(v) => v.len() * 2,
            Pixel::Lang(v) => v.len() * 8,
            Pixel::Rgb(v) => v.len(),
        }
    }

    fn roh(&self, i: usize) -> Option<i64> {
        match &self.pixel {
            Pixel::I16(v) => v.get(i).map(|x| *x as i64),
            Pixel::U16(v) => v.get(i).map(|x| *x as i64),
            Pixel::Lang(v) => v.get(i).copied(),
            Pixel::Rgb(_) => None,
        }
    }

    /// Messwert (z. B. HU) an einem Bildpunkt; None außerhalb und bei Farbbildern
    pub fn messwert(&self, x: f64, y: f64) -> Option<f64> {
        if x < 0.0 || y < 0.0 || x >= self.breite as f64 || y >= self.hoehe as f64 {
            return None;
        }
        self.roh(y as usize * self.breite + x as usize).map(|r| r as f64 * self.steigung + self.achse)
    }

    /// Fenster aus dem Bildinhalt: 0,5 bis 99,5 Prozent der Werte, bei PET ab null
    pub fn fenster_aus_inhalt(&self) -> Fenster {
        let n = self.breite * self.hoehe;
        let schritt = (n / 100_000).max(1);
        let mut v: Vec<f64> = (0..n)
            .step_by(schritt)
            .filter_map(|i| self.roh(i))
            .filter(|r| Some(*r) != self.fuellwert)
            .map(|r| r as f64 * self.steigung + self.achse)
            .collect();
        if v.is_empty() {
            return Fenster { mitte: 127.5, breite: 256.0 };
        }
        v.sort_by(f64::total_cmp);
        let an = |p: f64| v[((v.len() - 1) as f64 * p) as usize];
        let (mut u, o) = (an(0.005), an(0.995));
        if u >= 0.0 && u < (o - u) * 0.1 {
            u = 0.0;
        }
        let o = if o > u { o } else { v[v.len() - 1].max(u + 1.0) };
        Fenster { mitte: (u + o) / 2.0, breite: (o - u).max(1e-6) }
    }

    /// Graustufen (1 Byte je Punkt) für das Fenster; None bei Farbbildern
    pub fn grau(&self, f: Fenster, umkehren: bool) -> Option<Vec<u8>> {
        let neg = self.negativ != umkehren;
        let stufe = |roh: i64| {
            let g = helligkeit(roh as f64 * self.steigung + self.achse, f, self.kennlinie);
            let g = (g * 255.0).round() as u8;
            if neg { 255 - g } else { g }
        };
        Some(match &self.pixel {
            Pixel::I16(v) => {
                let tab: Vec<u8> = (0..=u16::MAX).map(|i| stufe(i as i16 as i64)).collect();
                v.iter().map(|x| tab[*x as u16 as usize]).collect()
            }
            Pixel::U16(v) => {
                let tab: Vec<u8> = (0..=u16::MAX).map(|i| stufe(i as i64)).collect();
                v.iter().map(|x| tab[*x as usize]).collect()
            }
            Pixel::Lang(v) => v.iter().map(|x| stufe(*x)).collect(),
            Pixel::Rgb(_) => return None,
        })
    }

    /// Verhältnis Punkthöhe zu Punktbreite, damit das Bild nicht verzerrt erscheint
    pub fn seitenverhaeltnis(&self) -> f64 {
        self.abstand.map_or(1.0, |(z, s)| z / s)
    }

    /// Strecke zwischen zwei Bildkoordinaten: (Länge, Einheit)
    pub fn strecke(&self, a: (f64, f64), b: (f64, f64)) -> (f64, &'static str) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        match self.abstand {
            Some((z, s)) => ((dx * s).hypot(dy * z), if self.am_detektor { "mm (Detektor)" } else { "mm" }),
            None => (dx.hypot(dy), "Bildpunkte"),
        }
    }
}

/// Helligkeit 0…1 nach DICOM PS3.3 C.11.2.1
pub fn helligkeit(x: f64, f: Fenster, k: Kennlinie) -> f64 {
    let (c, w) = (f.mitte, f.breite);
    let y = match k {
        Kennlinie::Linear if w > 1.0 => (x - (c - 0.5)) / (w - 1.0) + 0.5,
        Kennlinie::Linear | Kennlinie::LinearExakt => (x - c) / w + 0.5,
        Kennlinie::Sigmoid => 1.0 / (1.0 + (-4.0 * (x - c) / w).exp()),
    };
    y.clamp(0.0, 1.0)
}

fn farbe(d: &[u8], n: usize, art: &PhotometricInterpretation, planar: PlanarConfiguration, bits: u16) -> Result<Vec<u8>> {
    ensure!(bits == 8, "Farbbilder mit {bits} Bit werden nicht unterstützt");
    ensure!(d.len() >= n * 3, "Bilddaten unvollständig");
    let mut v = if planar == PlanarConfiguration::Standard {
        d[..n * 3].to_vec()
    } else {
        (0..n).flat_map(|i| [d[i], d[n + i], d[2 * n + i]]).collect()
    };
    match art {
        PhotometricInterpretation::Rgb => {}
        PhotometricInterpretation::YbrFull => {
            for p in v.chunks_exact_mut(3) {
                let (y, b, r) = (p[0] as f64, p[1] as f64 - 128.0, p[2] as f64 - 128.0);
                p[0] = (y + 1.402 * r).round() as u8;
                p[1] = (y - 0.344136 * b - 0.714136 * r).round() as u8;
                p[2] = (y + 1.772 * b).round() as u8;
            }
        }
        _ => bail!("Farbformat {art} wird noch nicht unterstützt"),
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_und_vorzeichen() {
        assert_eq!(wert(0xF800, 0, 12, true), -2048); // Fremdbits oben fallen weg
        assert_eq!(wert(0x0FFF, 0, 12, true), -1);
        assert_eq!(wert(0x0FFF, 0, 12, false), 4095);
        assert_eq!(wert(0xFFFF, 0, 16, true), -1);
        assert_eq!(wert(0xFFF0, 4, 12, false), 4095);
        assert_eq!(wert(u32::MAX, 0, 32, true), -1);
    }

    #[test]
    fn farbformat_nach_kompression() {
        use PhotometricInterpretation::{Rgb, YbrFull};
        let f = |ts: &str, d: &str| farbformat(ts, d, &Rgb);
        assert_eq!(f("1.2.840.10008.1.2.5", "YBR_FULL").unwrap(), YbrFull);
        assert_eq!(f("1.2.840.10008.1.2.4.70\0", "RGB").unwrap(), Rgb);
        assert_eq!(f("1.2.840.10008.1.2.4.50", "YBR_FULL_422").unwrap(), Rgb); // JPEG wandelt selbst um
        assert_eq!(f("1.2.840.10008.1.2.4.90", "YBR_RCT").unwrap(), Rgb);
        assert!(f("1.2.840.10008.1.2.4.80", "RGB").is_err());
    }

    #[test]
    fn ybr_und_flaechenweise_farben() {
        use PhotometricInterpretation::*;
        let s = PlanarConfiguration::Standard;
        assert_eq!(farbe(&[128, 128, 128], 1, &YbrFull, s, 8).unwrap(), [128, 128, 128]);
        assert_eq!(farbe(&[76, 85, 255], 1, &YbrFull, s, 8).unwrap(), [254, 0, 0]);
        assert_eq!(farbe(&[1, 2, 3, 4, 5, 6], 2, &Rgb, PlanarConfiguration::PixelFirst, 8).unwrap(), [1, 3, 5, 2, 4, 6]);
        assert!(farbe(&[0; 12], 2, &YbrFull422, s, 8).is_err());
    }

    #[test]
    fn bittiefe_aus_jpeg() {
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 9, 9, 0xFF, 0xC3, 0, 11, 12];
        assert_eq!(jpeg_bittiefe(&d), Some(12));
        d[12] = 8;
        assert_eq!(jpeg_bittiefe(&d), Some(8));
        assert_eq!(jpeg_bittiefe(&[1, 2, 3]), None);
        assert_eq!(jpeg_bittiefe(&d[..9]), None);
    }

    #[test]
    fn fensterformel_nach_norm() {
        // Beispiel aus PS3.3 C.11.2.1.2: c=2048, w=4096 → 0 schwarz, 4095 weiß
        let f = Fenster { mitte: 2048.0, breite: 4096.0 };
        assert_eq!(helligkeit(0.0, f, Kennlinie::Linear), 0.0);
        assert_eq!(helligkeit(4095.0, f, Kennlinie::Linear), 1.0);
        let e = Fenster { mitte: 0.0, breite: 100.0 };
        assert_eq!(helligkeit(0.0, e, Kennlinie::LinearExakt), 0.5);
        assert_eq!(helligkeit(0.0, e, Kennlinie::Sigmoid), 0.5);
        assert_eq!(helligkeit(-50.0, e, Kennlinie::LinearExakt), 0.0);
        // Breite 1 darf nicht durch null teilen
        assert!(helligkeit(5.0, Fenster { mitte: 5.0, breite: 1.0 }, Kennlinie::Linear).is_finite());
    }
}
