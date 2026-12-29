//! Dialog „Angaben zur PET-Serie“: Werte der Datei und eigene Werte nebeneinander, mit Vorschau der Wirkung.
use crate::eigene::{Eingabe, NUKLIDE, datum_text, uhrzeit_text};
use crate::hauptfenster::Hauptfenster;
use crate::modell::Serie;
use crate::zahlen::Zeichen;
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

/// Eingabezeile, deren Titel den Wert der Datei nennt; leer gilt dieser
fn zeile(titel: &str, datei: Option<String>) -> adw::EntryRow {
    zeile_mit(titel, &format!(" · Datei: {}", datei.as_deref().unwrap_or("fehlt oder wechselt")), "Datei", "Wert der Datei verwenden")
}

fn zeile_mit(titel: &str, zusatz: &str, knopf: &str, tipp: &str) -> adw::EntryRow {
    let z = adw::EntryRow::builder().title(format!("{titel}{zusatz}")).use_markup(false).build();
    let k = gtk::Button::builder().label(knopf).tooltip_text(tipp).valign(gtk::Align::Center).css_classes(["flat"]).build();
    k.connect_clicked(glib::clone!(#[weak] z, move |_| z.set_text("")));
    z.bind_property("text", &k, "sensitive").transform_to(|_, t: &str| Some(!t.is_empty())).sync_create().build();
    z.add_suffix(&k);
    z
}

/// Zeigt hinter der Eingabe, welche Zahl verstanden wurde
fn zahlenzeile(z: Zeichen, einheit: &'static str, zeile: adw::EntryRow) -> adw::EntryRow {
    let echo = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
    zeile
        .bind_property("text", &echo, "label")
        .transform_to(move |_, t: &str| Some(z.lies(t).map(|v| format!("= {} {einheit}", z.text(v, 9))).unwrap_or_default()))
        .sync_create()
        .build();
    zeile.add_suffix(&echo);
    zeile
}

/// Wirkung in Worten; Err: warum es keinen SUV gibt
fn wirkung(alt: &Serie, neu: &Serie, z: &Zeichen) -> Result<String, String> {
    let neu = neu.suv().unwrap_or(Err("Keine PET-Serie".into()))?;
    let f = |x: f64| format!("{x:.4e}").replace('.', &z.dezimal.to_string());
    let spanne = |v: &[f64]| {
        let (a, b) = v.iter().fold((f64::INFINITY, 0.0f64), |(a, b), x| (a.min(*x), b.max(*x)));
        if b / a - 1.0 < 1e-6 { f(a) } else { format!("{} bis {}", f(a), f(b)) }
    };
    let Some(Ok(alt)) = alt.suv() else {
        return Ok(format!("SUV-Faktor bisher: keiner\nSUV-Faktor neu: {}", spanne(&neu)));
    };
    let q: Vec<f64> = neu.iter().zip(&alt).map(|(n, a)| (n / a - 1.0) * 100.0).collect();
    let (a, b) = q.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    let p = |x: f64| format!("{x:+.1} %").replace("-0.0", "+0.0").replace('.', &z.dezimal.to_string());
    let anders = if b - a < 0.05 { p(a) } else { format!("je nach Bild {} bis {}", p(a), p(b)) };
    Ok(format!("SUV-Faktor der Datei: {}\nSUV-Faktor neu: {}\nÄnderung: {anders}", spanne(&alt), spanne(&neu)))
}

pub struct Felder {
    pub dialog: adw::Dialog,
    pub datum: adw::EntryRow,
    pub uhrzeit: adw::EntryRow,
    pub nuklid: adw::ComboRow,
    pub gewicht: adw::EntryRow,
    pub groesse: adw::EntryRow,
    pub dosis: adw::EntryRow,
    pub rest: adw::EntryRow,
    pub restzeit: adw::EntryRow,
    pub ergebnis: gtk::Label,
    pub uebernehmen: gtk::Button,
}

impl Felder {
    fn zeilen(&self) -> [&adw::EntryRow; 7] {
        [&self.datum, &self.uhrzeit, &self.gewicht, &self.groesse, &self.dosis, &self.rest, &self.restzeit]
    }

    fn eingabe(&self) -> Eingabe {
        let t = |z: &adw::EntryRow| z.text().to_string();
        Eingabe {
            datum: t(&self.datum),
            uhrzeit: t(&self.uhrzeit),
            nuklid: (self.nuklid.selected() as usize).checked_sub(1).and_then(|i| NUKLIDE.get(i)),
            gewicht: t(&self.gewicht),
            groesse: t(&self.groesse),
            dosis: t(&self.dosis),
            rest: t(&self.rest),
            restzeit: t(&self.restzeit),
        }
    }
}

/// None, wenn die gezeigte Serie keine änderbaren Angaben hat
pub fn zeige(h: &Hauptfenster) -> Option<Rc<Felder>> {
    let ansicht = h.ansicht().clone();
    let nr = ansicht.serie()?;
    // Ohne eigene Angaben: Vergleich ist immer die Datei
    let alle = h.serien();
    let serie = Rc::new(alle.get(nr)?.clone());
    let d = serie.dateiwerte()?;

    let z = Zeichen::system();
    let halb = d.halbwertszeit.map(|t| format!("{} min", z.text(t / 60.0, 3)));
    let nuklid: Vec<String> = d.nuklid.clone().into_iter().chain(halb).collect();
    let nuklid = if nuklid.is_empty() { "fehlt".into() } else { nuklid.join(", ") };
    let namen: Vec<String> = std::iter::once("wie Datei".to_string()).chain(NUKLIDE.iter().map(|n| n.name.to_string())).collect();
    let namen: Vec<&str> = namen.iter().map(String::as_str).collect();
    let f = Rc::new(Felder {
        dialog: adw::Dialog::builder().title("Angaben zur PET-Serie").content_width(480).content_height(720).build(),
        datum: zeile("Datum (TT.MM.JJJJ)", d.injektion.0.map(datum_text)),
        uhrzeit: zeile("Uhrzeit (HH:MM)", d.injektion.1.map(uhrzeit_text)),
        nuklid: adw::ComboRow::builder().title("Nuklid").subtitle(format!("Datei: {nuklid}")).use_markup(false).model(&gtk::StringList::new(&namen)).build(),
        gewicht: zahlenzeile(z, "kg", zeile("Gewicht in kg", d.gewicht.map(|x| z.text(x, 3)))),
        groesse: zahlenzeile(z, "cm", zeile("Größe in cm", d.groesse.map(|x| z.text(x, 3)))),
        dosis: zahlenzeile(z, "MBq", zeile("Aktivität in MBq", d.dosis.map(|x| z.text(x / 1e6, 3)))),
        rest: zahlenzeile(z, "MBq", zeile_mit("Rest in der Spritze in MBq", "", "Kein Rest", "Ohne Restaktivität rechnen")),
        restzeit: zeile_mit("Rest gemessen um (HH:MM)", "", "Leeren", "Messzeit entfernen"),
        ergebnis: gtk::Label::builder().xalign(0.0).wrap(true).selectable(true).build(),
        uebernehmen: gtk::Button::builder().label("Übernehmen").css_classes(["suggested-action"]).build(),
    });
    let e = ansicht.eigene();
    if let Some(i) = e.injektion {
        f.datum.set_text(&datum_text(i));
        f.uhrzeit.set_text(&uhrzeit_text(i.rem_euclid(86400.0)));
    }
    let setze = |f: &adw::EntryRow, v: Option<f64>| f.set_text(&v.map(|v| z.text(v, 9)).unwrap_or_default());
    setze(&f.gewicht, e.gewicht);
    setze(&f.groesse, e.groesse);
    setze(&f.dosis, e.dosis.map(|x| x / 1e6));
    setze(&f.rest, e.rest.map(|r| r.0 / 1e6));
    f.restzeit.set_text(&e.rest.map(|r| uhrzeit_text(r.1)).unwrap_or_default());
    f.nuklid.set_selected(e.nuklid.and_then(|n| NUKLIDE.iter().position(|x| x == n)).map_or(0, |i| i as u32 + 1));

    let gruppe = |titel: &str, text: &str, zeilen: &[&gtk::Widget]| {
        let g = adw::PreferencesGroup::builder().title(titel).description(text).build();
        zeilen.iter().for_each(|z| g.add(*z));
        g
    };
    let seite = adw::PreferencesPage::new();
    let aufnahme = format!("{} {}", datum_text(d.aufnahme), uhrzeit_text(d.aufnahme.rem_euclid(86400.0)));
    seite.add(&gruppe(
        "Injektion",
        &format!("Ortszeit wie die Aufnahme. Erste Aufnahme: {aufnahme}. Leere Felder bedeuten: Wert der Datei."),
        &[f.datum.upcast_ref(), f.uhrzeit.upcast_ref()],
    ));
    seite.add(&gruppe(
        "Aktivität",
        "Die Aktivität gilt zum Zeitpunkt der Injektion; bei geänderter Zeit oder anderem Nuklid bitte prüfen. Ein Rest in der Spritze wird abgezogen. Nur eintragen, wenn die Aktivität ihn noch enthält.",
        &[f.nuklid.upcast_ref(), f.dosis.upcast_ref(), f.rest.upcast_ref(), f.restzeit.upcast_ref()],
    ));
    seite.add(&gruppe(
        "Patient",
        "Die Größe ändert den SUV nach Körpergewicht nicht. Sie wird erst für SUL und BSA gebraucht.",
        &[f.gewicht.upcast_ref(), f.groesse.upcast_ref()],
    ));
    let kopf = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    let abbrechen = gtk::Button::with_label("Abbrechen");
    abbrechen.connect_clicked(glib::clone!(#[weak(rename_to = d)] f.dialog, move |_| { d.close(); }));
    kopf.pack_start(&abbrechen);
    kopf.pack_end(&f.uebernehmen);
    let zurueck = gtk::Button::builder().label("Alle Werte der Datei").halign(gtk::Align::Center).margin_top(6).margin_bottom(12).build();
    let inhalt = adw::ToolbarView::builder().content(&seite).build();
    inhalt.add_top_bar(&kopf);
    // Immer sichtbar, auch wenn die Felder gerollt werden
    let unten = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_top(12).margin_start(18).margin_end(18).build();
    unten.append(&f.ergebnis);
    let hinweis = "Die Datei bleibt unverändert. Eigene Werte gelten, bis andere Bilder geöffnet werden.";
    unten.append(&gtk::Label::builder().label(hinweis).xalign(0.0).wrap(true).css_classes(["caption", "dim-label"]).build());
    unten.append(&zurueck);
    inhalt.add_bottom_bar(&unten);
    inhalt.set_bottom_bar_style(adw::ToolbarStyle::Raised);
    f.dialog.set_child(Some(&inhalt));

    // Schwach, damit der Dialog nach dem Schließen verschwindet
    let schwach = Rc::downgrade(&f);
    let pruefe = Rc::new(move || {
        let f = schwach.upgrade()?;
        let (d, eingabe) = (serie.dateiwerte()?, f.eingabe());
        let gleich = eingabe.nuklid.zip(d.halbwertszeit).filter(|(n, t)| n.wie(*t));
        let r = eingabe.lies(&d, &z).map(|eigene| {
            let neu = Serie { eigene, ..(*serie).clone() };
            (eigene, wirkung(&serie, &neu, &z))
        });
        let (text, gut, eigene) = match r {
            Ok((e, Ok(t))) => (t, true, Some(e)),
            // Zurück zur Datei geht immer, auch wenn sie keinen SUV hergibt
            Ok((e, Err(t))) if !e.aendert_suv() => (format!("Kein SUV: {t}"), true, Some(e)),
            Ok((_, Err(t))) => (format!("Kein SUV: {t}"), false, None),
            Err(t) => (t, false, None),
        };
        let text = match gleich {
            Some((n, t)) => format!("{text}\n{} steht schon in der Datei; deren Halbwertszeit ({} min) gilt weiter", n.name, z.text(t / 60.0, 3)),
            None => text,
        };
        f.ergebnis.set_text(&text);
        f.ergebnis.set_css_classes(if gut { &[] } else { &["error"] });
        f.uebernehmen.set_sensitive(gut);
        eigene
    });
    for z in f.zeilen() {
        let p = pruefe.clone();
        z.connect_changed(move |_| {
            p();
        });
    }
    let p = pruefe.clone();
    f.nuklid.connect_selected_notify(move |_| {
        p();
    });
    let schwach = Rc::downgrade(&f);
    zurueck.connect_clicked(move |_| {
        if let Some(f) = schwach.upgrade() {
            f.zeilen().iter().for_each(|z| z.set_text(""));
            f.nuklid.set_selected(0);
        }
    });
    let (p, dialog) = (pruefe.clone(), f.dialog.downgrade());
    let ziel = ansicht.downgrade();
    let felder = Rc::downgrade(&f);
    f.uebernehmen.connect_clicked(move |_| {
        if let (Some(e), Some(a), Some(d)) = (p(), ziel.upgrade(), dialog.upgrade()) {
            // Ein Abruf kann inzwischen andere Bilder gebracht haben: Nie Angaben eines Patienten auf einen anderen anwenden
            if a.serie() == Some(nr) && a.zeigt_aus(&alle) {
                a.setze_eigene(e);
                d.close();
            } else if let Some(f) = felder.upgrade() {
                f.ergebnis.set_text("Inzwischen wurden andere Bilder geladen. Nichts übernommen.");
                f.ergebnis.set_css_classes(&["error"]);
                f.uebernehmen.set_sensitive(false);
            }
        }
    });
    pruefe();
    let halten = std::cell::RefCell::new(Some(f.clone()));
    f.dialog.connect_closed(move |_| drop(halten.take()));
    f.dialog.present(Some(h.fenster()));
    Some(f)
}
