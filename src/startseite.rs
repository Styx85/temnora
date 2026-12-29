//! Inhalt des Fensters, solange noch keine Bilder da sind: Name und Version, Öffnen, Fortschritt beim ersten Laden.
use crate::programm;
use adw::prelude::*;

#[derive(Clone)]
pub struct Startseite {
    pub seite: adw::StatusPage,
    teile: gtk::Stack,
    balken: gtk::ProgressBar,
    pub stand: gtk::Label,
    pub abbrechen: gtk::Button,
}

fn knopf(text: &str, aktion: &str, klassen: &[&str]) -> gtk::Button {
    gtk::Button::builder()
        .label(text)
        .halign(gtk::Align::Center)
        .css_classes(klassen.iter().copied().collect::<Vec<_>>())
        .action_name(aktion)
        .build()
}

fn text(t: &str, klassen: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(t)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(klassen.iter().copied().collect::<Vec<_>>())
        .build()
}

impl Startseite {
    pub fn neu(symbol: &str) -> Self {
        let kasten = || gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
        let oeffnen = kasten();
        oeffnen.append(&knopf("Ordner öffnen …", "win.oeffnen", &["suggested-action", "pill"]));
        oeffnen.append(&knopf("Aus PACS öffnen …", "win.pacs", &["pill"]));
        oeffnen.append(&text("Oder Ordner und Dateien hierher ziehen", &["dim-label"]));

        let laden = kasten();
        let balken = gtk::ProgressBar::builder().width_request(240).halign(gtk::Align::Center).build();
        let stand = text("", &["numeric"]);
        let abbrechen = gtk::Button::builder().label("Abbrechen").halign(gtk::Align::Center).css_classes(["pill"]).build();
        laden.append(&balken);
        laden.append(&stand);
        laden.append(&abbrechen);

        let teile = gtk::Stack::new();
        teile.add_named(&oeffnen, Some("oeffnen"));
        teile.add_named(&laden, Some("laden"));
        let unten = kasten();
        unten.set_spacing(24);
        unten.append(&text(programm::ZWECK, &["caption"]));
        unten.append(&teile);
        let seite = adw::StatusPage::builder()
            .icon_name(symbol)
            .title(programm::NAME)
            .description(format!("{}\n{}", programm::version(), programm::urheber()))
            .child(&unten)
            .build();
        Startseite { seite, teile, balken, stand, abbrechen }
    }

    pub fn laedt(&self) -> bool {
        self.teile.visible_child_name().as_deref() == Some("laden")
    }

    /// Zurück zu den Knöpfen zum Öffnen
    pub fn bereit(&self) {
        self.teile.set_visible_child_name("oeffnen");
    }

    /// None: Zahl der Dateien noch unbekannt
    pub fn fortschritt(&self, stand: Option<(usize, usize)>) {
        let (i, n) = stand.unwrap_or_default();
        self.balken.set_fraction(i as f64 / n.max(1) as f64);
        self.stand.set_label(&if stand.is_some() { format!("{i} von {n} Dateien gelesen") } else { "Dateien werden gesucht …".into() });
        self.teile.set_visible_child_name("laden");
    }
}
