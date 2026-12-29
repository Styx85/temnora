//! Dialog „DICOM-Felder“: alles, was in der Datei des gezeigten Bildes steht, mit Suche. Nur lesend.
use adw::prelude::*;
use dicom_core::dictionary::{DataDictionary, DataDictionaryEntry};
use dicom_core::header::Header;
use dicom_dictionary_std::{StandardDataDictionary, tags as t};
use dicom_object::{InMemDicomObject, OpenFileOptions};
use gtk::{gio, glib};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Feld {
    /// Einrückung in Sequenzen
    pub tiefe: usize,
    pub nummer: String,
    pub name: String,
    pub art: String,
    pub wert: String,
}

/// Längere Werte werden gekürzt und so gekennzeichnet
const LAENGSTE: usize = 300;

pub fn felder(o: &InMemDicomObject) -> Vec<Feld> {
    let mut z = Vec::new();
    sammle(o, 0, &mut z);
    z
}

fn sammle(o: &InMemDicomObject, tiefe: usize, z: &mut Vec<Feld>) {
    for e in o {
        let tag = e.tag();
        let name = match StandardDataDictionary.by_tag(tag) {
            Some(x) => x.alias().to_string(),
            None if tag.group() % 2 == 1 => "Herstellerfeld".into(),
            None => "Unbekannt".into(),
        };
        let teile = e.items();
        let wert = match teile {
            Some(i) => format!("{} {}", i.len(), if i.len() == 1 { "Eintrag" } else { "Einträge" }),
            None if e.vr().to_string().starts_with('O') || e.vr().to_string() == "UN" => format!("{} Byte", e.to_bytes().map_or(0, |b| b.len())),
            None => kurz(e.to_str().map(|s| s.trim_matches(|c: char| c.is_whitespace() || c == '\0').replace(['\r', '\n'], " ")).unwrap_or_else(|_| "nicht lesbar".into())),
        };
        z.push(Feld { tiefe, nummer: format!("({:04X},{:04X})", tag.group(), tag.element()), name, art: e.vr().to_string().into(), wert });
        for (i, x) in teile.into_iter().flatten().enumerate() {
            z.push(Feld { tiefe: tiefe + 1, nummer: String::new(), name: format!("Eintrag {}", i + 1), art: String::new(), wert: String::new() });
            sammle(x, tiefe + 2, z);
        }
    }
}

fn kurz(s: String) -> String {
    match s.char_indices().nth(LAENGSTE) {
        Some((i, _)) => format!("{} … (gekürzt)", &s[..i]),
        None => s,
    }
}

fn lies(p: &Path) -> Result<Vec<Feld>, String> {
    let o = OpenFileOptions::new().read_until(t::PIXEL_DATA).open_file(p).map_err(|_| "Datei nicht mehr lesbar")?;
    // Der Dateikopf (Gruppe 0002) nennt unter anderem die Kompression
    let mut f = felder(&InMemDicomObject::from_element_iter(o.meta().to_element_iter().filter_map(|e| Some(dicom_core::DataElement::new(e.tag(), e.vr(), e.value().primitive()?.clone())))));
    f.extend(felder(&o));
    Ok(f)
}

pub fn zeige(fenster: &adw::ApplicationWindow, pfad: std::sync::Arc<std::path::PathBuf>, titel: &str) -> adw::Dialog {
    let suche = gtk::SearchEntry::builder().placeholder_text("Name, Nummer oder Wert suchen").hexpand(true).build();
    let modell = gio::ListStore::new::<glib::BoxedAnyObject>();
    let s = suche.downgrade();
    let filter = gtk::CustomFilter::new(move |o| {
        let Some(q) = s.upgrade().map(|s| s.text().trim().to_lowercase()).filter(|q| !q.is_empty()) else { return true };
        o.downcast_ref::<glib::BoxedAnyObject>().is_some_and(|o| {
            let f = o.borrow::<Feld>();
            [&f.name, &f.nummer, &f.wert].iter().any(|x| x.to_lowercase().contains(&q))
        })
    });
    let f = filter.clone();
    suche.connect_search_changed(move |_| f.changed(gtk::FilterChange::Different));
    let auswahl = gtk::NoSelection::new(Some(gtk::FilterListModel::new(Some(modell.clone()), Some(filter))));
    let tabelle = gtk::ColumnView::builder().model(&auswahl).css_classes(["data-table"]).build();
    type Spalte = fn(&Feld) -> String;
    let spalten: [(&str, bool, Spalte); 4] = [
        ("Nummer", false, |f| f.nummer.clone()),
        ("Name", false, |f| format!("{}{}", "    ".repeat(f.tiefe), f.name)),
        ("Art", false, |f| f.art.clone()),
        ("Wert", true, |f| f.wert.clone()),
    ];
    for (name, breit, text) in spalten {
        let w = gtk::SignalListItemFactory::new();
        w.connect_setup(|_, z| {
            if let Some(z) = z.downcast_ref::<gtk::ListItem>() {
                z.set_child(Some(&gtk::Label::builder().xalign(0.0).selectable(true).ellipsize(gtk::pango::EllipsizeMode::End).build()));
            }
        });
        w.connect_bind(move |_, z| {
            let Some(z) = z.downcast_ref::<gtk::ListItem>() else { return };
            if let (Some(l), Some(o)) = (z.child().and_downcast::<gtk::Label>(), z.item().and_downcast::<glib::BoxedAnyObject>()) {
                let t = text(&o.borrow::<Feld>());
                l.set_tooltip_text(Some(t.trim()).filter(|t| t.chars().count() > 30));
                l.set_label(&t);
            }
        });
        tabelle.append_column(&gtk::ColumnViewColumn::builder().title(name).factory(&w).expand(breit).resizable(true).build());
    }
    let rolle = gtk::ScrolledWindow::builder().child(&tabelle).vexpand(true).build();
    let warten = adw::StatusPage::builder().title("Datei wird gelesen …").build();
    let stapel = gtk::Stack::new();
    stapel.add_child(&warten);
    stapel.add_child(&rolle);
    let leiste = gtk::Box::builder().margin_start(12).margin_end(12).margin_bottom(6).build();
    leiste.append(&suche);
    let inhalt = adw::ToolbarView::builder().content(&stapel).build();
    inhalt.add_top_bar(&adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new("DICOM-Felder", titel)).build());
    inhalt.add_top_bar(&leiste);
    let dialog = adw::Dialog::builder().title("DICOM-Felder").content_width(980).content_height(760).child(&inhalt).build();
    let offen = dialog.downgrade();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || lies(&pfad)).await.unwrap_or_else(|_| Err("Datei konnte nicht gelesen werden".into()));
        if offen.upgrade().is_none() {
            return;
        }
        match r {
            Ok(f) => {
                modell.extend_from_slice(&f.into_iter().map(glib::BoxedAnyObject::new).collect::<Vec<_>>());
                stapel.set_visible_child(&rolle);
            }
            Err(e) => warten.set_title(&glib::markup_escape_text(&e)),
        }
    });
    dialog.present(Some(fenster));
    suche.grab_focus();
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;
    use dicom_core::value::DataSetSequence;
    use dicom_core::{DataElement, VR};

    #[test]
    fn alle_felder_auch_in_sequenzen() {
        let innen = InMemDicomObject::from_element_iter([DataElement::new(t::RADIONUCLIDE_TOTAL_DOSE, VR::DS, "100")]);
        let o = InMemDicomObject::from_element_iter([
            DataElement::new(t::PATIENT_NAME, VR::PN, "Muster^Erika "),
            DataElement::new(t::RADIOPHARMACEUTICAL_INFORMATION_SEQUENCE, VR::SQ, DataSetSequence::from(vec![innen])),
            DataElement::new(dicom_core::Tag(0x0009, 0x0010), VR::LO, "x".repeat(400)),
        ]);
        let f = felder(&o);
        let zeilen: Vec<(usize, &str, &str, &str)> = f.iter().map(|f| (f.tiefe, f.nummer.as_str(), f.name.as_str(), f.wert.as_str())).collect();
        assert_eq!(zeilen[0].2, "PrivateCreator");
        assert!(zeilen[0].3.ends_with("(gekürzt)"));
        assert_eq!(zeilen[1], (0, "(0010,0010)", "PatientName", "Muster^Erika"));
        assert_eq!(zeilen[2].3, "1 Eintrag");
        assert_eq!(zeilen[4], (2, "(0018,1074)", "RadionuclideTotalDose", "100"));
    }
}
