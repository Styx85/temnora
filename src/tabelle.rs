//! Nachschlagetabellen: Modality-LUT (PS3.3 C.11.1), VOI-LUT (C.11.2) und Farbpaletten (C.7.6.3.1.5).
use anyhow::{Context, Result, bail, ensure};
use dicom_core::Tag;
use dicom_dictionary_std::tags as t;
use dicom_object::InMemDicomObject;

#[derive(Debug, Clone, PartialEq)]
pub struct Tabelle {
    /// Eingangswert, der auf den ersten Eintrag zeigt
    start: i64,
    werte: Vec<u16>,
    /// Bittiefe der Einträge
    bits: u32,
}

impl Tabelle {
    /// `eingang`: kleinster und größter möglicher Eingangswert. Danach richtet sich, ob der Anfang der Tabelle ein
    /// Vorzeichen hat. Die VR des Feldes taugt dafür nicht: Die Bibliothek setzt sie je nach Bildpunkten auf SS.
    pub fn lies(o: &InMemDicomObject, beschreibung: Tag, daten: Tag, eingang: (i64, i64)) -> Result<Self> {
        let e = o.get(beschreibung).context("Beschreibung der Tabelle fehlt")?;
        let b = e.to_multi_int::<i64>().context("Beschreibung der Tabelle unlesbar")?;
        ensure!(b.len() == 3, "Beschreibung der Tabelle unvollständig");
        // Erster und dritter Wert sind immer ohne Vorzeichen, 0 bedeutet 65536 Einträge
        let n = match b[0] as u16 {
            0 => 65536,
            n => n as usize,
        };
        let start = anfang(b[1] as u16, eingang)?;
        let bits = b[2] as u16 as u32;
        ensure!((8..=16).contains(&bits), "Tabelle mit {bits} Bit wird nicht unterstützt");
        let roh = o.get(daten).context("Werte der Tabelle fehlen")?.to_bytes().context("Werte der Tabelle unlesbar")?;
        let maske = ((1u32 << bits) - 1) as u16;
        let werte: Vec<u16> = if roh.len() >= 2 * n {
            roh[..2 * n].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
        } else {
            ensure!(bits == 8 && roh.len() >= n, "Tabelle unvollständig");
            roh[..n].iter().map(|&b| b as u16).collect()
        };
        ensure!(werte.iter().all(|w| *w <= maske), "Tabelle enthält Werte über {bits} Bit");
        Ok(Tabelle { start, werte, bits })
    }

    /// Außerhalb des Bereichs gilt der erste bzw. letzte Eintrag.
    pub fn an(&self, x: i64) -> u16 {
        self.werte[(x - self.start).clamp(0, self.werte.len() as i64 - 1) as usize]
    }

    /// Eintrag als Anteil der vollen Skala, 0…1
    pub fn anteil(&self, x: i64) -> f64 {
        self.an(x) as f64 / ((1u32 << self.bits) - 1) as f64
    }

    /// Größere Eingangswerte werden dunkler
    pub fn faellt(&self) -> bool {
        self.werte[self.werte.len() - 1] < self.werte[0]
    }

    /// Nutzt nicht einmal die halbe Skala: Das Bild wäre zu dunkel, die angegebene Bittiefe stimmt wohl nicht.
    pub fn zu_dunkel(&self) -> bool {
        self.werte.iter().all(|w| (*w as u32) < (1u32 << self.bits) / 2)
    }

    /// Eingangsbereich (von, bis), in dem sich die Ausgabe im Wesentlichen ändert (2 bis 98 Prozent der Spanne)
    pub fn bereich(&self) -> (f64, f64) {
        let (a, b) = (self.werte[0] as f64, self.werte[self.werte.len() - 1] as f64);
        let bei = |p: f64| {
            let ziel = a + (b - a) * p;
            let i = self.werte.iter().position(|&w| if b >= a { w as f64 >= ziel } else { w as f64 <= ziel });
            self.start as f64 + i.unwrap_or(0) as f64
        };
        let (u, o) = (bei(0.02), bei(0.98));
        if o > u { (u, o) } else { (self.start as f64, (self.start + self.werte.len() as i64) as f64) }
    }
}

fn anfang(roh: u16, (min, max): (i64, i64)) -> Result<i64> {
    let (mit, ohne) = (roh as i16 as i64, roh as i64);
    let passt = |x| (min..=max).contains(&x);
    ensure!(mit == ohne || !(passt(mit) && passt(ohne)), "Anfang der Tabelle ist mehrdeutig");
    Ok(if passt(mit) || (min < 0 && !passt(ohne)) { mit } else { ohne })
}

/// Farbpalette: je Eingangswert Rot, Grün, Blau mit 8 Bit
pub struct Palette([Tabelle; 3]);

impl Palette {
    pub fn lies(o: &InMemDicomObject, eingang: (i64, i64)) -> Result<Self> {
        if o.get(t::SEGMENTED_RED_PALETTE_COLOR_LOOKUP_TABLE_DATA).is_some() {
            bail!("Segmentierte Farbpaletten werden noch nicht unterstützt");
        }
        let l = |b, d| Tabelle::lies(o, b, d, eingang).context("Farbpalette");
        let p = [
            l(t::RED_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR, t::RED_PALETTE_COLOR_LOOKUP_TABLE_DATA)?,
            l(t::GREEN_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR, t::GREEN_PALETTE_COLOR_LOOKUP_TABLE_DATA)?,
            l(t::BLUE_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR, t::BLUE_PALETTE_COLOR_LOOKUP_TABLE_DATA)?,
        ];
        // 16 Bit angekündigt, aber nur 8 Bit genutzt: Das Bild wäre fast schwarz, die Absicht ist unklar
        if p[0].bits == 16 && p.iter().all(|t| t.werte.iter().all(|w| *w < 256)) && p.iter().any(|t| t.werte.iter().any(|w| *w > 0)) {
            bail!("Farbpalette nutzt den angegebenen Wertebereich nicht");
        }
        Ok(Palette(p))
    }

    pub fn farbe(&self, x: i64) -> [u8; 3] {
        [0, 1, 2].map(|i| (self.0[i].anteil(x) * 255.0).round() as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dicom_core::{DataElement, PrimitiveValue, VR};

    const OHNE: (i64, i64) = (0, 65535);
    const MIT: (i64, i64) = (-32768, 32767);

    fn objekt(vr: VR, beschreibung: [u16; 3], daten: PrimitiveValue) -> InMemDicomObject {
        let mut o = InMemDicomObject::new_empty();
        let b = if vr == VR::SS {
            PrimitiveValue::I16(beschreibung.map(|x| x as i16).to_vec().into())
        } else {
            PrimitiveValue::U16(beschreibung.to_vec().into())
        };
        o.put(DataElement::new(t::LUT_DESCRIPTOR, vr, b));
        o.put(DataElement::new(t::LUT_DATA, VR::OW, daten));
        o
    }
    fn lies(o: &InMemDicomObject, eingang: (i64, i64)) -> Result<Tabelle> {
        Tabelle::lies(o, t::LUT_DESCRIPTOR, t::LUT_DATA, eingang)
    }

    #[test]
    fn grenzen_und_start() {
        let o = objekt(VR::US, [3, 10, 12], PrimitiveValue::U16(vec![5, 6, 4095].into()));
        let l = lies(&o, OHNE).unwrap();
        assert_eq!([0, 10, 11, 12, 99].map(|x| l.an(x)), [5, 5, 6, 4095, 4095]);
        assert_eq!(l.anteil(12), 1.0);
    }

    #[test]
    fn start_mit_vorzeichen() {
        let d = || PrimitiveValue::U16(vec![1, 2].into());
        // 0xFC18 ist -1000 oder 64536; entscheidend ist der mögliche Eingang, nicht die VR
        for vr in [VR::SS, VR::US] {
            let start = |e| lies(&objekt(vr, [2, 0xFC18, 16], d()), e).map(|t| t.start);
            assert_eq!(start(MIT).unwrap(), -1000);
            assert_eq!(start(OHNE).unwrap(), 64536);
            assert_eq!(start((-1024, 64511)).unwrap(), -1000);
            assert!(start((-1024, 65000)).is_err(), "beides möglich");
        }
    }

    #[test]
    fn werte_ueber_der_bittiefe_und_zu_dunkel() {
        assert!(lies(&objekt(VR::US, [2, 0, 12], PrimitiveValue::U16(vec![0, 5000].into())), OHNE).is_err());
        let l = |w: Vec<u16>| lies(&objekt(VR::US, [2, 0, 16], PrimitiveValue::U16(w.into())), OHNE).unwrap();
        assert!(l(vec![0, 16383]).zu_dunkel() && !l(vec![0, 65535]).zu_dunkel());
        assert!(l(vec![9, 0]).faellt() && !l(vec![0, 9]).faellt());
    }

    #[test]
    fn acht_bit_gepackt_und_aufgefuellt() {
        let g = objekt(VR::US, [4, 0, 8], PrimitiveValue::U8(vec![1, 2, 3, 4].into()));
        let a = objekt(VR::US, [4, 0, 8], PrimitiveValue::U16(vec![1, 2, 3, 4].into()));
        assert_eq!(lies(&g, OHNE).unwrap(), lies(&a, OHNE).unwrap());
    }

    #[test]
    fn null_heisst_65536_und_zu_kurz_ist_fehler() {
        let voll = objekt(VR::US, [0, 0, 16], PrimitiveValue::U16((0..=u16::MAX).collect::<Vec<_>>().into()));
        assert_eq!(lies(&voll, OHNE).unwrap().an(65535), 65535);
        assert!(lies(&objekt(VR::US, [0, 0, 16], PrimitiveValue::U16(vec![1, 2].into())), OHNE).is_err());
        assert!(lies(&objekt(VR::US, [2, 0, 4], PrimitiveValue::U16(vec![1, 2].into())), OHNE).is_err());
    }
}
