//! Dialog: Studien in einem PACS suchen und öffnen.
use crate::dicomweb::{Geladen, Klient, Studie, Suche};
use crate::hauptfenster::{Hauptfenster, unlesbar};
use crate::modell::{Serie, lies_pfade};
use crate::zwischenspeicher::Ordner;
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub struct Pacs(Rc<Teile>);

pub struct Teile {
    dialog: adw::Dialog,
    server: adw::ExpanderRow,
    pub adresse: adw::EntryRow,
    pub benutzer: adw::EntryRow,
    /// Bleibt nur im Arbeitsspeicher, solange Tomela läuft
    pub kennwort: adw::PasswordEntryRow,
    pub unverschluesselt: adw::SwitchRow,
    pub name: adw::EntryRow,
    pub patient_id: adw::EntryRow,
    pub datum: adw::EntryRow,
    pub suchen: gtk::Button,
    pub ergebnis: gtk::ListBox,
    pub meldung: gtk::Label,
    balken: gtk::ProgressBar,
    studien: RefCell<Vec<Studie>>,
    abbruch: RefCell<Arc<AtomicBool>>,
    lauf: Cell<u64>,
}

fn einstellungen() -> PathBuf {
    glib::user_config_dir().join("tomela").join("pacs.ini")
}

pub fn wurzel() -> PathBuf {
    glib::user_cache_dir().join("tomela").join("pacs")
}

enum Stand {
    Bild(usize, usize),
    Fertig(anyhow::Result<(Ordner, Vec<Serie>, Option<String>)>),
}

/// Alles, was der Betrachter über diese Studie wissen muss; None, wenn alles stimmt
fn warnung(s: &Studie, g: &Geladen, serien: &[Serie], kaputt: usize) -> Option<String> {
    let mut w = Vec::new();
    if g.fehlend > 0 {
        let grund = g.erster_fehler.as_ref().map(|g| format!(" ({g})")).unwrap_or_default();
        let bilder = if g.fehlend == 1 { "1 Objekt fehlt".into() } else { format!("{} Objekte fehlen", g.fehlend) };
        w.push(format!("Studie unvollständig: {bilder}{grund}"));
    } else if g.ungeprueft {
        w.push("Vollständigkeit nicht prüfbar: Der Server nennt keine Zahl".into());
    }
    w.extend(unlesbar(kaputt));
    // Der Server kann Name oder ID korrigiert haben, ohne die Dateien zu ändern, oder etwas ist verwechselt
    let anders = |soll: &str, ist: &str| !soll.is_empty() && soll.trim().to_lowercase() != ist.trim().to_lowercase();
    if serien.iter().any(|x| anders(&s.patient, &x.patient) || anders(&s.patient_id, &x.patient_id)) {
        w.push("Achtung: Patient in den Bildern weicht von der Trefferliste ab".into());
    }
    (!w.is_empty()).then(|| w.join("\n"))
}

impl Pacs {
    pub fn neu(haupt: &Hauptfenster) -> Self {
        let feld = |t: &str| adw::EntryRow::builder().title(t).build();
        let (adresse, benutzer) = (feld("DICOMweb-Adresse (https://…/dicom-web)"), feld("Benutzername"));
        let kennwort = adw::PasswordEntryRow::builder().title("Kennwort (wird nicht gespeichert)").build();
        let unverschluesselt = adw::SwitchRow::builder()
            .title("Unverschlüsselte Verbindung erlauben")
            .subtitle("Kennwort und Patientendaten sind dann im Netz lesbar")
            .build();
        let server = adw::ExpanderRow::builder().title("Server").build();
        for z in [adresse.upcast_ref::<gtk::Widget>(), benutzer.upcast_ref(), kennwort.upcast_ref(), unverschluesselt.upcast_ref()] {
            server.add_row(z);
        }
        let g_server = adw::PreferencesGroup::new();
        g_server.add(&server);

        let (name, patient_id) = (feld("Name (Nachname, Vorname)"), feld("Patienten-ID"));
        let datum = feld("Datum oder Bereich (01.12.2026-29.12.2026)");
        let g_suche = adw::PreferencesGroup::new();
        for z in [&name, &patient_id, &datum] {
            g_suche.add(z);
        }
        let suchen = gtk::Button::builder().label("Suchen").halign(gtk::Align::Center).css_classes(["suggested-action", "pill"]).build();
        let meldung = gtk::Label::builder().wrap(true).selectable(true).visible(false).build();
        let balken = gtk::ProgressBar::builder().visible(false).build();
        let ergebnis = gtk::ListBox::builder()
            .css_classes(["boxed-list"])
            .selection_mode(gtk::SelectionMode::None)
            .visible(false)
            .build();
        let kasten = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();
        for z in [g_server.upcast_ref::<gtk::Widget>(), g_suche.upcast_ref(), suchen.upcast_ref(), meldung.upcast_ref(), balken.upcast_ref(), ergebnis.upcast_ref()] {
            kasten.append(z);
        }
        let seite = adw::ToolbarView::builder()
            .content(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&kasten).build())
            .build();
        seite.add_top_bar(&adw::HeaderBar::new());
        let dialog = adw::Dialog::builder().title("Aus PACS öffnen").content_width(620).content_height(680).child(&seite).build();

        let datei = glib::KeyFile::new();
        if datei.load_from_file(einstellungen(), glib::KeyFileFlags::NONE).is_ok() {
            let t = |k| datei.string("server", k).unwrap_or_default();
            adresse.set_text(&t("adresse"));
            benutzer.set_text(&t("benutzer"));
            unverschluesselt.set_active(datei.boolean("server", "unverschluesselt").unwrap_or(false));
        }
        server.set_expanded(adresse.text().is_empty() || !benutzer.text().is_empty());

        let p = Pacs(Rc::new(Teile {
            dialog,
            server,
            adresse,
            benutzer,
            kennwort,
            unverschluesselt,
            name,
            patient_id,
            datum,
            suchen,
            ergebnis,
            meldung,
            balken,
            studien: RefCell::default(),
            abbruch: RefCell::default(),
            lauf: Cell::default(),
        }));
        let schwach = Rc::downgrade(&p.0);
        let suche = move || {
            if let Some(t) = schwach.upgrade() {
                Pacs(t).suche();
            }
        };
        for f in [&p.0.name, &p.0.patient_id, &p.0.datum] {
            let suche = suche.clone();
            f.connect_entry_activated(move |_| suche());
        }
        p.0.kennwort.connect_entry_activated({
            let suche = suche.clone();
            move |_| suche()
        });
        p.0.suchen.connect_clicked(move |_| suche());
        let (schwach, h) = (Rc::downgrade(&p.0), haupt.schwach());
        p.0.ergebnis.connect_row_activated(move |_, z| {
            let (Some(t), Some(h)) = (schwach.upgrade(), h.stark()) else { return };
            let s = t.studien.borrow().get(z.index() as usize).cloned();
            if let Some(s) = s {
                Pacs(t).oeffne(&h, s);
            }
        });
        // Schließen bricht ein laufendes Laden ab
        let schwach = Rc::downgrade(&p.0);
        p.0.dialog.connect_closed(move |_| {
            if let Some(t) = schwach.upgrade() {
                Pacs(t).neuer_lauf();
            }
        });
        p
    }

    pub fn teile(&self) -> &Teile {
        &self.0
    }

    pub fn zeige(&self, fenster: &impl IsA<gtk::Widget>) {
        self.0.dialog.present(Some(fenster));
        if !self.0.adresse.text().is_empty() {
            self.0.name.grab_focus();
        }
    }

    pub fn beende(&self) {
        self.0.abbruch.borrow().store(true, Ordering::Relaxed);
    }

    /// Bricht Laufendes ab; dessen Ergebnis wird danach verworfen.
    fn neuer_lauf(&self) -> (u64, Arc<AtomicBool>) {
        let t = &self.0;
        let a = Arc::new(AtomicBool::new(false));
        t.abbruch.replace(a.clone()).store(true, Ordering::Relaxed);
        t.lauf.set(t.lauf.get() + 1);
        t.balken.set_visible(false);
        t.suchen.set_sensitive(true);
        t.ergebnis.set_sensitive(true);
        (t.lauf.get(), a)
    }

    fn melde(&self, text: &str, fehler: bool) {
        let m = &self.0.meldung;
        m.set_text(text);
        m.set_visible(!text.is_empty());
        if fehler { m.add_css_class("error") } else { m.remove_css_class("error") }
    }

    fn klient(&self) -> anyhow::Result<Klient> {
        let t = &self.0;
        let (b, k) = (t.benutzer.text(), t.kennwort.text());
        let anmeldung = (!b.is_empty()).then_some((b.as_str(), k.as_str()));
        Klient::neu(&t.adresse.text(), anmeldung, t.unverschluesselt.is_active())
    }

    fn speichere(&self) {
        let t = &self.0;
        let d = glib::KeyFile::new();
        d.set_string("server", "adresse", t.adresse.text().trim());
        d.set_string("server", "benutzer", &t.benutzer.text());
        d.set_boolean("server", "unverschluesselt", t.unverschluesselt.is_active());
        let p = einstellungen();
        let _ = p.parent().map(std::fs::create_dir_all);
        if let Err(e) = d.save_to_file(&p) {
            glib::g_warning!("tomela", "Servereinstellungen nicht gespeichert: {e}");
        }
    }

    pub fn suche(&self) {
        let t = &self.0;
        let (lauf, _) = self.neuer_lauf();
        t.ergebnis.remove_all();
        t.ergebnis.set_visible(false);
        t.studien.borrow_mut().clear();
        let klient = match self.klient() {
            Ok(k) => k,
            Err(e) => return self.melde(&format!("{e:#}"), true),
        };
        let s = Suche { name: t.name.text().into(), patient_id: t.patient_id.text().into(), datum: t.datum.text().into() };
        if s.name.trim().is_empty() && s.patient_id.trim().is_empty() && s.datum.trim().is_empty() {
            return self.melde("Bitte Name, Patienten-ID oder Datum angeben", true);
        }
        self.melde("Suche läuft …", false);
        t.suchen.set_sensitive(false);
        let (sender, r) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = sender.send_blocking(klient.suche(&s));
        });
        let schwach = Rc::downgrade(&self.0);
        glib::spawn_future_local(async move {
            let Ok(erg) = r.recv().await else { return };
            let Some(t) = schwach.upgrade().filter(|t| t.lauf.get() == lauf) else { return };
            let p = Pacs(t);
            p.0.suchen.set_sensitive(true);
            match erg {
                Err(e) => p.melde(&format!("{e:#}"), true),
                Ok(e) => {
                    p.speichere();
                    // Die Verbindung klappt: Platz für die Treffer
                    p.0.server.set_expanded(false);
                    let n = e.studien.len();
                    p.melde(
                        &match (n, e.gekuerzt) {
                            (0, false) => "Keine Studie gefunden".into(),
                            (_, true) => format!("{n} Studien, es kann weitere geben. Bitte die Suche eingrenzen"),
                            (1, _) => "1 Studie".into(),
                            _ => format!("{n} Studien"),
                        },
                        e.gekuerzt,
                    );
                    for s in &e.studien {
                        p.0.ergebnis.append(&zeile(s));
                    }
                    p.0.ergebnis.set_visible(n > 0);
                    p.0.studien.replace(e.studien);
                }
            }
        });
    }

    fn oeffne(&self, haupt: &Hauptfenster, s: Studie) {
        let klient = match self.klient() {
            Ok(k) => k,
            Err(e) => return self.melde(&format!("{e:#}"), true),
        };
        let t = &self.0;
        let (lauf, abbruch) = self.neuer_lauf();
        t.balken.set_fraction(0.0);
        t.balken.set_visible(true);
        t.ergebnis.set_sensitive(false);
        self.melde("Studie wird geladen …", false);
        let (sender, r) = async_channel::unbounded();
        std::thread::spawn(move || {
            let erg = Ordner::neu(&wurzel()).and_then(|o| {
                let g = klient.lade(&s.uid, s.bilder, o.pfad(), &abbruch, |i, n| {
                    let _ = sender.send_blocking(Stand::Bild(i, n));
                })?;
                let (serien, kaputt) = lies_pfade(&[o.pfad().to_path_buf()], &abbruch, |_, _| {});
                anyhow::ensure!(!serien.is_empty(), "Die Studie enthält keine Bilder, die Tomela zeigen kann");
                let w = warnung(&s, &g, &serien, kaputt);
                Ok((o, serien, w))
            });
            let _ = sender.send_blocking(Stand::Fertig(erg));
        });
        let (schwach, h) = (Rc::downgrade(&self.0), haupt.schwach());
        glib::spawn_future_local(async move {
            while let Ok(m) = r.recv().await {
                let Some(t) = schwach.upgrade().filter(|t| t.lauf.get() == lauf) else { return };
                let p = Pacs(t);
                match m {
                    Stand::Bild(i, n) => {
                        p.0.balken.set_fraction(i as f64 / n.max(1) as f64);
                        p.melde(&format!("Bild {i} von {n} geladen"), false);
                    }
                    Stand::Fertig(Err(e)) => {
                        p.neuer_lauf();
                        p.melde(&format!("{e:#}"), true);
                    }
                    Stand::Fertig(Ok((ordner, serien, warnung))) => {
                        p.melde("", false);
                        p.0.dialog.close();
                        if let Some(h) = h.stark() {
                            h.zeige_studie(serien, ordner, warnung);
                        }
                    }
                }
            }
        });
    }
}

fn zeile(s: &Studie) -> adw::ActionRow {
    let verbinde = |v: &[&str]| v.iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    let geburt = if s.geburt.is_empty() { String::new() } else { format!("geb. {}", s.geburt) };
    let bilder = s.bilder.map(|n| format!("{n} Bilder")).unwrap_or_default();
    let z = adw::ActionRow::builder()
        .use_markup(false)
        .title(verbinde(&[if s.patient.is_empty() { "Ohne Namen" } else { &s.patient }, &geburt, &s.patient_id]))
        .subtitle(verbinde(&[&s.datum, &s.modalitaeten, &s.beschreibung, &bilder]))
        .activatable(true)
        .build();
    z.add_suffix(&gtk::Image::from_icon_name("tomela-weiter-symbolic"));
    z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnungen_zur_studie() {
        let s = Studie { patient: "Muster, Erika".into(), patient_id: "1".into(), ..Studie::default() };
        let serie = |name: &str, id: &str| Serie {
            uid: String::new(),
            studie_uid: String::new(),
            patient: name.into(),
            patient_id: id.into(),
            datum: String::new(),
            zeit: String::new(),
            studie: String::new(),
            modalitaet: String::new(),
            nummer: None,
            name: String::new(),
            bilder: Vec::new(),
            eigene: Default::default(),
        };
        let g = Geladen::default();
        assert_eq!(warnung(&s, &g, &[serie("MUSTER, Erika", "1")], 0), None);
        for falsch in [serie("Muster, Eva", "1"), serie("Muster, Erika", "2"), serie("Muster, Erika", "")] {
            assert!(warnung(&s, &g, &[serie("Muster, Erika", "1"), falsch], 0).unwrap().contains("weicht"));
        }
        let g = Geladen { fehlend: 3, erster_fehler: Some("Grund".into()), ungeprueft: true, ..Geladen::default() };
        assert_eq!(warnung(&s, &g, &[], 0).unwrap(), "Studie unvollständig: 3 Objekte fehlen (Grund)");
        let g = Geladen { ungeprueft: true, ..Geladen::default() };
        assert!(warnung(&s, &g, &[], 2).unwrap().contains("nicht prüfbar"));
    }
}
