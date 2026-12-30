//! Dialog „Aufnahme der PET-Serie“: wie sie aufgenommen und gerechnet wurde. Nur was in den Dateien steht, ohne Wertung.
use crate::eigene::Eigene;
use crate::modell::Serie;
use crate::suv::Zeitpunkte;
use crate::tags;
use crate::zahlen::Zeichen;
use adw::prelude::*;
use dicom_core::Tag;
use dicom_dictionary_std::tags as t;
use dicom_object::{InMemDicomObject, OpenFileOptions};
use gtk::{gio, glib};

#[derive(Debug, Clone, PartialEq)]
pub struct Zeile {
    pub titel: &'static str,
    pub wert: String,
}

const TEXTE: [(&str, Tag); 8] = [
    ("Hersteller", t::MANUFACTURER),
    ("Gerät", t::MANUFACTURER_MODEL_NAME),
    ("Rekonstruktion", t::RECONSTRUCTION_METHOD),
    ("Filter", t::CONVOLUTION_KERNEL),
    ("Verfahren der Schwächungskorrektur", t::ATTENUATION_CORRECTION_METHOD),
    ("Verfahren der Streukorrektur", t::SCATTER_CORRECTION_METHOD),
    ("Verfahren für zufällige Koinzidenzen", t::RANDOMS_CORRECTION_METHOD),
    ("Angewandte Korrekturen", t::CORRECTED_IMAGE),
];

/// Verschiedene Angaben in den Bildern einer Serie werden alle genannt; auch, wenn sie in einem Teil fehlen
fn vereint(werte: &[Option<String>]) -> String {
    let mut z: Vec<&str> = Vec::new();
    for w in werte.iter().flatten() {
        if !z.contains(&w.as_str()) {
            z.push(w);
        }
    }
    let luecke = werte.iter().any(Option::is_none);
    match z.len() {
        0 => "keine Angabe".into(),
        1..=4 => z.join(" / ") + if luecke { " (bei einem Teil der Bilder keine Angabe)" } else { "" },
        n => format!("{n} verschiedene Angaben"),
    }
}

/// Kleinster und größter Wert; `gleich` ist der Unterschied, der noch als Rundung gilt
fn spanne(werte: &[Option<f64>], gleich: f64, einheit: &str, z: &Zeichen) -> String {
    let da: Vec<f64> = werte.iter().flatten().copied().collect();
    let (a, b) = da.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    let text = match da.len() {
        0 => return "keine Angabe".into(),
        _ if b - a <= gleich => format!("{} {einheit}", z.text(a, 3)),
        _ => format!("{} bis {} {einheit}", z.text(a, 3), z.text(b, 3)),
    };
    text + if da.len() < werte.len() { " (bei einem Teil der Bilder keine Angabe)" } else { "" }
}

fn stunden(s: f64) -> String {
    let min = (s / 60.0).round() as i64;
    if min < 60 { format!("{min} min") } else { format!("{} h {} min", min / 60, min % 60) }
}

/// Von der Injektion bis zum Beginn der ersten Aufnahme
fn seit_injektion(zeiten: Result<Vec<Zeitpunkte>, String>, eigene: &Eigene) -> String {
    let zusatz = if eigene.injektion.is_some() { " (eigene Injektionszeit)" } else { "" };
    match zeiten.and_then(|z| Zeitpunkte::abstand(&z, eigene.injektion)) {
        Err(e) => format!("nicht bestimmbar: {e}"),
        Ok((s, _)) if s < 0.0 => format!("Aufnahme beginnt {} vor der Injektion{zusatz}", stunden(-s)),
        Ok((s, true)) => stunden(s) + " (ohne Datum in der Datei, weniger als ein Tag angenommen)",
        Ok((s, false)) => stunden(s) + zusatz,
    }
}

/// Liest die Kopfdaten aller Bilder der Serie; dauert, gehört in einen Arbeitsfaden
pub fn lies(serie: &Serie, eigene: &Eigene, z: &Zeichen) -> Result<Vec<Zeile>, String> {
    let mut pfade: Vec<_> = serie.bilder.iter().map(|b| b.pfad.clone()).collect();
    pfade.sort();
    pfade.dedup();
    let lade = |p: &std::path::Path| -> Option<InMemDicomObject> { Some(OpenFileOptions::new().read_until(t::PIXEL_DATA).open_file(p).ok()?.into_inner()) };
    let mut texte = vec![Vec::new(); TEXTE.len()];
    let mut zeiten = Vec::new();
    let (mut zeile, mut spalte, mut dicke, mut dauer) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for p in &pfade {
        let o = lade(p).ok_or("Eine Datei der Serie ist nicht mehr lesbar")?;
        if tags::ganz(&o, t::NUMBER_OF_FRAMES).is_some_and(|n| n > 1) || o.get(t::SHARED_FUNCTIONAL_GROUPS_SEQUENCE).is_some() {
            return Err("Angaben aus Mehrbilddateien werden noch nicht gelesen".into());
        }
        zeiten.push(Zeitpunkte::lies(&o));
        for ((_, tag), ziel) in TEXTE.iter().zip(&mut texte) {
            ziel.push(tags::text(&o, *tag).map(|s| s.split('\\').map(str::trim).collect::<Vec<_>>().join(", ")));
        }
        let positiv = |x: Option<f64>| x.filter(|x| *x > 0.0);
        let abstand = tags::zahlen(&o, t::PIXEL_SPACING);
        zeile.push(positiv(abstand.first().copied()));
        spalte.push(positiv(abstand.get(1).copied()));
        dicke.push(positiv(tags::zahl(&o, t::SLICE_THICKNESS)));
        dauer.push(positiv(tags::zahl(&o, t::ACTUAL_FRAME_DURATION)).map(|ms| ms / 1000.0));
    }
    let mut zeilen: Vec<Zeile> = TEXTE.iter().zip(&texte).map(|((titel, _), w)| Zeile { titel, wert: vereint(w) }).collect();
    let mut neu = |titel, wert| zeilen.push(Zeile { titel, wert });
    neu("Bildpunkt, Breite", spanne(&spalte, 1e-3, "mm", z));
    neu("Bildpunkt, Höhe", spanne(&zeile, 1e-3, "mm", z));
    neu("Schichtdicke", spanne(&dicke, 1e-3, "mm", z));
    neu("Aufnahmedauer je Bild", spanne(&dauer, 0.5, "s", z));
    neu("Injektion bis erste Aufnahme", seit_injektion(zeiten.into_iter().collect(), eigene));
    Ok(zeilen)
}

pub fn zeige(fenster: &adw::ApplicationWindow, serie: Serie, eigene: Eigene) -> adw::Dialog {
    let liste = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let welche = [if serie.name.is_empty() { "Ohne Bezeichnung" } else { &serie.name }, &serie.datum].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
    let titel = adw::WindowTitle::new("Aufnahme der PET-Serie", &welche);
    let warten = adw::StatusPage::builder().title("Angaben werden gelesen …").build();
    let fuss = gtk::Label::builder().label(if eigene.injektion.is_some() { "Angaben der Dateien und eigene Injektionszeit, ohne Wertung" } else { "Angaben der Dateien, ohne Wertung" }).css_classes(["caption", "dim-label"]).build();
    let kasten = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(12).margin_bottom(18).margin_start(18).margin_end(18).build();
    kasten.append(&liste);
    kasten.append(&fuss);
    let rolle = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&kasten).build();
    let stapel = gtk::Stack::new();
    stapel.add_child(&warten);
    stapel.add_child(&rolle);
    let inhalt = adw::ToolbarView::builder().content(&stapel).build();
    inhalt.add_top_bar(&adw::HeaderBar::builder().title_widget(&titel).build());
    let dialog = adw::Dialog::builder().title("Aufnahme der PET-Serie").content_width(480).content_height(720).child(&inhalt).build();
    let offen = dialog.downgrade();
    // Nur im Hauptfaden erlaubt
    let zeichen = Zeichen::system();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || lies(&serie, &eigene, &zeichen)).await;
        if offen.upgrade().is_none() {
            return;
        }
        match r.unwrap_or_else(|_| Err("Angaben konnten nicht gelesen werden".into())) {
            Ok(zeilen) => {
                for x in zeilen {
                    let z = adw::ActionRow::builder().use_markup(false).title(x.titel).subtitle(&x.wert).subtitle_selectable(true).build();
                    z.add_css_class("property");
                    liste.append(&z);
                }
                stapel.set_visible_child(&rolle);
            }
            Err(e) => warten.set_title(&glib::markup_escape_text(&e)),
        }
    });
    dialog.present(Some(fenster));
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verschiedene_angaben_werden_genannt() {
        let s = |x: &str| Some(x.to_string());
        assert_eq!(vereint(&[s("OSEM"), s("OSEM")]), "OSEM");
        assert_eq!(vereint(&[s("OSEM"), s("FBP"), s("OSEM")]), "OSEM / FBP");
        assert_eq!(vereint(&[s("OSEM"), None]), "OSEM (bei einem Teil der Bilder keine Angabe)");
        assert_eq!(vereint(&[None, None]), "keine Angabe");
        let z = Zeichen { dezimal: ',', gruppe: None };
        assert_eq!(spanne(&[Some(4.07283), Some(4.07284)], 1e-3, "mm", &z), "4,073 mm");
        assert_eq!(spanne(&[Some(120.0), Some(180.0)], 0.5, "s", &z), "120 bis 180 s");
        assert_eq!(spanne(&[Some(120.0), None], 0.5, "s", &z), "120 s (bei einem Teil der Bilder keine Angabe)");
        assert_eq!(spanne(&[None], 0.5, "s", &z), "keine Angabe");
    }

    /// Phantom: Injektion 12:00, erstes Bett 13:00, 180 s, 4 × 4 mm
    #[test]
    fn liest_die_angaben_der_serie() {
        let ordner = std::env::temp_dir().join(format!("temnora-aufnahme-{}", std::process::id()));
        std::fs::create_dir_all(&ordner).unwrap();
        let pfade = crate::testdaten::pet(&ordner, 1).unwrap();
        let (serien, _) = crate::modell::lies_pfade(&pfade, &Default::default(), |_, _| ());
        let z = Zeichen { dezimal: ',', gruppe: None };
        let wert = |e: &Eigene, titel: &str| lies(&serien[0], e, &z).unwrap().into_iter().find(|x| x.titel == titel).unwrap().wert;
        let datei = Eigene::default();
        assert_eq!(wert(&datei, "Injektion bis erste Aufnahme"), "1 h 0 min");
        assert_eq!(wert(&datei, "Aufnahmedauer je Bild"), "180 s");
        assert_eq!(wert(&datei, "Bildpunkt, Breite"), "4 mm");
        assert_eq!(wert(&datei, "Rekonstruktion"), "keine Angabe");
        assert_eq!(wert(&datei, "Angewandte Korrekturen"), "DCAL, ATTN, SCAT");
        let d = serien[0].dateiwerte().unwrap();
        let eigene = Eigene { injektion: Some(d.aufnahme - 45.0 * 60.0), ..datei };
        assert_eq!(wert(&eigene, "Injektion bis erste Aufnahme"), "45 min (eigene Injektionszeit)");
        let danach = Eigene { injektion: Some(d.aufnahme + 60.0), ..datei };
        assert_eq!(wert(&danach, "Injektion bis erste Aufnahme"), "Aufnahme beginnt 1 min vor der Injektion (eigene Injektionszeit)");
        std::fs::remove_dir_all(&ordner).unwrap();
        assert!(lies(&serien[0], &datei, &z).is_err());
    }
}
