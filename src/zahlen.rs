//! Zahlen lesen und schreiben, wie es die Ländereinstellung des Systems für Zahlen vorsieht.
//! Nur für Eingabe und Anzeige; Zahlen in DICOM-Dateien haben immer einen Punkt.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zeichen {
    pub dezimal: char,
    pub gruppe: Option<char>,
}

fn leer(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}')
}

fn ziffern(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

impl Zeichen {
    /// Ländereinstellung C/POSIX
    pub const C: Zeichen = Zeichen { dezimal: '.', gruppe: None };

    /// Aus den Angaben des Systems; Unbrauchbares wird zu C
    fn aus(dezimal: &str, gruppe: &str) -> Self {
        let eins = |s: &str| {
            let mut c = s.chars();
            c.next().filter(|x| c.next().is_none() && !x.is_alphanumeric())
        };
        let Some(d) = eins(dezimal) else { return Self::C };
        Zeichen { dezimal: d, gruppe: eins(gruppe).filter(|g| *g != d) }
    }

    /// Nur im Hauptfaden nach dem Start von GTK, das die Ländereinstellung lädt
    #[cfg(unix)]
    pub fn system() -> Self {
        let text = |p: *const std::ffi::c_char| {
            if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned() }
        };
        // SAFETY: localeconv liefert nie null; die Texte werden sofort kopiert
        let l = unsafe { &*libc::localeconv() };
        Self::aus(&text(l.decimal_point), &text(l.thousands_sep))
    }

    /// Regionseinstellung samt eigener Anpassungen des Benutzers
    #[cfg(windows)]
    pub fn system() -> Self {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocaleInfoEx(name: *const u16, art: u32, puffer: *mut u16, laenge: i32) -> i32;
        }
        let text = |art| {
            let mut p = [0u16; 8];
            // SAFETY: null heißt „Einstellung des Benutzers“, die Länge stimmt mit dem Puffer überein
            let n = unsafe { GetLocaleInfoEx(std::ptr::null(), art, p.as_mut_ptr(), p.len() as i32) };
            String::from_utf16_lossy(&p[..(n - 1).max(0) as usize])
        };
        // LOCALE_SDECIMAL, LOCALE_STHOUSAND
        Self::aus(&text(0xE), &text(0xF))
    }

    fn trennt(&self, c: char) -> bool {
        let apostroph = |c| matches!(c, '\'' | '’');
        match self.gruppe {
            _ if *self == Self::C => false,
            Some(g) if c == g || (apostroph(c) && apostroph(g)) => true,
            _ => leer(c),
        }
    }

    /// Lehnt alles ab, was hier nicht eindeutig gültig ist, und nennt die richtige Schreibweise
    pub fn lies(&self, s: &str) -> Result<f64, String> {
        let s = s.trim();
        let (ganz, bruch) = s.split_once(self.dezimal).map_or((s, None), |(g, b)| (g, Some(b)));
        let trenner: Vec<char> = ganz.chars().filter(|c| self.trennt(*c)).collect();
        let gruppen: Vec<&str> = ganz.split(|c| self.trennt(c)).collect();
        let gueltig = gruppen.iter().all(|g| ziffern(g))
            && bruch.is_none_or(ziffern)
            && (trenner.is_empty()
                || (gruppen[0].len() <= 3
                    && !gruppen[0].starts_with('0')
                    && gruppen[1..].iter().all(|g| g.len() == 3)
                    && trenner.iter().all(|c| *c == trenner[0] || (leer(*c) && leer(trenner[0])))));
        // C heißt oft nur, dass die Ländereinstellung fehlt: Dann könnte „3.700“ auch 3700 heißen
        let unklar = *self == Self::C && bruch.is_some_and(|b| b.len() == 3) && ganz != "0";
        if gueltig && !unklar && let Ok(z) = format!("{}.{}", gruppen.concat(), bruch.unwrap_or("0")).parse() {
            return Ok(z);
        }
        // Drei Ziffern nach dem falschen Zeichen könnten eine Tausendergruppe sein: kein Vorschlag
        if let Some((a, b)) = s.split_once(['.', ',']).filter(|(a, b)| ziffern(a) && ziffern(b) && (b.len() != 3 || *a == "0")) {
            return Err(format!("Bitte {a}{}{b} schreiben", self.dezimal));
        }
        Err(format!("Bitte eine Zahl wie 3700 oder 3{}7 schreiben", self.dezimal))
    }

    /// Ohne Tausenderzeichen und überflüssige Nullen
    pub fn text(&self, v: f64, stellen: usize) -> String {
        let s = format!("{v:.stellen$}");
        let mut s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        // Damit `lies` es wieder annimmt
        if *self == Self::C && s.split_once('.').is_some_and(|(g, b)| b.len() == 3 && g != "0") {
            s.push('0');
        }
        s.replace('.', &self.dezimal.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laender() {
        let de = Zeichen::aus(",", ".");
        let us = Zeichen::aus(".", ",");
        let ch = Zeichen::aus(".", "’");
        let fr = Zeichen::aus(",", "\u{202f}");
        let c = Zeichen::aus(".", "");
        assert_eq!(c, Zeichen::C);
        for (z, s, soll) in [
            (de, "3.700", 3700.0),
            (de, "3,7", 3.7),
            (de, "3,700", 3.7),
            (de, " 1.234.567,25 ", 1234567.25),
            (de, "3\u{a0}700", 3700.0),
            (us, "3,700", 3700.0),
            (us, "3.700", 3.7),
            (us, "1,234.5", 1234.5),
            (ch, "3’700.5", 3700.5),
            (ch, "3'700", 3700.0),
            (ch, "3.700", 3.7),
            (fr, "3\u{202f}700,5", 3700.5),
            (fr, "3 700", 3700.0),
            (c, "3.70", 3.7),
            (c, "0.125", 0.125),
            (us, "0.125", 0.125),
            (c, "3700", 3700.0),
        ] {
            assert_eq!(z.lies(s), Ok(soll), "{z:?} {s}");
        }
        for (z, s, wort) in [
            (de, "3.7", "Bitte 3,7 schreiben"),
            (de, "0.370", "Bitte 0,370 schreiben"),
            (us, "3,7", "Bitte 3.7 schreiben"),
            (c, "3,700", "wie 3700 oder 3.7"),
            (c, "3.700", "wie 3700 oder 3.7"),
            (c, "3 700", "wie"),
            (fr, "3.700", "wie 3700 oder 3,7"),
            (ch, "3,700", "wie"),
            (de, "1.0000", "Bitte 1,0000"),
            (de, "1234.567", "wie"),
            (de, "1.234.56", "wie"),
            (de, "1.234 567", "wie"),
            (de, "1,234.567", "wie"),
            (de, "1,2,3", "wie"),
            (de, "", "wie"),
            (de, ",5", "wie"),
            (de, "5,", "wie"),
            (de, "-5", "wie"),
            (de, "1e3", "wie"),
            (de, "NaN", "wie"),
        ] {
            let r = z.lies(s).unwrap_err();
            assert!(r.contains(wort), "{z:?} {s}: {r}");
        }
        // Hin und zurück derselbe Wert
        for z in [de, us, ch, fr, c] {
            for v in [3700.0, 3.7, 0.125, 72.125, 72.5, 1234567.25, 370.123456, 100.0] {
                assert_eq!(z.lies(&z.text(v, 9)), Ok(v), "{z:?} {v}");
            }
        }
        assert_eq!((de.text(109.7700, 3), de.text(100.0, 0)), ("109,77".into(), "100".into()));
    }
}
