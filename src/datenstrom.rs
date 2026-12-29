//! Kopf komprimierter Bilder: Maße, Bittiefe und Farbangaben aus JPEG, JPEG-LS und JPEG 2000.
//! Die Dekoder prüfen sie nicht gegen die DICOM-Felder; eine Abweichung ergäbe verschobene oder falsche Bilder.
use anyhow::{Context, Result, ensure};
use dicom_core::value::Value;
use dicom_dictionary_std::tags as t;
use dicom_object::InMemDicomObject;
use std::borrow::Cow;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kopf {
    pub breite: usize,
    pub hoehe: usize,
    pub bits: u32,
    pub farben: usize,
    /// Kennungen der Farbkanäle (nur JPEG)
    pub kennungen: Vec<u8>,
    /// Farbe gröber abgetastet als Helligkeit
    pub grob: bool,
    pub jfif: bool,
    /// Adobe-Marke: 0 keine Umrechnung (RGB), 1 YCbCr
    pub adobe: Option<u8>,
    /// JPEG-LS: Farben nacheinander statt je Bildpunkt
    pub flaechenweise: Option<bool>,
    /// JPEG: Neustartmarken oder weggelassene unterste Bits
    pub neustart: bool,
    pub gekappt: bool,
    /// JPEG 2000: Werte mit Vorzeichen
    pub vorzeichen: Option<bool>,
    /// JPEG 2000: Farben vor dem Packen umgerechnet (RCT, ICT)
    pub umgerechnet: Option<bool>,
}

fn u16be(d: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]) as usize)
}

impl Kopf {
    pub fn lies(d: &[u8]) -> Option<Self> {
        match d.get(..2)? {
            [0xFF, 0xD8] => Self::jpeg(d),
            [0xFF, 0x4F] => Self::jpeg2000(d),
            _ => None,
        }
    }

    fn jpeg(d: &[u8]) -> Option<Self> {
        let mut k = Kopf::default();
        let mut i = 2;
        loop {
            if *d.get(i)? != 0xFF {
                return None;
            }
            let m = *d.get(i + 1)?;
            if m == 0xFF {
                i += 1; // Füllbyte
                continue;
            }
            let ende = i + 2 + u16be(d, i + 2)?;
            let inhalt = d.get(i + 4..ende);
            match m {
                // SOF, bei JPEG-LS SOF55
                0xF7 | 0xC0..=0xCF if !matches!(m, 0xC4 | 0xC8 | 0xCC) => {
                    let s = inhalt?;
                    k.bits = *s.first()? as u32;
                    (k.hoehe, k.breite) = (u16be(s, 1)?, u16be(s, 3)?);
                    k.farben = *s.get(5)? as usize;
                    let kanal = |n: usize| s.get(6 + 3 * n..8 + 3 * n);
                    for n in 0..k.farben {
                        k.kennungen.push(kanal(n)?[0]);
                        k.grob |= kanal(n)?[1] != kanal(0)?[1];
                    }
                }
                0xE0 if inhalt?.starts_with(b"JFIF\0") => k.jfif = true,
                0xEE if inhalt?.starts_with(b"Adobe") => k.adobe = inhalt?.get(11).copied(),
                0xDD => k.neustart = u16be(inhalt?, 0)? != 0,
                // SOS: Zahl der Farben, je Farbe 2 Byte, NEAR, ILV
                0xDA => {
                    let s = inhalt?;
                    k.gekappt = s.last()? & 0x0F != 0;
                    k.flaechenweise = s.get(2 + 2 * *s.first()? as usize).map(|ilv| *ilv == 0);
                    return (k.farben > 0).then_some(k);
                }
                0xD9 => return None,
                _ => {}
            }
            i = ende;
        }
    }

    fn jpeg2000(d: &[u8]) -> Option<Self> {
        // SIZ folgt immer direkt auf den Anfang
        if d.get(2..4)? != [0xFF, 0x51] {
            return None;
        }
        let z = |i: usize| Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize);
        let farben = u16be(d, 40)?;
        let mut grob = false;
        for n in 0..farben {
            grob |= d.get(43 + 3 * n..45 + 3 * n)? != [1, 1];
        }
        // COD nennt die Farbumrechnung; es steht irgendwo vor dem ersten Bildteil (SOT)
        let mut i = 4 + u16be(d, 4)?;
        let umgerechnet = loop {
            match (*d.get(i)?, *d.get(i + 1)?) {
                (0xFF, 0x52) => break *d.get(i + 8)? != 0,
                (0xFF, 0x90) => return None,
                (0xFF, _) => i += 2 + u16be(d, i + 2)?,
                _ => return None,
            }
        };
        Some(Kopf {
            breite: z(8)?.checked_sub(z(16)?)?,
            hoehe: z(12)?.checked_sub(z(20)?)?,
            farben,
            bits: (*d.get(42)? as u32 & 0x7F) + 1,
            grob,
            vorzeichen: Some(*d.get(42)? & 0x80 != 0),
            umgerechnet: Some(umgerechnet),
            ..Kopf::default()
        })
    }
}

/// Datenstrom eines Einzelbilds, ohne die übrigen Bilder der Datei zu kopieren
pub fn einzelbild(o: &InMemDicomObject, rahmen: u32) -> Result<Cow<'_, [u8]>> {
    let Value::PixelSequence(p) = o.get(t::PIXEL_DATA).context("Keine Bilddaten")?.value() else {
        anyhow::bail!("Bilddaten sind nicht komprimiert")
    };
    let teile = p.fragments();
    let anzahl = crate::tags::ganz(o, t::NUMBER_OF_FRAMES).unwrap_or(1).max(1) as usize;
    let r = rahmen as usize;
    ensure!(r < anzahl, "Einzelbild fehlt");
    if teile.len() == anzahl {
        return Ok(Cow::Borrowed(&teile[r]));
    }
    if anzahl == 1 {
        return Ok(teile.concat().into());
    }
    // Mehrere Teile je Bild: Die Tabelle nennt den Anfang jedes Bildes, gezählt mit 8 Byte Kopf je Teil
    let tab = p.offset_table();
    ensure!(tab.len() == anzahl, "Aufteilung der Bilder in der Datei unklar");
    let (von, bis) = (tab[r] as usize, tab.get(r + 1).map_or(usize::MAX, |x| *x as usize));
    let mut ort = 0;
    let mut d = Vec::new();
    for f in teile {
        if ort >= von && ort < bis {
            d.extend_from_slice(f);
        }
        ort += f.len() + 8;
    }
    ensure!(!d.is_empty(), "Einzelbild fehlt");
    Ok(d.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_mit_marken() {
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xEE, 0, 14];
        d.extend(b"Adobe\0\x64\0\0\0\0\0"); // Umrechnung 0
        d.extend([0xFF, 0xFF, 0xC0, 0, 17, 8, 0, 20, 0, 30, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        assert_eq!(Kopf::lies(&d), None, "ohne SOS unvollständig");
        d.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 1, 0]);
        let k = Kopf::lies(&d).unwrap();
        assert_eq!((k.breite, k.hoehe, k.bits, k.farben), (30, 20, 8, 3));
        assert_eq!((k.adobe, k.jfif, k.grob, k.kennungen.as_slice()), (Some(0), false, true, &[1u8, 2, 3][..]));
        for n in 0..d.len() {
            assert_eq!(Kopf::lies(&d[..n]), None, "abgeschnitten bei {n}");
        }
    }

    #[test]
    fn verlustfreies_jpeg_mit_neustart() {
        let bau = |dri: u8, pt: u8| {
            let mut d = vec![0xFF, 0xD8, 0xFF, 0xDD, 0, 4, 0, dri];
            d.extend([0xFF, 0xC3, 0, 11, 16, 0, 20, 0, 30, 1, 1, 0x11, 0]);
            d.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 1, 0, pt]);
            let k = Kopf::lies(&d).unwrap();
            (k.neustart, k.gekappt)
        };
        assert_eq!([bau(0, 0), bau(30, 0), bau(0, 2)], [(false, false), (true, false), (false, true)]);
    }

    #[test]
    fn jpeg2000_mit_versatz() {
        let mut d = vec![0xFF, 0x4F, 0xFF, 0x51, 0, 41, 0, 0];
        for x in [110u32, 60, 10, 20, 100, 40, 0, 0] {
            d.extend(x.to_be_bytes());
        }
        d.extend([0, 1, 0x80 | 11, 1, 1]);
        assert_eq!(Kopf::lies(&d), None, "ohne COD unvollständig");
        // Kommentar, dann COD mit Farbumrechnung
        d.extend([0xFF, 0x64, 0, 4, 9, 9, 0xFF, 0x52, 0, 12, 0, 0, 0, 1, 1, 5, 4, 4, 0, 0]);
        let k = Kopf::lies(&d).unwrap();
        assert_eq!((k.breite, k.hoehe, k.bits, k.farben), (100, 40, 12, 1));
        assert_eq!((k.vorzeichen, k.umgerechnet, k.grob), (Some(true), Some(true), false));
    }
}
