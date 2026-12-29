//! Ein Einzelbild: Bildpunkte entpacken, in Messwerte umrechnen, fenstern, messen.
use crate::datenstrom::{Kopf, einzelbild};
use crate::geometrie::Lage;
use crate::tabelle::{Palette, Tabelle};
use crate::tags;
use anyhow::{Context, Result, bail, ensure};
use dicom_dictionary_std::tags as t;
use dicom_object::DefaultDicomObject;
use dicom_pixeldata::{PhotometricInterpretation, PixelDecoder, PixelRepresentation, PlanarConfiguration};
use jpeg_decoder::ColorTransform;
use std::borrow::Cow;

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

impl Fenster {
    pub fn unten(self) -> f64 {
        self.mitte - self.breite / 2.0
    }

    pub fn oben(self) -> f64 {
        self.mitte + self.breite / 2.0
    }

    pub const fn bis(oben: f64) -> Fenster {
        Fenster { mitte: oben / 2.0, breite: oben }
    }

    /// Mausweg in ein Fenster umsetzen: waagerecht Breite (Kontrast), senkrecht Helligkeit (nach oben heller).
    /// `unten`: Diese Grenze bleibt stehen, nur die obere wandert; so bei allen Bildern der Nuklearmedizin.
    pub fn gezogen(self, dx: f64, dy: f64, dunkelt: bool, unten: Option<f64>) -> Fenster {
        let richtung = if dunkelt { -1.0 } else { 1.0 };
        match unten.filter(|u| self.oben() > *u) {
            Some(u) => {
                let breite = ((self.oben() - u) * ((dx + dy * richtung) / 250.0).exp()).clamp(1e-6, 1e9);
                Fenster { mitte: u + breite / 2.0, breite }
            }
            None => Fenster { mitte: self.mitte + dy * self.breite / 400.0 * richtung, breite: (self.breite * (dx / 250.0).exp()).clamp(1e-6, 1e9) },
        }
    }
}

/// Bilder der Nuklearmedizin: PET, SPECT und planare Aufnahmen. Dort beginnt das Fenster üblicherweise bei 0.
pub fn nuklear(modalitaet: &str) -> bool {
    matches!(modalitaet, "PT" | "NM")
}

const LEER: Fenster = Fenster { mitte: 127.5, breite: 256.0 };

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kennlinie {
    Linear,
    LinearExakt,
    Sigmoid,
}

/// Vom gespeicherten Wert zum Messwert
enum Umrechnung {
    Gerade { steigung: f64, achse: f64 },
    Tabelle(Tabelle),
}

/// CT-Fenster: Kennung, Name, Mitte und Breite in HU. Genormt ist keines. Lunge und Mediastinum sind die Empfehlung der
/// AG DRauE der Deutschen Röntgengesellschaft (Low-Dose-Volumen-HRCT, Protokoll 05.2020: C -450 W 1600 und C 45 W 400),
/// Knochen, Leber, Gefäße und Gehirn die üblichen Werte nach Radiopaedia, „Windowing (CT)“.
pub const CT_FENSTER: [(&str, &str, f64, f64); 7] = [
    ("weichteil", "Weichteil", 40.0, 400.0),
    ("lunge", "Lunge", -450.0, 1600.0),
    ("knochen", "Knochen", 400.0, 1800.0),
    ("gehirn", "Gehirn", 40.0, 80.0),
    ("mediastinum", "Mediastinum", 45.0, 400.0),
    ("leber", "Leber", 30.0, 150.0),
    ("gefaesse", "Gefäße", 200.0, 600.0),
];

/// Entpackte Bildpunkte eines Einzelbilds samt Angaben zu ihrer Anordnung
struct Quelle<'a> {
    breite: usize,
    hoehe: usize,
    daten: Cow<'a, [u8]>,
    farben: usize,
    belegt: u32,
    bits: u32,
    hoch: u32,
    vorzeichen: bool,
    planar: PlanarConfiguration,
    art: PhotometricInterpretation,
    hinweis: Option<&'static str>,
}

pub struct Bild {
    pub breite: usize,
    pub hoehe: usize,
    pub pixel: Pixel,
    umrechnung: Umrechnung,
    /// Kontrasttabelle aus der Datei; nur gesetzt, wenn diese kein Fenster vorgibt
    pub voi: Option<Tabelle>,
    /// Einschränkungen, die immer im Bild stehen müssen
    pub hinweise: Vec<&'static str>,
    /// Patientenrichtung an den Bildrändern ohne räumliche Lage (Röntgen): links, rechts, oben, unten
    pub randangabe: Option<[String; 4]>,
    /// Bei vierbeinigen Tieren bedeuten die Richtungsbuchstaben etwas anderes
    pub tier: bool,
    /// Punkthöhe zu Punktbreite, wenn die Datei nur dieses Verhältnis nennt
    verhaeltnis: Option<f64>,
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
    /// Gespeicherte Werte in diesem Bereich bedeuten „hier wurde nichts gemessen“
    fuellwerte: Option<(i64, i64)>,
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

const JPEG: [&str; 4] = ["1.2.840.10008.1.2.4.50", "1.2.840.10008.1.2.4.51", "1.2.840.10008.1.2.4.57", "1.2.840.10008.1.2.4.70"];
const JPEG_LS: [&str; 2] = ["1.2.840.10008.1.2.4.80", "1.2.840.10008.1.2.4.81"];
const JPEG_2000: [&str; 7] = [
    "1.2.840.10008.1.2.4.90",
    "1.2.840.10008.1.2.4.91",
    "1.2.840.10008.1.2.4.92",
    "1.2.840.10008.1.2.4.93",
    "1.2.840.10008.1.2.4.201",
    "1.2.840.10008.1.2.4.202",
    "1.2.840.10008.1.2.4.203",
];
/// Verfahren, die Bytes nur verpacken: RLE, „Encapsulated Uncompressed“, „Deflated Image Frame“
const VERPACKT: [&str; 3] = ["1.2.840.10008.1.2.5", "1.2.840.10008.1.2.1.98", "1.2.840.10008.1.2.8.1"];

/// Farbformat nach dem Entpacken komprimierter Bilder (außer verlustbehaftetem JPEG). Die Bibliothek meldet
/// immer „RGB“, auch wenn sie nur entpackt hat; deshalb zählt die Angabe der Datei.
fn farbformat(ts: &str, datei: &str) -> Result<PhotometricInterpretation> {
    match datei {
        "RGB" => Ok(PhotometricInterpretation::Rgb),
        "YBR_FULL" => Ok(PhotometricInterpretation::YbrFull),
        // Nur JPEG 2000 macht diese Umrechnung beim Entpacken selbst rückgängig
        "YBR_RCT" | "YBR_ICT" if JPEG_2000.contains(&ts) => Ok(PhotometricInterpretation::Rgb),
        x => bail!("Farbformat {x} wird in dieser Kompression nicht unterstützt"),
    }
}

/// Welche Farben enthält ein verlustbehaftetes JPEG? Der Datenstrom geht vor, denn viele Dateien tragen
/// fälschlich „RGB“. Zweiter Wert: Die Angaben reichen nicht aus oder widersprechen sich.
fn jpeg_farben(k: &Kopf, datei: &str) -> (ColorTransform, bool) {
    use ColorTransform::{RGB, YCbCr};
    let datei_ybr = datei.starts_with("YBR");
    let rgb_belegt = k.adobe == Some(0) || k.kennungen == b"RGB";
    match (k.adobe, k.kennungen.as_slice()) {
        (Some(0), _) | (None, b"RGB") if !k.jfif => (RGB, datei_ybr || k.grob),
        (Some(1), _) => (YCbCr, false),
        _ if k.jfif || datei_ybr || k.grob => (YCbCr, k.jfif && rgb_belegt),
        _ => (YCbCr, true),
    }
}

/// Unkomprimiertes YBR_FULL_422 (PS3.3 C.7.6.3.1.2): je zwei Punkte Y1 Y2 Cb Cr. Ergebnis: Y Cb Cr je Punkt.
/// Cb und Cr sitzen auf dem ersten der beiden Punkte und gelten hier für beide.
fn ybr422(d: &[u8], breite: usize, hoehe: usize) -> Result<Vec<u8>> {
    ensure!(breite.is_multiple_of(2), "YBR_FULL_422 mit ungerader Breite");
    ensure!(d.len() >= breite * hoehe * 2, "Bilddaten unvollständig");
    Ok(d[..breite * hoehe * 2].chunks_exact(4).flat_map(|p| [p[0], p[2], p[3], p[1], p[2], p[3]]).collect())
}

fn quelle(o: &DefaultDicomObject, rahmen: u32) -> Result<Quelle<'_>> {
    let ts = o.meta().transfer_syntax().trim_end_matches('\0').to_string();
    let datei = tags::text(o, t::PHOTOMETRIC_INTERPRETATION).unwrap_or_default();
    let punkte = o.get(t::PIXEL_DATA).context("Keine Bilddaten")?;
    let komprimiert = punkte.fragments().is_some();
    if datei == "YBR_FULL_422" && !komprimiert {
        let g = |x| tags::ganz(o, x).filter(|v| (0..=65535).contains(v)).context("Bildmaße fehlen");
        let (breite, hoehe) = (g(t::COLUMNS)? as usize, g(t::ROWS)? as usize);
        ensure!(g(t::SAMPLES_PER_PIXEL)? == 3 && g(t::BITS_ALLOCATED)? == 8, "YBR_FULL_422 nur mit 8 Bit");
        let anzahl = tags::ganz(o, t::NUMBER_OF_FRAMES).unwrap_or(1).max(1) as usize;
        let alle = punkte.to_bytes().context("Bilddaten unlesbar")?;
        let je = breite * hoehe * 2;
        // Manche Programme entpacken die Farben und lassen die Bezeichnung stehen: dann passt die Länge nicht
        ensure!(alle.len() == (je * anzahl).next_multiple_of(2), "Länge der Bilddaten passt nicht zu YBR_FULL_422");
        let d = alle.get(je * rahmen as usize..je * (rahmen as usize + 1)).context("Bilddaten unvollständig")?;
        return Ok(Quelle {
            breite,
            hoehe,
            daten: ybr422(d, breite, hoehe)?.into(),
            farben: 3,
            belegt: 8,
            bits: 8,
            hoch: 7,
            vorzeichen: false,
            planar: PlanarConfiguration::Standard,
            art: PhotometricInterpretation::YbrFull,
            hinweis: None,
        });
    }
    if komprimiert && !VERPACKT.contains(&ts.as_str()) {
        return komprimierte_quelle(o, rahmen, &ts, &datei);
    }
    let d = o.decode_pixel_data_frame(rahmen).context("Bild lässt sich nicht entpacken")?;
    // Bei Big Endian blieben die beiden Hälften von 32-Bit-Werten vertauscht
    ensure!(ts != "1.2.840.10008.1.2.2" || d.bits_allocated() <= 16, "32 Bit in Big Endian werden nicht unterstützt");
    let farben = d.samples_per_pixel() as usize;
    let art = if komprimiert && farben == 3 { farbformat(&ts, &datei)? } else { d.photometric_interpretation().clone() };
    // RLE liefert die Farben je Bildpunkt; die beiden anderen lassen die Anordnung der Datei
    let planar = if komprimiert && ts != VERPACKT[0] && tags::ganz(o, t::PLANAR_CONFIGURATION) == Some(1) {
        PlanarConfiguration::PixelFirst
    } else {
        d.planar_configuration()
    };
    Ok(Quelle {
        breite: d.columns() as usize,
        hoehe: d.rows() as usize,
        farben,
        belegt: d.bits_allocated() as u32,
        bits: d.bits_stored() as u32,
        hoch: d.high_bit() as u32,
        vorzeichen: d.pixel_representation() == PixelRepresentation::Signed,
        planar,
        art,
        hinweis: None,
        daten: d.into_data().into(),
    })
}

fn komprimierte_quelle<'a>(o: &'a DefaultDicomObject, rahmen: u32, ts: &str, datei: &str) -> Result<Quelle<'a>> {
    let feld = |x, name| tags::ganz(o, x).filter(|v| (0..=65535).contains(v)).with_context(|| format!("{name} fehlt"));
    let (breite, hoehe) = (feld(t::COLUMNS, "Breite")? as usize, feld(t::ROWS, "Höhe")? as usize);
    let farben = feld(t::SAMPLES_PER_PIXEL, "Zahl der Farben")? as usize;
    let mut belegt = feld(t::BITS_ALLOCATED, "Bittiefe")? as u32;
    let bits = feld(t::BITS_STORED, "Bittiefe")? as u32;
    let hoch = feld(t::HIGH_BIT, "Bittiefe")? as u32;
    let vorzeichen = feld(t::PIXEL_REPRESENTATION, "Vorzeichenangabe")? == 1;
    ensure!(matches!(belegt, 8 | 16), "{belegt} Bit je Bildpunkt werden in dieser Kompression nicht unterstützt");

    let strom = einzelbild(o, rahmen)?;
    let k = Kopf::lies(&strom).context("Komprimierte Bilddaten nicht lesbar")?;
    ensure!(
        (k.breite, k.hoehe, k.farben) == (breite, hoehe, farben),
        "Bildmaße im Datenstrom ({} × {}, {} Farben) passen nicht zur Datei ({breite} × {hoehe}, {farben})",
        k.breite,
        k.hoehe,
        k.farben
    );
    ensure!(k.bits <= belegt, "Datenstrom mit {} Bit passt nicht zu {belegt} Bit je Bildpunkt", k.bits);

    let mut art = match datei {
        "MONOCHROME1" => PhotometricInterpretation::Monochrome1,
        "MONOCHROME2" => PhotometricInterpretation::Monochrome2,
        "PALETTE COLOR" => PhotometricInterpretation::PaletteColor,
        x if farben == 1 => bail!("Farbformat {x} wird nicht unterstützt"),
        _ => PhotometricInterpretation::Rgb,
    };
    let mut planar = PlanarConfiguration::Standard;
    let mut hinweis = None;
    let daten = if JPEG.contains(&ts) {
        let mut dek = jpeg_decoder::Decoder::new(&*strom);
        if farben == 3 && matches!(ts, "1.2.840.10008.1.2.4.50" | "1.2.840.10008.1.2.4.51") {
            ensure!(!datei.starts_with("YBR_PARTIAL"), "Farbformat {datei} wird nicht unterstützt");
            let (umrechnung, unklar) = jpeg_farben(&k, datei);
            dek.set_color_transform(umrechnung);
            hinweis = unklar.then_some("Farben unsicher: Angaben der Datei sind unklar");
        } else if farben == 3 {
            art = farbformat(ts, datei)?;
        }
        // Beides rechnet der Dekoder bei verlustfreiem JPEG falsch, ohne einen Fehler zu melden
        let verlustfrei = matches!(ts, "1.2.840.10008.1.2.4.57" | "1.2.840.10008.1.2.4.70");
        ensure!(!verlustfrei || !(k.neustart || k.gekappt), "Verlustfreies JPEG mit Neustartmarken wird nicht unterstützt");
        let d = dek.decode().context("Bild lässt sich nicht entpacken")?;
        if belegt == 16 && k.bits <= 8 {
            // 8-Bit-Datenstrom für ein Bild, das auch nur 8 Bit nutzt
            ensure!(bits <= 8 && hoch < 8, "Datenstrom mit {} Bit passt nicht zu {bits} genutzten Bit", k.bits);
            belegt = 8;
        }
        d
    } else {
        ensure!(JPEG_LS.contains(&ts) || JPEG_2000.contains(&ts), "Kompression {ts} wird nicht unterstützt");
        ensure!((k.bits > 8) == (belegt > 8) || JPEG_2000.contains(&ts), "Datenstrom mit {} Bit passt nicht zu {belegt} Bit je Bildpunkt", k.bits);
        if farben == 3 {
            art = farbformat(ts, datei)?;
        }
        if let (Some(vz), Some(umgerechnet)) = (k.vorzeichen, k.umgerechnet) {
            ensure!(vz == vorzeichen, "Vorzeichenangabe im Datenstrom passt nicht zur Datei");
            ensure!(!k.grob, "Gröber abgetastete Farben in JPEG 2000 werden nicht unterstützt");
            // Der Dekoder macht genau das rückgängig, was im Datenstrom steht
            let passt = match datei {
                "YBR_RCT" | "YBR_ICT" => umgerechnet,
                "YBR_FULL" => !umgerechnet,
                _ => true,
            };
            ensure!(farben != 3 || passt, "Farbangaben im Datenstrom passen nicht zur Datei ({datei})");
        }
        if JPEG_LS.contains(&ts) && farben == 3 {
            planar = match k.flaechenweise.context("Anordnung der Farben in JPEG-LS unklar")? {
                true => PlanarConfiguration::PixelFirst,
                false => PlanarConfiguration::Standard,
            };
        }
        o.decode_pixel_data_frame(rahmen).context("Bild lässt sich nicht entpacken")?.into_data()
    };
    ensure!(daten.len() == breite * hoehe * farben * (belegt as usize / 8), "Entpackte Bilddaten haben die falsche Länge");
    Ok(Quelle { breite, hoehe, farben, belegt, bits, hoch, vorzeichen, planar, art, hinweis, daten: daten.into() })
}

/// Pixel Padding Value und Range Limit (PS3.3 C.7.5.1.1.2). Manche Dateien schreiben negative Werte ohne Vorzeichen.
fn fuellwerte(o: &DefaultDicomObject, vorzeichen: bool) -> Option<(i64, i64)> {
    let lies = |x| {
        tags::ganz(o, x).map(|v| match (vorzeichen, v) {
            (true, 32768..=65535) => v - 65536,
            (false, -32768..=-1) => v + 65536,
            _ => v,
        })
    };
    let a = lies(t::PIXEL_PADDING_VALUE)?;
    let b = lies(t::PIXEL_PADDING_RANGE_LIMIT).unwrap_or(a);
    Some((a.min(b), a.max(b)))
}

impl Bild {
    #[cfg(test)]
    pub fn fuer_test(breite: usize, hoehe: usize, pixel: Vec<i16>, abstand: Option<(f64, f64)>) -> Self {
        Bild {
            breite,
            hoehe,
            pixel: Pixel::I16(pixel),
            umrechnung: Umrechnung::Gerade { steigung: 1.0, achse: 0.0 },
            voi: None,
            hinweise: Vec::new(),
            randangabe: None,
            tier: false,
            verhaeltnis: None,
            fenster: None,
            kennlinie: Kennlinie::Linear,
            negativ: false,
            abstand,
            am_detektor: false,
            einheit: String::new(),
            lage: None,
            fuellwerte: None,
        }
    }

    /// Liest ein Einzelbild (ab 0) aus einer geöffneten Datei.
    pub fn lade(o: &DefaultDicomObject, rahmen: u32) -> Result<Self> {
        let q = quelle(o, rahmen)?;
        let (breite, hoehe, bits, vz) = (q.breite, q.hoehe, q.bits, q.vorzeichen);
        let n = breite * hoehe;
        ensure!(n > 0, "Bild ohne Inhalt");
        ensure!(bits >= 1 && bits <= q.belegt && q.hoch + 1 >= bits && q.hoch < q.belegt, "Ungültige Bittiefe");
        let sch = q.hoch + 1 - bits;
        let roh_bereich = if vz { (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1) } else { (0, (1i64 << bits) - 1) };
        // Farbig zu zeigende Werte in einem Graustufenbild (z. B. fMRT, Perfusion) wären als Grau irreführend
        if q.art.is_monochrome() && o.get(t::RED_PALETTE_COLOR_LOOKUP_TABLE_DESCRIPTOR).is_some() {
            let p = tags::text(o, t::PIXEL_PRESENTATION).unwrap_or_default();
            ensure!(!matches!(p.as_str(), "COLOR" | "MIXED"), "Graustufenbild mit Farbüberlagerung wird noch nicht unterstützt");
        }

        let pixel = if q.farben == 3 {
            Pixel::Rgb(farbe(&q, n)?)
        } else {
            ensure!(q.farben == 1, "{} Farbkanäle werden nicht unterstützt", q.farben);
            let palette = match q.art {
                PhotometricInterpretation::PaletteColor => Some(Palette::lies(o, roh_bereich)?),
                _ => None,
            };
            ensure!(palette.is_some() || q.art.is_monochrome(), "Farbformat {} wird noch nicht unterstützt", q.art);
            // 1 Bit wird von der Bibliothek auf ein Byte je Punkt aufgeteilt
            let je = q.belegt.div_ceil(8) as usize;
            ensure!(q.daten.len() >= n * je, "Bilddaten unvollständig");
            let d = &q.daten[..n * je];
            let w16 = || d.chunks_exact(2).map(|b| wert(u16::from_le_bytes([b[0], b[1]]) as u32, sch, bits, vz));
            match (q.belegt, palette) {
                (1 | 8, Some(p)) => Pixel::Rgb(d.iter().flat_map(|&b| p.farbe(wert(b as u32, sch, bits, vz))).collect()),
                (16, Some(p)) => Pixel::Rgb(w16().flat_map(|v| p.farbe(v)).collect()),
                (1 | 8, None) => Pixel::I16(d.iter().map(|&b| wert(b as u32, sch, bits, vz) as i16).collect()),
                (16, None) if vz => Pixel::I16(w16().map(|v| v as i16).collect()),
                (16, None) => Pixel::U16(w16().map(|v| v as u16).collect()),
                (32, None) => Pixel::Lang(
                    d.chunks_exact(4)
                        .map(|b| wert(u32::from_le_bytes([b[0], b[1], b[2], b[3]]), sch, bits, vz))
                        .collect(),
                ),
                (b, _) => bail!("{b} Bit je Bildpunkt werden nicht unterstützt"),
            }
        };

        let um = tags::gruppe(o, rahmen, t::PIXEL_VALUE_TRANSFORMATION_SEQUENCE);
        let grau = !matches!(pixel, Pixel::Rgb(_));
        let mut hinweise: Vec<&'static str> = q.hinweis.into_iter().collect();
        let (steigung, achse) = if grau {
            (tags::zahl_streng(um, t::RESCALE_SLOPE)?, tags::zahl_streng(um, t::RESCALE_INTERCEPT)?)
        } else {
            (None, None)
        };
        ensure!(steigung != Some(0.0), "Umrechnung in Messwerte ist ungültig (Steigung 0)");
        // Einheiten nur, wenn die Umrechnung wirklich in der Datei steht
        let umgerechnet = steigung.is_some() && achse.is_some();
        let mut reihe = tags::erstes(o, t::MODALITY_LUT_SEQUENCE, 0).filter(|_| grau);
        if reihe.is_some() && matches!(tags::text(o, t::PIXEL_INTENSITY_RELATIONSHIP).as_deref(), Some("LOG" | "DISP")) {
            // Hier führt die Tabelle zurück zur Strahlintensität (PS3.3 C.8.7.1.1.2), nicht zum Anzeigewert
            reihe = None;
            hinweise.push("Werte ohne Umrechnung in Strahlintensität");
        }
        let umrechnung = if let Some(r) = reihe {
            // Die Norm erlaubt nur eines von beiden (PS3.3 C.11.1); welches gilt, wäre geraten
            ensure!(steigung.is_none() && achse.is_none(), "Umrechnung doppelt angegeben (Tabelle und Formel)");
            Umrechnung::Tabelle(Tabelle::lies(r, t::LUT_DESCRIPTOR, t::LUT_DATA, roh_bereich).context("Umrechnungstabelle")?)
        } else {
            Umrechnung::Gerade { steigung: steigung.unwrap_or(1.0), achse: achse.unwrap_or(0.0) }
        };

        let voi = tags::gruppe(o, rahmen, t::FRAME_VOILUT_SEQUENCE);
        let fenster = match (tags::zahl(voi, t::WINDOW_CENTER), tags::zahl(voi, t::WINDOW_WIDTH)) {
            (Some(mitte), Some(breite)) if breite > 0.0 => Some(Fenster { mitte, breite }),
            _ => None,
        };
        let voi_reihe = tags::erstes(voi, t::VOILUT_SEQUENCE, 0);
        // Eine unbrauchbare Kontrasttabelle verhindert das Bild nicht: Es gilt dann ein Fenster aus dem Inhalt, mit Hinweis
        let voi_tabelle = match voi_reihe {
            Some(r) if fenster.is_none() && !matches!(pixel, Pixel::Rgb(_)) => {
                let eingang = match &umrechnung {
                    Umrechnung::Tabelle(_) => (0, 65535),
                    Umrechnung::Gerade { steigung, achse } => {
                        let (a, b) = (roh_bereich.0 as f64 * steigung + achse, roh_bereich.1 as f64 * steigung + achse);
                        (a.min(b).floor() as i64, a.max(b).ceil() as i64)
                    }
                };
                let l = Tabelle::lies(r, t::LUT_DESCRIPTOR, t::LUT_DATA, eingang).ok().filter(|l| !l.zu_dunkel());
                if l.is_none() {
                    hinweise.push("Kontrasttabelle der Datei unbrauchbar");
                }
                l
            }
            _ => None,
        };
        let kennlinie = match tags::text(voi, t::VOILUT_FUNCTION).as_deref() {
            Some("LINEAR_EXACT") => Kennlinie::LinearExakt,
            Some("SIGMOID") => Kennlinie::Sigmoid,
            _ => Kennlinie::Linear,
        };

        // Beides kann Wichtiges enthalten (Seitenmarken, ausgeblendete Bereiche) und wird noch nicht gezeigt
        if o.iter().any(|e| (0x6000..=0x601E).contains(&e.header().tag.0) && matches!(e.header().tag.1, 0x3000 | 0x0010 | 0x0102)) {
            hinweise.push("Eingeblendete Grafik (Overlay) wird nicht gezeigt");
        }
        if o.get(t::SHUTTER_SHAPE).is_some() {
            hinweise.push("Blendenmaske (Shutter) wird nicht angewandt");
        }

        let paar = |v: Vec<f64>| (v.len() == 2 && v[0] > 0.0 && v[1] > 0.0).then(|| (v[0], v[1]));
        let im_patient = paar(tags::zahlen(tags::gruppe(o, rahmen, t::PIXEL_MEASURES_SEQUENCE), t::PIXEL_SPACING));
        let detektor = paar(tags::zahlen(o, t::IMAGER_PIXEL_SPACING));
        let lage = Lage::lies(o, rahmen);
        let modalitaet = tags::text(o, t::MODALITY).unwrap_or_default();
        let tabelleneinheit = reihe.map(|r| match tags::text(r, t::MODALITY_LUT_TYPE).as_deref() {
            None | Some("US") => String::new(),
            Some("OD") => "OD × 1000".into(),
            Some(x) => x.into(),
        });
        let einheit = match modalitaet.as_str() {
            _ if tabelleneinheit.is_some() => tabelleneinheit.unwrap_or_default(),
            "CT" if umgerechnet => {
                match tags::text(um, t::RESCALE_TYPE).as_deref() {
                    None | Some("HU") => "HU".into(),
                    Some("US") => String::new(),
                    Some(x) => x.into(),
                }
            }
            "PT" if umgerechnet => tags::text(o, t::UNITS).map(|u| if u == "BQML" { "Bq/ml".into() } else { u }).unwrap_or_default(),
            _ => String::new(),
        };
        // Bei Röntgenaufnahmen gilt der Abstand am Detektor, außer er wurde ausdrücklich kalibriert
        let projektion = matches!(modalitaet.as_str(), "CR" | "DX" | "MG" | "XA" | "RF" | "IO" | "PX" | "RG");
        let kalibriert = im_patient.is_some()
            && (tags::text(o, t::PIXEL_SPACING_CALIBRATION_TYPE).is_some()
                || detektor.zip(im_patient).is_some_and(|(d, p)| {
                    let anders = |a: f64, b: f64| (a - b).abs() > b * 1e-3;
                    anders(d.0, p.0) || anders(d.1, p.1)
                }));
        let am_detektor = lage.is_none() && (projektion || detektor.is_some()) && !kalibriert;
        Ok(Bild {
            breite,
            hoehe,
            pixel,
            umrechnung,
            voi: voi_tabelle,
            hinweise,
            randangabe: tags::text(o, t::PATIENT_ORIENTATION).and_then(|r| randangabe(&r)),
            tier: tags::text(o, t::ANATOMICAL_ORIENTATION_TYPE).is_some_and(|a| a != "BIPED"),
            verhaeltnis: paar(tags::zahlen(o, t::PIXEL_ASPECT_RATIO)).map(|(h, b)| h / b),
            fenster,
            kennlinie,
            negativ: q.art == PhotometricInterpretation::Monochrome1,
            abstand: im_patient.or(detektor),
            am_detektor,
            einheit,
            lage,
            fuellwerte: fuellwerte(o, vz),
        })
    }

    fn um(&self, roh: i64) -> f64 {
        match &self.umrechnung {
            Umrechnung::Gerade { steigung, achse } => roh as f64 * steigung + achse,
            Umrechnung::Tabelle(t) => t.an(roh) as f64,
        }
    }

    /// Beschriftung der Bildränder: links, rechts, oben, unten
    pub fn raender(&self) -> Option<[String; 4]> {
        if self.tier {
            return None;
        }
        self.lage.map(|l| l.raender()).or_else(|| self.randangabe.clone())
    }

    /// Werden größere Messwerte mit einem Fenster dunkler gezeigt? Beim Wechsel von einer fallenden Tabelle zum
    /// eigenen Fenster darf das Bild nicht ins Negativ kippen.
    pub fn dunkelt(&self, umkehren: bool) -> bool {
        (self.negativ != umkehren) != self.voi.as_ref().is_some_and(|t| t.faellt())
    }

    /// Fenster, das der Kontrasttabelle der Datei ungefähr entspricht; Ausgangspunkt für eigenes Fenstern
    pub fn fenster_aus_tabelle(&self) -> Option<Fenster> {
        let (u, o) = self.voi.as_ref()?.bereich();
        Some(Fenster { mitte: (u + o) / 2.0, breite: o - u })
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

    fn ist_fuellwert(&self, roh: i64) -> bool {
        self.fuellwerte.is_some_and(|(u, o)| (u..=o).contains(&roh))
    }

    /// Alle Messwerte; NaN bei Füllwerten, None bei Farbbildern
    pub fn werte(&self) -> Option<Vec<f32>> {
        let um = |r: i64| if self.ist_fuellwert(r) { f32::NAN } else { self.um(r) as f32 };
        Some(match &self.pixel {
            Pixel::I16(v) => v.iter().map(|x| um(*x as i64)).collect(),
            Pixel::U16(v) => v.iter().map(|x| um(*x as i64)).collect(),
            Pixel::Lang(v) => v.iter().map(|x| um(*x)).collect(),
            Pixel::Rgb(_) => return None,
        })
    }

    /// Messwerte aller Bildpunkte in diesem Kasten (links, oben, rechts, unten), deren Mitte `innen` liegt; ohne Füllwerte.
    /// None bei Farbbildern
    pub fn messwerte_in(&self, (l, o, r, u): (f64, f64, f64, f64), innen: impl Fn(f64, f64) -> bool) -> Option<Vec<f64>> {
        if matches!(self.pixel, Pixel::Rgb(_)) {
            return None;
        }
        let von = |x: f64| x.floor().max(0.0) as usize;
        let bis = |x: f64, n: usize| (x.ceil().max(0.0) as usize).min(n);
        let mut v = Vec::new();
        for y in von(o)..bis(u, self.hoehe) {
            for x in von(l)..bis(r, self.breite) {
                if innen(x as f64 + 0.5, y as f64 + 0.5) {
                    v.extend(self.roh(y * self.breite + x).filter(|w| !self.ist_fuellwert(*w)).map(|w| self.um(w)));
                }
            }
        }
        Some(v)
    }

    /// Messwert (z. B. HU) an einem Bildpunkt; None außerhalb und bei Farbbildern
    pub fn messwert(&self, x: f64, y: f64) -> Option<f64> {
        if x < 0.0 || y < 0.0 || x >= self.breite as f64 || y >= self.hoehe as f64 {
            return None;
        }
        self.roh(y as usize * self.breite + x as usize).map(|r| self.um(r))
    }

    /// Fenster aus dem Bildinhalt: 0,5 bis 99,5 Prozent der Werte, bei PET ab null
    pub fn fenster_aus_inhalt(&self) -> Fenster {
        let n = self.breite * self.hoehe;
        let schritt = (n / 100_000).max(1);
        let mut v: Vec<f64> = (0..n)
            .step_by(schritt)
            .filter_map(|i| self.roh(i))
            .filter(|r| !self.ist_fuellwert(*r))
            .map(|r| self.um(r))
            .collect();
        if v.is_empty() {
            return LEER;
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

    /// Graustufen (1 Byte je Punkt); None bei Farbbildern. Ohne Fenster gilt die Vorgabe der Datei
    /// (Fenster oder Kontrasttabelle), sonst der Bildinhalt.
    pub fn grau(&self, f: Option<Fenster>, umkehren: bool) -> Option<Vec<u8>> {
        if matches!(self.pixel, Pixel::Rgb(_)) {
            return None;
        }
        let voi = if f.is_none() { self.voi.as_ref() } else { None };
        let f = f.or(self.fenster).unwrap_or_else(|| if voi.is_some() { LEER } else { self.fenster_aus_inhalt() });
        // Die Formel LINEAR rechnet in ganzen Stufen (PS3.3 C.11.2.1.2.1) und gilt nur für das Fenster der Datei.
        // Berechnete und eigene Fenster meinen genau die angezeigte Spanne.
        let kennlinie = match self.kennlinie {
            Kennlinie::Linear if Some(f) != self.fenster => Kennlinie::LinearExakt,
            k => k,
        };
        let neg = if voi.is_some() { self.negativ != umkehren } else { self.dunkelt(umkehren) };
        let stufe = |roh: i64| {
            let g = match voi {
                Some(t) => t.anteil(self.um(roh).round() as i64),
                None => helligkeit(self.um(roh), f, kennlinie),
            };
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
        self.abstand.map(|(z, s)| z / s).or(self.verhaeltnis).unwrap_or(1.0)
    }

    /// Strecke zwischen zwei Bildkoordinaten: (Länge, Einheit)
    pub fn strecke(&self, a: (f64, f64), b: (f64, f64)) -> (f64, &'static str) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        match self.abstand {
            Some((z, s)) => ((dx * s).hypot(dy * z), if self.am_detektor { "mm (Detektor)" } else { "mm" }),
            None if self.seitenverhaeltnis() != 1.0 => (dx.hypot(dy * self.seitenverhaeltnis()), "Bildpunktbreiten"),
            None => (dx.hypot(dy), "Bildpunkte"),
        }
    }
}

/// Helligkeit 0…1 nach DICOM PS3.3 C.11.2.1
pub fn helligkeit(x: f64, f: Fenster, k: Kennlinie) -> f64 {
    let (c, w) = (f.mitte, f.breite);
    let y = match k {
        Kennlinie::Linear if w > 1.0 => (x - (c - 0.5)) / (w - 1.0) + 0.5,
        // Breite 1 ist eine reine Schwelle
        Kennlinie::Linear if w == 1.0 => {
            if x > c - 0.5 { 1.0 } else { 0.0 }
        }
        Kennlinie::Linear | Kennlinie::LinearExakt => (x - c) / w + 0.5,
        Kennlinie::Sigmoid => 1.0 / (1.0 + (-4.0 * (x - c) / w).exp()),
    };
    y.clamp(0.0, 1.0)
}

fn farbe(q: &Quelle, n: usize) -> Result<Vec<u8>> {
    ensure!(!q.vorzeichen, "Farbbilder mit Vorzeichen werden nicht unterstützt");
    let je = q.belegt as usize / 8;
    ensure!(q.belegt == 8 || q.belegt == 16, "Farbbilder mit {} Bit werden nicht unterstützt", q.belegt);
    ensure!(q.daten.len() >= n * 3 * je, "Bilddaten unvollständig");
    // Für YBR nennt die Norm Formeln nur mit 8 Bit
    ensure!(q.art == PhotometricInterpretation::Rgb || q.bits == 8, "{} mit {} Bit wird nicht unterstützt", q.art, q.bits);
    let (sch, max) = (q.hoch + 1 - q.bits, (1u32 << q.bits) - 1);
    let probe = |i: usize| -> u8 {
        let roh = if je == 1 { q.daten[i] as u32 } else { u16::from_le_bytes([q.daten[2 * i], q.daten[2 * i + 1]]) as u32 };
        let v = (roh >> sch) & max;
        if max == 255 { v as u8 } else { ((v * 255 + max / 2) / max) as u8 }
    };
    let mut v: Vec<u8> = if q.planar == PlanarConfiguration::Standard {
        (0..n * 3).map(probe).collect()
    } else {
        (0..n).flat_map(|i| [probe(i), probe(n + i), probe(2 * n + i)]).collect()
    };
    match &q.art {
        PhotometricInterpretation::Rgb => {}
        PhotometricInterpretation::YbrFull => {
            for p in v.chunks_exact_mut(3) {
                let (y, b, r) = (p[0] as f64, p[1] as f64 - 128.0, p[2] as f64 - 128.0);
                p[0] = (y + 1.402 * r).round() as u8;
                p[1] = (y - 0.344136 * b - 0.714136 * r).round() as u8;
                p[2] = (y + 1.772 * b).round() as u8;
            }
        }
        art => bail!("Farbformat {art} wird noch nicht unterstützt"),
    }
    Ok(v)
}

/// Patient Orientation (0020,0020), PS3.3 C.7.6.1.1.1: Richtung der Zeilen und der Spalten, z. B. „L\\F“.
/// Ergebnis wie `Lage::raender`: links, rechts, oben, unten.
fn randangabe(s: &str) -> Option<[String; 4]> {
    let (r, u) = s.split_once('\\')?;
    let gegen = |s: &str| -> Option<String> {
        s.chars()
            .map(|c| {
                Some(match c {
                    'L' => 'R',
                    'R' => 'L',
                    'A' => 'P',
                    'P' => 'A',
                    'H' => 'F',
                    'F' => 'H',
                    _ => return None,
                })
            })
            .collect()
    };
    let (r, u) = (r.trim(), u.trim());
    // Je Angabe jede Körperachse höchstens einmal, und die Hauptachsen müssen verschieden sein
    let achse = |c: char| "LRAPHF".find(c).map(|i| i / 2);
    let einmalig = |s: &str| s.char_indices().all(|(i, c)| s[..i].chars().all(|d| achse(d) != achse(c)));
    if r.is_empty() || u.is_empty() || !r.is_ascii() || !u.is_ascii() || !einmalig(r) || !einmalig(u) {
        return None;
    }
    if achse(r.chars().next()?) == achse(u.chars().next()?) {
        return None;
    }
    Some([gegen(r)?, r.into(), gegen(u)?, u.into()])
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
        let f = |ts: &str, d: &str| farbformat(&format!("1.2.840.10008.1.2.{ts}"), d);
        assert_eq!(f("5", "YBR_FULL").unwrap(), YbrFull);
        assert_eq!(f("1.98", "YBR_FULL").unwrap(), YbrFull);
        assert_eq!(f("4.70", "RGB").unwrap(), Rgb);
        for ts in ["4.90", "4.93", "4.203"] {
            assert_eq!(f(ts, "YBR_RCT").unwrap(), Rgb);
            assert_eq!(f(ts, "YBR_FULL").unwrap(), YbrFull);
        }
        for ts in ["5", "4.70", "4.80"] {
            assert!(f(ts, "YBR_RCT").is_err() && f(ts, "YBR_FULL_422").is_err());
        }
    }

    #[test]
    fn farben_in_jpeg() {
        use ColorTransform::{RGB, YCbCr};
        let k = |adobe, jfif, grob, kennungen: &[u8]| Kopf { adobe, jfif, grob, kennungen: kennungen.to_vec(), ..Kopf::default() };
        let n = [1u8, 2, 3];
        assert_eq!(jpeg_farben(&k(Some(0), false, false, &n), "RGB"), (RGB, false));
        assert_eq!(jpeg_farben(&k(None, false, false, b"RGB"), "RGB"), (RGB, false));
        assert_eq!(jpeg_farben(&k(Some(0), false, false, &n), "YBR_FULL_422"), (RGB, true));
        assert_eq!(jpeg_farben(&k(Some(1), false, false, &n), "RGB"), (YCbCr, false));
        assert_eq!(jpeg_farben(&k(None, true, false, &n), "RGB"), (YCbCr, false));
        assert_eq!(jpeg_farben(&k(None, false, true, &n), "RGB"), (YCbCr, false));
        assert_eq!(jpeg_farben(&k(None, false, false, &n), "YBR_FULL_422"), (YCbCr, false));
        assert_eq!(jpeg_farben(&k(None, false, false, &n), "RGB"), (YCbCr, true));
        // JFIF und RGB-Belege widersprechen sich
        assert_eq!(jpeg_farben(&k(Some(0), true, false, &n), "RGB"), (YCbCr, true));
        assert_eq!(jpeg_farben(&k(None, true, false, b"RGB"), "RGB"), (YCbCr, true));
    }

    fn q<'a>(d: &'a [u8], art: PhotometricInterpretation, planar: PlanarConfiguration, belegt: u32, bits: u32) -> Quelle<'a> {
        let vorzeichen = false;
        Quelle { breite: 1, hoehe: 1, daten: d.into(), farben: 3, belegt, bits, hoch: bits - 1, vorzeichen, planar, art, hinweis: None }
    }

    #[test]
    fn ybr_und_flaechenweise_farben() {
        use PhotometricInterpretation::*;
        let s = PlanarConfiguration::Standard;
        assert_eq!(farbe(&q(&[128, 128, 128], YbrFull, s, 8, 8), 1).unwrap(), [128, 128, 128]);
        assert_eq!(farbe(&q(&[76, 85, 255], YbrFull, s, 8, 8), 1).unwrap(), [254, 0, 0]);
        let p = PlanarConfiguration::PixelFirst;
        assert_eq!(farbe(&q(&[1, 2, 3, 4, 5, 6], Rgb, p, 8, 8), 2).unwrap(), [1, 3, 5, 2, 4, 6]);
        assert!(farbe(&q(&[0; 12], YbrFull422, s, 8, 8), 2).is_err());
    }

    #[test]
    fn farben_mit_16_bit() {
        use PhotometricInterpretation::*;
        let s = PlanarConfiguration::Standard;
        // 65535, 32896 (= 128 × 257), 0
        let d = [0xFF, 0xFF, 0x80, 0x80, 0, 0];
        assert_eq!(farbe(&q(&d, Rgb, s, 16, 16), 1).unwrap(), [255, 128, 0]);
        // 12 von 16 Bit: 4095 ist volle Helligkeit
        assert_eq!(farbe(&q(&[0xFF, 0x0F, 0, 0, 0xFF, 0x0F], Rgb, s, 16, 12), 1).unwrap(), [255, 0, 255]);
        assert!(farbe(&q(&d, YbrFull, s, 16, 16), 1).is_err());
    }

    #[test]
    fn ybr422_reihenfolge() {
        assert_eq!(ybr422(&[10, 20, 30, 40], 2, 1).unwrap(), [10, 30, 40, 20, 30, 40]);
        assert!(ybr422(&[0; 6], 3, 1).is_err());
        assert!(ybr422(&[0; 6], 4, 1).is_err());
    }

    #[test]
    fn jpegls_anordnung_der_farben() {
        use charls::{CharLS, FrameInfo, InterleaveMode};
        let info = || FrameInfo { width: 4, height: 2, bits_per_sample: 8, component_count: 3 };
        let punkte: Vec<u8> = (0..8).flat_map(|i| [i, 100 + i, 200 + i]).collect();
        let flaechen: Vec<u8> = [0u8, 100, 200].iter().flat_map(|b| (0..8).map(move |i| b + i)).collect();
        for (art, ein, flach) in [
            (InterleaveMode::None, &flaechen, true),
            (InterleaveMode::Line, &punkte, false),
            (InterleaveMode::Sample, &punkte, false),
        ] {
            let mut c = CharLS::default();
            c.set_interleave_mode(art).unwrap();
            let d = c.encode(info(), 0, ein).unwrap();
            assert_eq!(Kopf::lies(&d).unwrap().flaechenweise, Some(flach), "{art:?}");
            // Der Dekoder liefert dieselbe Anordnung zurück
            assert_eq!(&CharLS::default().decode(&d).unwrap(), ein, "{art:?}");
        }
    }

    #[test]
    fn seiten_bei_roentgen() {
        // Übliche Ansicht: linke Patientenseite rechts im Bild, Füße unten
        assert_eq!(randangabe("L\\F").unwrap(), ["R", "L", "H", "F"]);
        assert_eq!(randangabe("R\\F").unwrap(), ["L", "R", "H", "F"]);
        assert_eq!(randangabe("AR\\FP").unwrap(), ["PL", "AR", "HA", "FP"]);
        for x in ["L", "L\\R", "LR\\F", "L\\L", "LL\\F"] {
            assert_eq!(randangabe(x), None, "{x}");
        }
        assert_eq!(randangabe("X\\F"), None);
        assert_eq!(randangabe("\\F"), None);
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
        // Breite 1 ist eine Schwelle: ab der Mitte weiß
        let eins = Fenster { mitte: 5.0, breite: 1.0 };
        assert_eq!([4.0, 5.0, 6.0].map(|x| helligkeit(x, eins, Kennlinie::Linear)), [0.0, 1.0, 1.0]);
    }
}
