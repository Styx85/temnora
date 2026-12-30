//! Name, Version und Urheber für Startseite und Info. Bekannt seit dem Bau: keine Systemuhr, keine Pfade.
use crate::modell;

pub const NAME: &str = "Temnora DICOM Viewer";
pub const URHEBER: &str = "Styx85";
pub const ZWECK: &str = "Kein Medizinprodukt, nicht zur Befundung";
/// Beide leer, wenn ohne Git gebaut
const COMMIT: &str = env!("TEMNORA_COMMIT");
const DATUM: &str = env!("TEMNORA_DATUM");

fn version_aus(version: &str, commit: &str, datum: &str) -> String {
    if commit.is_empty() {
        return format!("Version {version}");
    }
    format!("Version {version} · Build {commit} vom {}", modell::datum(&datum.replace('-', "")))
}

fn urheber_aus(datum: &str) -> String {
    match datum.get(..4).and_then(|j| j.parse::<u32>().ok()) {
        Some(j) if j > 2026 => format!("© 2026–{j} {URHEBER}"),
        _ => format!("© 2026 {URHEBER}"),
    }
}

/// „+“ am Build: enthielt Änderungen, die in keinem Commit stehen
pub fn version() -> String {
    version_aus(env!("CARGO_PKG_VERSION"), COMMIT, DATUM)
}

pub fn urheber() -> String {
    urheber_aus(DATUM)
}

/// Zum Kopieren, etwa für eine Fehlermeldung
pub fn angaben() -> String {
    format!(
        "{NAME}\n{}\n{}\n{ZWECK}\n\nSystem: {} {}\nGTK {}.{}.{}, libadwaita {}.{}.{}\n",
        version(),
        urheber(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version(),
        adw::major_version(),
        adw::minor_version(),
        adw::micro_version()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angaben_mit_und_ohne_git() {
        assert_eq!(version_aus("0.1.0", "547ad604+", "2026-12-29"), "Version 0.1.0 · Build 547ad604+ vom 29.12.2026");
        assert_eq!(version_aus("0.1.0", "", ""), "Version 0.1.0");
        assert_eq!(urheber_aus(""), "© 2026 Styx85");
        assert_eq!(urheber_aus("2026-12-29"), "© 2026 Styx85");
        assert_eq!(urheber_aus("2028-01-02"), "© 2026–2028 Styx85");
    }
}
