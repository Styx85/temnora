//! Hauptfenster: Serienliste links, Bildfläche rechts.
use crate::anordnung::{self, Anordnung};
use crate::ansicht::{Ansicht, Werkzeug};
use crate::belegung::{self, Belegung, mit_taste};
use crate::bild::Fenster;
use crate::ctbild::Wunsch;
use crate::farbe::Farbe;
use crate::verbesserung::Staerke;
use crate::grenzen::Grenzen;
use crate::felder::{Felder, Start};
use crate::modell::{self, Serie};
use crate::mpr::Art;
use crate::mpransicht::MprAnsicht;
use crate::pacs::Pacs;
use crate::programm;
use crate::startseite::Startseite;
use crate::voi::Abgrenzung;
use crate::zwischenspeicher::Ordner;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const APP_ID: &str = "io.github.Styx85.Temnora";

/// Was in der Messkugel zählt
pub(crate) const ABGRENZUNGEN: [(&str, &str, Abgrenzung); 7] = [
    ("alles", "Alles in der Kugel", Abgrenzung::Alles),
    ("40", "Ab 40 % vom Maximum", Abgrenzung::Anteil(0.40)),
    ("41", "Ab 41 % vom Maximum", Abgrenzung::Anteil(0.41)),
    ("50", "Ab 50 % vom Maximum", Abgrenzung::Anteil(0.50)),
    ("suv2.5", "Ab SUV 2,5", Abgrenzung::Suv(2.5)),
    ("suv3", "Ab SUV 3", Abgrenzung::Suv(3.0)),
    ("suv4", "Ab SUV 4", Abgrenzung::Suv(4.0)),
];

/// Schichtdicken der MPR in mm; 0 ist ein dünner Schnitt
pub(crate) const DICKEN: [u32; 7] = [0, 3, 5, 10, 20, 40, 80];
pub(crate) const ARTEN: [(&str, &str, Art); 3] = [("mittel", "Mittelwert", Art::Mittel), ("mip", "Maximum (MIP)", Art::Max), ("minip", "Minimum (MinIP)", Art::Min)];

/// Ziel der Aktion „fenster-pet“
fn petziel(f: &Fenster) -> String {
    format!("{} {}", f.unten(), f.oben())
}

fn fuelle_anordnungen(m: &gio::Menu) {
    m.remove_all();
    for a in belegung::mit(Belegung::anordnungen) {
        m.append(Some(&a.name), Some(&format!("win.anordnung::{}", a.id)));
    }
}

fn fuelle_fenstermenue(m: &gio::Menu) {
    m.remove_all();
    let datei = gio::Menu::new();
    datei.append(Some("Vorgabe der Datei"), Some("win.fenster-datei"));
    datei.append(Some("Fenster von Hand …"), Some("win.fenster-grenzen"));
    m.append_section(None, &datei);
    let (ct, pet) = (gio::Menu::new(), gio::Menu::new());
    belegung::mit(|b| {
        let befehle = b.befehle();
        // Tasten der Plätze, auf denen dieses Fenster liegt
        let tasten = |liegt: &dyn Fn(&belegung::Platz) -> bool| {
            let t: Vec<String> = belegung::PLAETZE
                .iter()
                .filter(|(id, _)| b.plaetze.get(*id).is_some_and(liegt))
                .filter_map(|(id, _)| b.tasten(befehle.iter().find(|x| x.id == *id)?).first().map(|t| belegung::beschriftung(t)))
                .collect();
            if t.is_empty() { String::new() } else { format!(" ({})", t.join(", ")) }
        };
        for f in &b.ct {
            ct.append(Some(&format!("{}{}", f.name, tasten(&|p| p.ct.as_ref() == Some(&f.id)))), Some(&format!("win.fenster-ct::{}", f.id)));
        }
        for f in &b.pet {
            let punkt = gio::MenuItem::new(Some(&format!("SUV {} bis {}{}", crate::ansicht::zahl(f.unten()), crate::ansicht::zahl(f.oben()), tasten(&|p| p.pet.as_ref() == Some(f)))), None);
            punkt.set_action_and_target_value(Some("win.fenster-pet"), Some(&petziel(f).to_variant()));
            pet.append_item(&punkt);
        }
    });
    m.append_section(Some("CT"), &ct);
    m.append_section(Some("PET"), &pet);
    let mehr = gio::Menu::new();
    mehr.append(Some("Fenster und Tasten einstellen …"), Some("win.einstellungen"));
    m.append_section(None, &mehr);
}

enum Meldung {
    Stand(usize, usize),
    Fertig(Vec<Serie>, usize),
}

#[derive(Clone)]
pub struct Hauptfenster(Rc<Teile>);

struct Teile {
    fenster: adw::ApplicationWindow,
    ansicht: Ansicht,
    mpr: MprAnsicht,
    felder: Felder,
    /// Gezeigte Anordnung; None: Einzelbild oder MPR
    anordnung: RefCell<Option<Anordnung>>,
    /// Offenes Angebot einer Lungenserie; gilt nur für die gezeigte Belegung
    angebot: glib::WeakRef<adw::Toast>,
    liste: gtk::ListBox,
    stapel: gtk::Stack,
    start: Startseite,
    titel: adw::WindowTitle,
    hinweise: adw::ToastOverlay,
    balken: gtk::ProgressBar,
    vorschau: RefCell<Vec<gtk::Image>>,
    serien: RefCell<Arc<Vec<Serie>>>,
    abbruch: RefCell<Arc<AtomicBool>>,
    lauf: Cell<u64>,
    /// Im ganzen Programm eindeutig je geladener Liste, damit gezogene Serien nie in fremden Bildern landen
    liste_nr: Cell<u64>,
    /// Bilder aus dem PACS; der Ordner verschwindet, sobald andere Bilder gezeigt werden
    ordner: RefCell<Option<Ordner>>,
    pacs: OnceCell<Pacs>,
}

pub fn unlesbar(dateien: usize) -> Option<String> {
    let text = match dateien {
        0 => return None,
        1 => "1 Datei ist".into(),
        n => format!("{n} Dateien sind"),
    };
    Some(format!("{text} unlesbar, Serien können unvollständig sein"))
}

/// Verweis, der das Fenster nicht am Leben hält
pub struct Schwach(Weak<Teile>);

impl Schwach {
    pub fn stark(&self) -> Option<Hauptfenster> {
        self.0.upgrade().map(Hauptfenster)
    }
}

impl Teile {
    fn schalter(&self, name: &str) -> Option<gio::SimpleAction> {
        self.fenster.lookup_action(name).and_downcast()
    }

    fn mpr_an(&self) -> bool {
        self.fenster.action_state("mpr").and_then(|z| z.get::<bool>()).unwrap_or(false)
    }

    /// Einzelbild, MPR oder mehrere Felder, je nach Schalter
    fn zeige_flaeche(&self) {
        let (name, flaeche): (_, &gtk::Widget) = if self.anordnung.borrow().is_some() {
            ("felder", self.felder.upcast_ref())
        } else if self.mpr_an() {
            ("mpr", self.mpr.upcast_ref())
        } else {
            ("bild", self.ansicht.upcast_ref())
        };
        self.stapel.set_visible_child_name(name);
        flaeche.grab_focus();
        self.sperre_aktionen();
    }

    fn setze_mpr(&self, an: bool) {
        if let Some(a) = self.schalter("mpr") {
            a.set_state(&an.to_variant());
        }
        self.ansicht.halte_film_an();
        self.mpr.setze_an(an);
    }

    /// Fenstervorgaben gelten für die gezeigte Serie, bei mehreren Feldern prüft das Feld selbst
    fn sperre_aktionen(&self) {
        let felder = self.anordnung.borrow().is_some();
        let serien = self.serien.borrow();
        let s = self.ansicht.serie().and_then(|i| serien.get(i));
        for (name, an) in [
            ("fenster-ct", felder || s.is_some_and(|s| s.modalitaet == "CT")),
            ("fenster-pet", felder || s.is_some_and(|s| s.modalitaet == "PT")),
            ("pet-angaben", felder || s.is_some_and(|s| s.dateiwerte().is_some())),
            ("pet-aufnahme", felder || s.is_some_and(|s| s.modalitaet == "PT")),
            ("kopplung", felder),
            ("kopplung-erzwingen", felder),
            ("farbtabelle", felder || s.is_some_and(|s| crate::bild::nuklear(&s.modalitaet))),
            ("deckkraft", felder),
            ("deckkraft-mehr", felder),
            ("deckkraft-weniger", felder),
            ("mip-film", s.is_some()),
        ] {
            if let Some(a) = self.schalter(name) {
                a.set_enabled(an);
            }
        }
        self.zeige_kopplung();
    }

    /// Haken im Menü nach dem wirklichen Zustand der Felder
    fn zeige_kopplung(&self) {
        let (an, zwang) = self.felder.kopplung();
        for (name, w) in [("kopplung", an), ("kopplung-erzwingen", zwang)] {
            if let Some(a) = self.schalter(name) {
                a.set_state(&w.to_variant());
            }
        }
    }

    /// Hängt eine Serie in ein Feld; ein Angebot für die alte Belegung gilt dann nicht mehr
    /// Aus der Liste gezogene Serie, falls sie aus diesem Fenster und den jetzigen Bildern stammt
    fn gezogene(&self, kennung: u64) -> Option<usize> {
        let nr = (kennung & 0xffff_ffff) as usize;
        let hier = kennung >> 32 == self.liste_nr.get() && nr < self.serien.borrow().len();
        if !hier {
            self.hinweise.add_toast(adw::Toast::new("Diese Serie gehört zu anderen Bildern"));
        }
        hier.then_some(nr)
    }

    fn belege(self: &Rc<Self>, feld: usize, serie: usize) {
        if self.vergleicht() {
            if self.felder.aktiv().is_some_and(|a| a.0 == serie) {
                return;
            }
            // Beide Seiten gehören zu einer Serie: im Einzelbild wechseln, dort neu vergleichen
            self.anordnung.take();
            self.felder.leere();
            self.ansicht.zeige_serie(serie);
            self.liste.select_row(self.liste.row_at_index(serie as i32).as_ref());
            self.zeige_flaeche_neben_liste();
            if self.verbessert(serie) {
                self.vergleiche(false);
            }
            return;
        }
        self.verwirf_angebot();
        self.felder.setze_serie(feld, serie);
    }

    fn verwirf_angebot(&self) {
        if let Some(t) = self.angebot.upgrade() {
            t.dismiss();
        }
        self.angebot.set(None);
    }

    fn vergleicht(&self) -> bool {
        self.anordnung.borrow().as_ref().is_some_and(|a| a.id == anordnung::VERGLEICH)
    }

    /// Zeigt das Einzelbild eine Serie dieser Modalität? Verbessertes ist dort nie zu sehen
    fn im_einzelbild(&self, modalitaet: &str) -> bool {
        self.stapel.visible_child_name().as_deref() == Some("bild") && self.anordnung.borrow().is_none() && self.ansicht.serie().is_some_and(|s| self.serien.borrow()[s].modalitaet == modalitaet)
    }

    /// Ist für diese Serie eine Verbesserung eingeschaltet?
    fn verbessert(&self, serie: usize) -> bool {
        let w = self.ansicht.fassung();
        match self.serien.borrow().get(serie).map(|s| s.modalitaet.as_str()) {
            Some("CT") => !w.ct.original(),
            Some("PT") => w.pet.is_some(),
            _ => false,
        }
    }

    /// Plan für den Vergleich der gezeigten Serie, mit eigenen Angaben zum SUV
    fn vergleichsplan(&self) -> Result<Anordnung, String> {
        let nr = self.ansicht.serie().ok_or("Keine Serie gewählt")?;
        let mut s = self.serien.borrow()[nr].clone();
        s.eigene = self.ansicht.eigene();
        anordnung::vergleich(&s)
    }

    /// Like `zeige_flaeche`, but arrow keys keep moving through the series list if it has the focus
    fn zeige_flaeche_neben_liste(&self) {
        let zeile = self.liste.focus_child();
        self.zeige_flaeche();
        if let Some(z) = zeile {
            z.grab_focus();
        }
    }

    /// Splits the single image: processed on the left, original on the right. The single image stays until its window is
    /// known and the volume has proved suitable; otherwise a readable image would give way to two error messages, or an
    /// unprocessed one would look like a processed one. `taste`: asked for by key, so switch it off if it cannot work
    fn vergleiche(self: &Rc<Self>, taste: bool) {
        let (Some(nr), serien, eigene) = (self.ansicht.serie(), self.serien.borrow().clone(), self.ansicht.eigene()) else { return };
        let plan = self.vergleichsplan();
        let schwach = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let warten = Rc::new(RefCell::new(None::<adw::Toast>));
            let uhr = glib::spawn_future_local(glib::clone!(#[strong] schwach, #[strong] warten, async move {
                glib::timeout_future(std::time::Duration::from_millis(400)).await;
                if let Some(t) = schwach.upgrade() {
                    let x = adw::Toast::builder().title("Vergleich wird vorbereitet …").timeout(0).build();
                    warten.replace(Some(x.clone()));
                    t.hinweise.add_toast(x);
                }
            }));
            let r = match plan {
                Ok(a) => crate::vorrat::hole(&serien, nr, eigene).await.map(|v| (a, v)),
                Err(e) => Err(e),
            };
            let gilt = || schwach.upgrade().filter(|t| {
                Arc::ptr_eq(&t.serien.borrow(), &serien) && t.ansicht.serie() == Some(nr) && t.ansicht.eigene() == eigene && t.im_einzelbild(&serien[nr].modalitaet) && t.verbessert(nr)
            });
            // Window and polarity come from the image on screen
            while gilt().is_some_and(|t| { let z = t.ansicht.zustand(); z.gezeigt != Some(z.index) }) {
                glib::timeout_future(std::time::Duration::from_millis(30)).await;
            }
            uhr.abort();
            if let Some(x) = warten.take() {
                x.dismiss();
            }
            let Some(t) = gilt() else { return };
            let r = r.and_then(|(a, v)| match crate::ctbild::geht(&v) {
                _ if v.tier => Err("Verbessern gibt es nur für Menschen, die Richtungen sind bei Tieren andere".into()),
                Err(e) => Err(e.into()),
                Ok(()) if t.ansicht.zustand().fehler.is_some() => Err("Das gezeigte Bild ist nicht lesbar".to_string()),
                Ok(()) => Ok((a, v)),
            });
            match r {
                Ok((a, v)) => {
                    t.teile_bild(a, serien, nr);
                    // The fields fetch the volume only in the next turn of the main loop
                    glib::idle_add_local_once(move || drop(v));
                }
                Err(e) => {
                    if taste {
                        t.schalte_verbesserung_aus(&serien[nr].modalitaet);
                    }
                    t.hinweis(&glib::markup_escape_text(&e));
                }
            }
        });
    }

    fn teile_bild(&self, a: Anordnung, serien: Arc<Vec<Serie>>, nr: usize) {
        self.ansicht.halte_film_an();
        let bild = serien[nr].bilder.get(self.ansicht.zustand().index).and_then(|b| b.lage);
        let start = bild.map(|l| (nr, Start { punkt: l.ort, mittig: true }));
        self.felder.zeige(&a.fenster[0], serien, &[nr; 2], start);
        self.felder.beginne_mit(self.ansicht.fenster_oder_tabelle(), self.ansicht.farbe(), self.ansicht.dunkelt());
        self.anordnung.replace(Some(a));
        self.zeige_flaeche_neben_liste();
    }

    fn schalte_verbesserung_aus(&self, modalitaet: &str) {
        let mut w = self.ansicht.fassung();
        let zustaende = if modalitaet == "PT" {
            w.pet = None;
            vec![("pet-glatt", "aus".to_variant())]
        } else {
            w.ct = Default::default();
            vec![("ct-glatt", "aus".to_variant()), ("ct-scharf", false.to_variant())]
        };
        self.ansicht.setze_fassung(w);
        for (name, z) in zustaende {
            if let Some(a) = self.schalter(name) {
                a.set_state(&z);
            }
        }
    }

    /// Zurück zum Einzelbild mit der Serie und dem Ort des aktiven Feldes
    fn verlasse_felder(&self) {
        // Was im Vergleich eingestellt wurde, gilt danach auch im Einzelbild
        let aussehen = self.vergleicht().then(|| self.felder.darstellung()).flatten();
        if self.anordnung.take().is_none() {
            return;
        }
        self.verwirf_angebot();
        if let Some(a) = self.schalter("anordnung") {
            a.set_state(&"".to_variant());
        }
        if let Some((serie, ort)) = self.felder.aktiv() {
            self.ansicht.zeige_serie_bei(serie, ort.punkt);
            self.liste.select_row(self.liste.row_at_index(serie as i32).as_ref());
        }
        // After a change of the PET data the fields may still hold a window in the other unit
        if let Some((fenster, farbe, dunkelt, _)) = aussehen.filter(|a| a.3 == self.ansicht.hat_suv()) {
            if fenster.is_some() {
                self.ansicht.setze_fenster(fenster);
            }
            if farbe != self.ansicht.farbe() {
                self.ansicht.setze_farbe(farbe);
            }
            if self.ansicht.zustand().gezeigt.is_some() && dunkelt != self.ansicht.dunkelt() {
                self.ansicht.umkehren();
            }
        }
        self.felder.leere();
    }

    fn hinweis(&self, t: &str) {
        self.hinweise.add_toast(adw::Toast::new(t));
    }

    /// Zeigt eine Anordnung; dieselbe noch einmal führt zurück zum Einzelbild
    fn ordne_an(&self, id: &str) {
        let serien = self.serien.borrow().clone();
        if serien.is_empty() {
            return;
        }
        self.ansicht.halte_film_an();
        let gleiche = self.anordnung.borrow().as_ref().is_some_and(|a| a.id == id);
        // Vom aktiven Feld oder der MPR aus weiter: Das Einzelbild kennt danach Serie und Ort
        let aus_feld = self.felder.aktiv();
        self.verlasse_felder();
        let punkt = self.mpr_an().then(|| self.mpr.zustand()).filter(|z| z.fertig).map(|z| z.punkt);
        if self.mpr_an() {
            self.setze_mpr(false);
        }
        if let Some(a) = belegung::mit(Belegung::anordnungen).into_iter().find(|a| a.id == id && !gleiche) {
            // Erst Schritt 5c verteilt Felder auf mehrere Fenster
            let plan = a.fenster.first().cloned().unwrap_or_default();
            // Solange das Bild noch lädt, wäre es das der vorigen Serie
            let z = self.ansicht.zustand();
            let gezeigt = || self.ansicht.ort_des_bildes().filter(|_| z.gezeigt == Some(z.index));
            let start = self.ansicht.serie().zip(punkt.or_else(gezeigt).map(|punkt| Start { punkt, mittig: false }));
            match anordnung::besetze(&plan, &serien, self.ansicht.serie().unwrap_or(0)) {
                Err(e) => self.hinweis(&e),
                Ok(belegung) => {
                    self.felder.zeige(&plan, serien, &belegung, aus_feld.or(start));
                    if let Some(x) = self.schalter("anordnung") {
                        x.set_state(&id.to_variant());
                    }
                    self.anordnung.replace(Some(a));
                    if let Some((feld, serie, text)) = self.felder.lungenangebot() {
                        let t = adw::Toast::new(&glib::markup_escape_text(&text));
                        t.set_button_label(Some("Zeigen"));
                        t.set_action_name(Some("win.feld-serie"));
                        t.set_action_target_value(Some(&format!("{feld}:{serie}").to_variant()));
                        t.set_timeout(10);
                        self.angebot.set(Some(&t));
                        self.hinweise.add_toast(t);
                    }
                }
            }
        }
        self.zeige_flaeche();
    }
}

impl Hauptfenster {
    pub fn neu(app: &adw::Application) -> Self {
        gio::resources_register_include!("temnora.gresource").expect("eingebaute Symbole");
        if let Some(d) = gdk::Display::default() {
            gtk::IconTheme::for_display(&d).add_resource_path("/io/github/Styx85/Temnora/icons");
        }
        gtk::Window::set_default_icon_name(APP_ID);
        let ansicht = Ansicht::default();
        let mpr = MprAnsicht::neu(&ansicht);
        let felder = Felder::neu(&ansicht);
        let liste = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        let titel = adw::WindowTitle::new("Temnora", "DICOM Viewer");
        let balken = gtk::ProgressBar::builder().css_classes(["osd"]).visible(false).valign(gtk::Align::Start).build();

        let start = Startseite::neu(APP_ID);
        let stapel = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        stapel.add_named(&start.seite, Some("start"));
        stapel.add_named(&ansicht, Some("bild"));
        stapel.add_named(&mpr, Some("mpr"));
        stapel.add_named(&felder, Some("felder"));

        let kopf = adw::HeaderBar::builder().title_widget(&titel).build();
        let leiste = gtk::ToggleButton::builder()
            .icon_name("temnora-leiste-symbolic")
            .active(true)
            .build();
        let mut tipps: Vec<(gtk::Widget, &str, String)> = vec![(leiste.clone().upcast(), "Serienliste", "leiste".into())];
        kopf.pack_start(&leiste);
        let gruppe = gtk::Box::builder().css_classes(["linked"]).build();
        for (name, tipp, bild) in [
            ("fenstern", "Fenster einstellen", "temnora-fenstern-symbolic"),
            ("blaettern", "Blättern: Taste halten und senkrecht ziehen", "temnora-blaettern-symbolic"),
            ("verschieben", "Verschieben", "temnora-verschieben-symbolic"),
            ("messen", "Strecke messen", "temnora-messen-symbolic"),
            ("ellipse", "Ellipse: Mittelwert, Streuung, Fläche", "temnora-ellipse-symbolic"),
            ("rechteck", "Rechteck: Mittelwert, Streuung, Fläche", "temnora-rechteck-symbolic"),
            ("winkel", "Winkel: ersten Schenkel ziehen, dann das Ende des zweiten anklicken", "temnora-winkel-symbolic"),
            ("kugel", "Messkugel: von der Mitte nach außen ziehen", "temnora-kugel-symbolic"),
        ] {
            let k = gtk::ToggleButton::builder().icon_name(bild).build();
            tipps.push((k.clone().upcast(), tipp, format!("werkzeug::{name}")));
            k.set_detailed_action_name(&format!("win.werkzeug::{name}"));
            gruppe.append(&k);
        }
        kopf.pack_start(&gruppe);
        let drei = gtk::ToggleButton::builder().icon_name("temnora-mpr-symbolic").action_name("win.mpr").build();
        kopf.pack_start(&drei);
        tipps.push((drei.upcast(), "Drei Ebenen, MPR", "mpr".into()));

        let menue = gio::Menu::new();
        let dat = gio::Menu::new();
        dat.append(Some("Ordner öffnen …"), Some("win.oeffnen"));
        dat.append(Some("Dateien öffnen …"), Some("win.dateien"));
        dat.append(Some("Aus PACS öffnen …"), Some("win.pacs"));
        menue.append_section(None, &dat);
        let ans = gio::Menu::new();
        ans.append(Some("Einpassen"), Some("win.einpassen"));
        ans.append(Some("Umkehren"), Some("win.umkehren"));
        let drehen = gio::Menu::new();
        for (name, ziel) in [("Nach rechts", "rechts"), ("Nach links", "links"), ("Links und rechts spiegeln", "waagerecht"), ("Oben und unten spiegeln", "senkrecht"), ("Wie aufgenommen", "zurueck")] {
            drehen.append(Some(name), Some(&format!("win.drehen::{ziel}")));
        }
        ans.append_submenu(Some("Drehen und spiegeln"), &drehen);
        ans.append(Some("Messungen im Bild löschen"), Some("win.messungen-loeschen"));
        ans.append(Some("Angaben zur PET-Serie …"), Some("win.pet-angaben"));
        ans.append(Some("Aufnahme der PET-Serie …"), Some("win.pet-aufnahme"));
        ans.append(Some("Alle DICOM-Felder des Bildes …"), Some("win.dicom-felder"));
        ans.append(Some("Film: Serie abspielen, MIP drehen"), Some("win.mip-film"));
        ans.append(Some("Vollbild"), Some("win.vollbild"));
        ans.append(Some("Beschriftung"), Some("win.beschriftung"));
        ans.append(Some("Weich vergrößern"), Some("win.weich"));
        ans.append(Some("Patientendaten im Bild"), Some("win.patient"));
        menue.append_section(None, &ans);
        let anordnungen = gio::Menu::new();
        let vorgaben = gio::Menu::new();
        fuelle_anordnungen(&vorgaben);
        let an_menue = vorgaben.clone();
        anordnungen.append_section(None, &vorgaben);
        let gleichlauf = gio::Menu::new();
        gleichlauf.append(Some("Felder koppeln"), Some("win.kopplung"));
        gleichlauf.append(Some("Auch ohne gemeinsames Bezugssystem"), Some("win.kopplung-erzwingen"));
        anordnungen.append_section(None, &gleichlauf);
        let farben = gio::Menu::new();
        for (id, name, _) in Farbe::ALLE {
            farben.append(Some(name), Some(&format!("win.farbtabelle::{id}")));
        }
        let deckkraft = gio::Menu::new();
        for d in [25, 50, 75, 100] {
            deckkraft.append(Some(&format!("{d} %")), Some(&format!("win.deckkraft::{d}")));
        }
        let farbig = gio::Menu::new();
        farbig.append_submenu(Some("Deckkraft der Überlagerung"), &deckkraft);
        anordnungen.append_section(None, &farbig);
        menue.append_submenu(Some("Farbtabelle (PET, Szintigrafie)"), &farben);
        menue.append_submenu(Some("Mehrere Felder"), &anordnungen);
        let kug = gio::Menu::new();
        for (id, name, _) in ABGRENZUNGEN {
            kug.append(Some(name), Some(&format!("win.abgrenzung::{id}")));
        }
        menue.append_submenu(Some("Messkugel"), &kug);
        let dick = gio::Menu::new();
        let (dicken, arten) = (gio::Menu::new(), gio::Menu::new());
        dicken.append(Some("Vorgabe (CT nach Einstellung, sonst dünn)"), Some("win.mpr-dicke::vorgabe"));
        for mm in DICKEN {
            let name = if mm == 0 { "Dünn".to_string() } else { format!("{mm} mm") };
            dicken.append(Some(&name), Some(&format!("win.mpr-dicke::{mm}")));
        }
        for (id, name, _) in ARTEN {
            arten.append(Some(name), Some(&format!("win.mpr-art::{id}")));
        }
        dick.append_section(None, &dicken);
        dick.append_section(None, &arten);
        menue.append_submenu(Some("Schichtdicke (MPR)"), &dick);
        let (verb, stufen, kanten) = (gio::Menu::new(), gio::Menu::new(), gio::Menu::new());
        for (id, name) in [("aus", "Rauschen wie aufgenommen"), ("leicht", "Rauschen leicht mindern"), ("stark", "Rauschen stark mindern")] {
            stufen.append(Some(name), Some(&format!("win.ct-glatt::{id}")));
        }
        kanten.append(Some("Kanten anheben (Knochen)"), Some("win.ct-scharf"));
        verb.append_section(None, &stufen);
        verb.append_section(None, &kanten);
        let fein = gio::Menu::new();
        fein.append(Some("Feinere Übergänge zwischen Schichten (drei Ebenen)"), Some("win.ct-fein"));
        verb.append_section(None, &fein);
        menue.append_submenu(Some("CT-Bild verbessern"), &verb);
        let pet = gio::Menu::new();
        for (id, name) in [("aus", "Wie aufgenommen"), ("leicht", "Leicht mindern"), ("stark", "Stark mindern")] {
            pet.append(Some(name), Some(&format!("win.pet-glatt::{id}")));
        }
        menue.append_submenu(Some("PET-Rauschen mindern"), &pet);
        menue.append(Some("Ebenen gerade stellen (MPR)"), Some("win.mpr-gerade"));
        let hilfe = gio::Menu::new();
        hilfe.append(Some("Einstellungen …"), Some("win.einstellungen"));
        hilfe.append(Some("Info zu Temnora"), Some("win.info"));
        menue.append_section(None, &hilfe);
        kopf.pack_end(
            &gtk::MenuButton::builder()
                .icon_name("temnora-menue-symbolic")
                .tooltip_text("Menü")
                .menu_model(&menue)
                .primary(true)
                .build(),
        );
        let f_menue = gio::Menu::new();
        fuelle_fenstermenue(&f_menue);
        kopf.pack_end(
            &gtk::MenuButton::builder().label("Fenster").tooltip_text("Fenster-Vorgaben").menu_model(&f_menue).build(),
        );

        let ueber = gtk::Overlay::builder().child(&stapel).build();
        ueber.add_overlay(&balken);
        let inhalt = adw::ToolbarView::builder().content(&ueber).build();
        inhalt.add_top_bar(&kopf);

        let seite = adw::ToolbarView::builder()
            .content(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&liste).build())
            .build();
        let seitenkopf = adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new("Serien", "")).build();
        for (bild, tipp, id) in [("temnora-oeffnen-symbolic", "Ordner öffnen", "oeffnen"), ("temnora-pacs-symbolic", "Aus PACS öffnen", "pacs")] {
            let k = gtk::Button::builder().icon_name(bild).action_name(format!("win.{id}")).build();
            seitenkopf.pack_start(&k);
            tipps.push((k.upcast(), tipp, id.into()));
        }
        seite.add_top_bar(&seitenkopf);
        let teilung = adw::OverlaySplitView::builder()
            .sidebar(&seite)
            .content(&inhalt)
            .min_sidebar_width(240.0)
            .max_sidebar_width(320.0)
            .build();
        leiste.bind_property("active", &teilung, "show-sidebar").bidirectional().sync_create().build();

        let hinweise = adw::ToastOverlay::new();
        hinweise.set_child(Some(&teilung));
        let fenster = adw::ApplicationWindow::builder()
            .application(app)
            .title("Temnora")
            .default_width(1200)
            .default_height(800)
            .maximized(true)
            .width_request(360)
            .height_request(300)
            .content(&hinweise)
            .build();
        // Auf schmalen Fenstern liegt die Liste über dem Bild
        let schmal = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 700sp").expect("feste Bedingung"),
        );
        schmal.add_setter(&teilung, "collapsed", Some(&true.to_value()));
        fenster.add_breakpoint(schmal);

        let h = Hauptfenster(Rc::new(Teile {
            fenster,
            ansicht,
            mpr,
            felder,
            anordnung: RefCell::default(),
            angebot: glib::WeakRef::new(),
            liste,
            stapel,
            start,
            titel,
            hinweise,
            balken,
            vorschau: RefCell::default(),
            serien: RefCell::default(),
            abbruch: RefCell::default(),
            lauf: Cell::default(),
            liste_nr: Cell::default(),
            ordner: RefCell::default(),
            pacs: OnceCell::new(),
        }));
        // Ein Feld ganz groß: nur noch das Bild auf dem Monitor, danach alles wie zuvor
        let (l, i, f) = (teilung.downgrade(), inhalt.downgrade(), h.0.fenster.downgrade());
        let vorher = Rc::new(Cell::new((true, false)));
        let v = vorher.clone();
        h.0.felder.bei_gross(move |an| {
            let (Some(l), Some(i), Some(f)) = (l.upgrade(), i.upgrade(), f.upgrade()) else { return };
            if an {
                v.set((l.shows_sidebar(), f.is_fullscreen()));
            }
            // Sonst blendet sie sich beim Wechsel der Fensterbreite von selbst wieder ein
            l.set_pin_sidebar(an);
            let (liste, voll) = if an { (false, true) } else { v.get() };
            l.set_show_sidebar(liste);
            i.set_reveal_top_bars(!an);
            f.set_fullscreened(voll);
        });
        // Beendet die Fensterverwaltung das Vollbild, fehlte sonst die Kopfleiste
        let (fe, voll) = (h.0.felder.downgrade(), Cell::new(false));
        h.0.fenster.connect_fullscreened_notify(move |f| {
            if voll.replace(f.is_fullscreen()) && !f.is_fullscreen() && let Some(fe) = fe.upgrade().filter(|x| x.gross().is_some()) {
                vorher.set((vorher.get().0, false));
                fe.zeige_alle();
            }
        });
        h.0.fenster.add_action(&gio::PropertyAction::new("leiste", &teilung, "show-sidebar"));
        h.verbinde();
        // Tasten, Hinweise und Menü folgen den Einstellungen
        let tipps: Vec<_> = tipps.into_iter().map(|(w, text, id)| (w.downgrade(), text, id)).collect();
        let (app, t) = (app.downgrade(), Rc::downgrade(&h.0));
        let folge = move || {
            let (Some(app), Some(t)) = (app.upgrade(), t.upgrade()) else { return false };
            belegung::wende_an(&app);
            t.mpr.einstellungen_geaendert();
            t.ansicht.film_neu_takten();
            for (w, text, id) in &tipps {
                if let Some(w) = w.upgrade() {
                    w.set_tooltip_text(Some(&mit_taste(text, id)));
                }
            }
            fuelle_fenstermenue(&f_menue);
            fuelle_anordnungen(&an_menue);
            true
        };
        folge();
        belegung::bei_aenderung(folge);
        if let Some(t) = belegung::ladefehler() {
            h.0.hinweis(&glib::markup_escape_text(&t));
        }
        h
    }

    pub fn schwach(&self) -> Schwach {
        Schwach(Rc::downgrade(&self.0))
    }

    pub fn pacs(&self) -> &Pacs {
        self.0.pacs.get_or_init(|| Pacs::neu(self))
    }

    pub fn fenster(&self) -> &adw::ApplicationWindow {
        &self.0.fenster
    }

    pub fn serien(&self) -> Arc<Vec<Serie>> {
        self.0.serien.borrow().clone()
    }

    pub fn startseite(&self) -> &Startseite {
        &self.0.start
    }

    /// Startseite, Einzelbild oder MPR
    pub fn flaeche(&self) -> Option<glib::GString> {
        self.0.stapel.visible_child_name()
    }

    pub fn liste(&self) -> &gtk::ListBox {
        &self.0.liste
    }

    pub fn mpr(&self) -> &MprAnsicht {
        &self.0.mpr
    }

    pub fn felder(&self) -> &Felder {
        &self.0.felder
    }

    pub fn ansicht(&self) -> &Ansicht {
        &self.0.ansicht
    }

    /// Einzelbild und MPR; die Felder haben dafür ihre Auswahl
    fn frage_grenzen(&self) {
        let a = &self.0.ansicht;
        let Some(ist) = a.fenster_oder_tabelle() else { return };
        let nuklear = a.gezeigte_serie().and_then(|(l, s)| l.upgrade()?.get(s).map(|s| matches!(s.modalitaet.as_str(), "PT" | "NM"))).unwrap_or(false);
        let g = Grenzen::neu(Some(ist), !nuklear);
        let d = adw::AlertDialog::builder()
            .heading(if nuklear { "Fenstergrenzen" } else { "Fenster von Hand" })
            .body(if !nuklear { "Mitte und Breite in der Einheit des Bildes, beim CT in HU" } else if a.hat_suv() { "Untere und obere Grenze in SUV" } else { "Untere und obere Grenze in der Einheit des Bildes" })
            .extra_child(&g.kasten)
            .default_response("ja")
            .close_response("nein")
            .build();
        d.add_responses(&[("nein", "Abbrechen"), ("ja", "Anwenden")]);
        d.set_response_appearance("ja", adw::ResponseAppearance::Suggested);
        let s = d.downgrade();
        g.bei_aenderung(move |gut| {
            if let Some(d) = s.upgrade() {
                d.set_response_enabled("ja", gut);
            }
        });
        let (s, w) = (d.downgrade(), a.downgrade());
        // Bezieht sich auf die Serie, für die gefragt wurde
        let (serie, suv) = (a.serie(), a.hat_suv());
        let setze = move |f: Fenster| {
            if let Some(a) = w.upgrade().filter(|a| a.serie() == serie && a.hat_suv() == suv) {
                a.setze_fenster(Some(f));
            }
        };
        let (fertig, e) = (setze.clone(), g.schwach());
        g.bei_eingabe(move |f| {
            fertig(f);
            if let Some(d) = s.upgrade() {
                d.force_close();
            }
        });
        d.connect_response(Some("ja"), move |_, _| {
            if let Some(f) = e().and_then(|g| g.fenster()) {
                setze(f);
            }
        });
        d.present(Some(&self.0.fenster));
    }

    fn aktion(&self, name: &str, f: impl Fn(&Self) + 'static) {
        let a = gio::SimpleAction::new(name, None);
        let s = Rc::downgrade(&self.0);
        a.connect_activate(move |_, _| {
            if let Some(t) = s.upgrade() {
                f(&Hauptfenster(t));
            }
        });
        self.0.fenster.add_action(&a);
    }

    fn schalter(&self, name: &str, f: impl Fn(&Ansicht, bool) + 'static) {
        let a = gio::SimpleAction::new_stateful(name, None, &true.to_variant());
        let s = self.0.ansicht.downgrade();
        a.connect_activate(move |a, _| {
            let neu = !a.state().and_then(|z| z.get::<bool>()).unwrap_or(true);
            a.set_state(&neu.to_variant());
            if let Some(s) = s.upgrade() {
                f(&s, neu);
            }
        });
        self.0.fenster.add_action(&a);
    }

    fn verbinde(&self) {
        self.aktion("oeffnen", |h| h.waehle(true));
        self.aktion("dateien", |h| h.waehle(false));
        self.aktion("pacs", |h| h.pacs().zeige(&h.0.fenster));
        self.aktion("pet-angaben", |h| {
            // Bei mehreren Feldern gilt es für die Serie im aktiven
            if let Some(((_, ort), serie)) = h.0.felder.aktiv().zip(h.0.felder.aktive_auflage()) {
                if h.0.serien.borrow().get(serie).is_none_or(|s| s.dateiwerte().is_none()) {
                    return h.0.hinweis("Das aktive Feld zeigt keine PET-Serie mit Angaben zur Injektion");
                }
                h.0.ansicht.zeige_serie_bei(serie, ort.punkt);
            }
            drop(crate::angaben::zeige(h));
        });
        self.aktion("pet-aufnahme", |h| {
            let nr = h.0.felder.aktive_auflage().or(h.0.ansicht.serie());
            let serie = nr.and_then(|i| h.0.serien.borrow().get(i).cloned()).filter(|s| s.modalitaet == "PT");
            match nr.zip(serie) {
                Some((i, s)) => drop(crate::aufnahme::zeige(&h.0.fenster, s, h.0.ansicht.eigene_von(i))),
                None => h.0.hinweis("Das aktive Feld zeigt keine PET-Serie"),
            }
        });
        self.aktion("einpassen", |h| {
            h.0.ansicht.einpassen();
            h.0.mpr.einpassen();
            h.0.felder.einpassen();
        });
        self.aktion("mpr-gerade", |h| h.0.mpr.stelle_gerade());
        self.aktion("umkehren", |h| match h.0.felder.ist_leer() {
            true => h.0.ansicht.umkehren(),
            false => h.0.felder.umkehren(),
        });
        // Nur die jüngste Meldung darf stehen: Ihr Knopf holt zurück, was sie nennt
        let letzte = Rc::new(RefCell::new(glib::WeakRef::<adw::Toast>::new()));
        let alt = letzte.clone();
        self.aktion("messungen-loeschen", move |h| {
            let t = &h.0;
            // Nichts löschen, was gerade nicht zu sehen ist
            let n = t.ansicht.loesche_mit_rueckweg(|| {
                if t.mpr_an() {
                    t.mpr.loesche_messungen();
                } else if !t.felder.ist_leer() {
                    t.felder.loesche_messungen();
                } else if t.stapel.visible_child_name().as_deref() == Some("bild") {
                    t.ansicht.loesche_messungen();
                }
            });
            if n == 0 {
                return t.hinweis("Hier ist keine Messung zu löschen; in der MIP geht es nicht, dort liegt alles übereinander");
            }
            let text = if n == 1 { "1 Messung gelöscht".to_string() } else { format!("{n} Messungen gelöscht") };
            if let Some(x) = alt.borrow().upgrade() {
                x.dismiss();
            }
            let x = adw::Toast::builder().title(text).button_label("Rückgängig").action_name("win.messungen-zurueck").build();
            alt.borrow().set(Some(&x));
            t.hinweise.add_toast(x);
        });
        self.aktion("messungen-zurueck", move |h| {
            if let Some(x) = letzte.borrow().upgrade() {
                x.dismiss();
            }
            h.0.hinweis(&match h.0.ansicht.hole_geloeschte() {
                0 => "Es gibt keine gelöschte Messung".to_string(),
                1 => "1 Messung zurückgeholt".into(),
                n => format!("{n} Messungen zurückgeholt"),
            });
        });
        self.aktion("fenster-datei", |h| match h.0.felder.ist_leer() {
            true => h.0.ansicht.setze_fenster(None),
            false => h.0.felder.fenster_vorgabe(),
        });
        self.aktion("fenster-grenzen", |h| match h.0.felder.ist_leer() {
            true => h.frage_grenzen(),
            false => h.0.felder.zeige_auswahl(),
        });
        self.aktion("feld-allein", |h| match h.0.felder.ist_leer() {
            true if h.0.mpr_an() => h.0.mpr.wechsle_gross(),
            true => h.0.ansicht.einpassen(),
            false => h.0.felder.wechsle_gross(),
        });
        self.aktion("einstellungen", |h| {
            // Eine gehaltene Taste wiederholt sich; nie zwei Dialoge übereinander
            if h.0.fenster.visible_dialog().is_none() {
                crate::einstellungen::zeige(&h.0.fenster);
            }
        });
        self.aktion("info", |h| h.info());
        self.aktion("vollbild", |h| h.0.fenster.set_fullscreened(!h.0.fenster.is_fullscreen()));
        self.aktion("schliessen", |h| h.0.fenster.close());
        self.schalter("beschriftung", |a, an| a.setze_beschriftung(an));
        self.schalter("weich", |a, an| a.setze_weich(an));
        self.schalter("patient", |a, an| a.setze_patient(an));

        let w = gio::SimpleAction::new_stateful("werkzeug", Some(glib::VariantTy::STRING), &"fenstern".to_variant());
        let s = self.0.ansicht.downgrade();
        w.connect_activate(move |a, p| {
            let (Some(p), Some(s)) = (p, s.upgrade()) else { return };
            // Dieselbe Taste noch einmal führt zurück zum Fenstern
            let zurueck = "fenstern".to_variant();
            let p = if a.state().as_ref() == Some(p) { &zurueck } else { p };
            a.set_state(p);
            s.setze_werkzeug(match p.str() {
                Some("messen") => Werkzeug::Messen,
                Some("ellipse") => Werkzeug::Ellipse,
                Some("rechteck") => Werkzeug::Rechteck,
                Some("winkel") => Werkzeug::Winkel,
                Some("kugel") => Werkzeug::Kugel,
                Some("verschieben") => Werkzeug::Verschieben,
                Some("blaettern") => Werkzeug::Blaettern,
                _ => Werkzeug::Fenstern,
            });
        });
        self.0.fenster.add_action(&w);

        let m = gio::SimpleAction::new_stateful("mpr", None, &false.to_variant());
        let t = Rc::downgrade(&self.0);
        m.connect_activate(move |a, _| {
            let Some(t) = t.upgrade().filter(|t| !t.serien.borrow().is_empty()) else { return };
            let an = !a.state().and_then(|z| z.get::<bool>()).unwrap_or(false);
            t.verlasse_felder();
            t.setze_mpr(an);
            t.zeige_flaeche();
        });
        self.0.fenster.add_action(&m);

        let an = gio::SimpleAction::new_stateful("anordnung", Some(glib::VariantTy::STRING), &"".to_variant());
        let t = Rc::downgrade(&self.0);
        an.connect_activate(move |_, p| {
            if let (Some(t), Some(id)) = (t.upgrade(), p.and_then(|p| p.str())) {
                t.ordne_an(id);
            }
        });
        self.0.fenster.add_action(&an);
        let wahl = gio::SimpleAction::new("feld-serie", Some(glib::VariantTy::STRING));
        let t = Rc::downgrade(&self.0);
        wahl.connect_activate(move |_, p| {
            let teile = p.and_then(|p| p.str()).and_then(|p| p.split_once(':')).and_then(|(f, s)| Some((f.parse().ok()?, s.parse().ok()?)));
            if let (Some(t), Some((feld, serie))) = (t.upgrade(), teile) {
                t.belege(feld, serie);
            }
        });
        self.0.fenster.add_action(&wahl);
        let koppeln = gio::SimpleAction::new_stateful("kopplung", None, &true.to_variant());
        let zwang = gio::SimpleAction::new_stateful("kopplung-erzwingen", None, &false.to_variant());
        let t = Rc::downgrade(&self.0);
        koppeln.connect_activate(move |_, _| {
            if let Some(t) = t.upgrade() {
                t.felder.kopple();
                t.zeige_kopplung();
            }
        });
        let t = Rc::downgrade(&self.0);
        zwang.connect_activate(move |_, _| {
            if let Some(t) = t.upgrade() {
                t.felder.erzwinge(!t.felder.kopplung().1);
                t.zeige_kopplung();
            }
        });
        self.0.fenster.add_action(&koppeln);
        self.0.fenster.add_action(&zwang);

        let farbe = gio::SimpleAction::new("farbtabelle", Some(glib::VariantTy::STRING));
        let (fe, an) = (self.0.felder.downgrade(), self.0.ansicht.downgrade());
        let mp = self.0.mpr.downgrade();
        farbe.connect_activate(move |_, p| {
            let (Some(f), Some(an), Some(x)) = (fe.upgrade(), an.upgrade(), p.and_then(|p| Farbe::aus(p.str()?))) else { return };
            if f.ist_leer() {
                an.setze_farbe(x);
                mp.upgrade().into_iter().for_each(|m| m.farbe_geaendert());
            } else {
                f.setze_farbe(x);
            }
        });
        self.0.fenster.add_action(&farbe);
        // Ruft, wer auf die genaue Fassung gewartet hat; mehrere Felder ergeben eine Meldung
        let fertig = gio::SimpleAction::new("fassung-fertig", Some(glib::VariantTy::STRING));
        let (h, letzte) = (self.0.hinweise.downgrade(), RefCell::new(glib::WeakRef::<adw::Toast>::new()));
        fertig.connect_activate(move |_, p| {
            let (Some(h), Some(text)) = (h.upgrade(), p.and_then(|p| p.str())) else { return };
            if let Some(t) = letzte.borrow().upgrade() {
                t.dismiss();
            }
            let t = adw::Toast::builder().title(text).timeout(3).build();
            letzte.borrow().set(Some(&t));
            h.add_toast(t);
        });
        self.0.fenster.add_action(&fertig);
        let deckt = gio::SimpleAction::new("deckkraft", Some(glib::VariantTy::STRING));
        let fe = self.0.felder.downgrade();
        deckt.connect_activate(move |_, p| {
            if let (Some(f), Some(x)) = (fe.upgrade(), p.and_then(|p| p.str()?.parse::<f64>().ok())) {
                f.setze_deckkraft(x / 100.0);
            }
        });
        self.0.fenster.add_action(&deckt);
        self.aktion("mip-film", |h| {
            if h.0.mpr_an() {
                h.0.hinweis("Den Film gibt es im Einzelbild und für die MIP");
            } else if h.0.felder.ist_leer() {
                if !h.0.ansicht.film() {
                    h.0.hinweis("Die Serie hat nur ein Bild");
                }
            } else if !h.0.felder.film() {
                h.0.hinweis(&mit_taste("Der Film braucht ein Feld mit MIP", "anordnung::alles"));
            }
        });
        for (name, um) in [("film-schneller", 1), ("film-langsamer", -1)] {
            self.aktion(name, move |h| {
                let ist = belegung::mit(|b| b.start.film);
                let i = belegung::FILM.iter().position(|x| *x >= ist).unwrap_or(0) as i32;
                let neu = belegung::FILM[(i + um).clamp(0, belegung::FILM.len() as i32 - 1) as usize];
                if let Err(e) = belegung::aendere(|b| b.start.film = neu) {
                    h.0.hinweis(&e);
                }
                h.0.hinweis(&format!("Film: {neu} Bilder je Sekunde"));
            });
        }
        let drehen = gio::SimpleAction::new("drehen", Some(glib::VariantTy::STRING));
        let s = Rc::downgrade(&self.0);
        drehen.connect_activate(move |_, p| {
            use crate::drehung::Drehung;
            let (Some(t), Some(p)) = (s.upgrade(), p) else { return };
            if t.mpr_an() || !t.felder.ist_leer() {
                return t.hinweis("Drehen und Spiegeln gibt es nur im Einzelbild");
            }
            t.ansicht.drehe(match p.str() {
                Some("rechts") => Some(Drehung::RECHTS),
                Some("links") => Some(Drehung::LINKS),
                Some("waagerecht") => Some(Drehung::WAAGERECHT),
                Some("senkrecht") => Some(Drehung::SENKRECHT),
                _ => None,
            });
        });
        self.0.fenster.add_action(&drehen);
        self.aktion("dicom-felder", |h| {
            let t = &h.0;
            // Gehaltene Tasten wiederholen sich
            if t.fenster.visible_dialog().is_some() {
                return;
            }
            let z = t.ansicht.zustand();
            // In Feldern und den drei Ebenen die Schicht, die dem gewählten Ort am nächsten liegt
            let ort = t.felder.aktive_auflage().zip(t.felder.aktiv().map(|a| a.1.punkt)).or_else(|| z.serie.filter(|_| t.mpr_an() && t.mpr.zustand().fertig).map(|s| (s, t.mpr.zustand().punkt)));
            let serien = t.serien.borrow();
            let bild = match ort {
                Some((s, p)) => serien.get(s).and_then(|s| {
                    let weit = |b: &modell::BildRef| b.lage.map_or(f64::INFINITY, |l| crate::geometrie::skalar(std::array::from_fn(|k| p[k] - l.ort[k]), l.normale()).abs());
                    s.bilder.iter().min_by(|a, b| weit(a).total_cmp(&weit(b))).map(|b| (s, b))
                }),
                None => z.serie.and_then(|s| serien.get(s)).and_then(|s| Some((s, s.bilder.get(z.gezeigt.unwrap_or(z.index))?))),
            };
            if let Some((s, b)) = bild {
                let nr = b.nummer.map_or(String::new(), |n| format!(" · Bild {n}"));
                crate::dateifelder::zeige(&t.fenster, b.pfad.clone(), &format!("{}{nr}", s.name));
            }
        });
        for (name, um) in [("deckkraft-mehr", 0.1), ("deckkraft-weniger", -0.1)] {
            self.aktion(name, move |h| h.0.felder.setze_deckkraft(((h.0.felder.deckkraft() + um) * 10.0).round() / 10.0));
        }
        let dicke = gio::SimpleAction::new_stateful("mpr-dicke", Some(glib::VariantTy::STRING), &"vorgabe".to_variant());
        let s = self.0.mpr.downgrade();
        dicke.connect_activate(move |a, p| {
            let (Some(s), Some(p)) = (s.upgrade(), p) else { return };
            let mm = p.str().and_then(|t| t.parse::<u32>().ok()).map(f64::from);
            if mm.is_some() || p.str() == Some("vorgabe") {
                a.set_state(p);
                s.setze_dicke(mm);
            }
        });
        self.0.fenster.add_action(&dicke);
        let glatt = gio::SimpleAction::new_stateful("ct-glatt", Some(glib::VariantTy::STRING), &"aus".to_variant());
        let scharf = gio::SimpleAction::new_stateful("ct-scharf", None, &false.to_variant());
        let t = Rc::downgrade(&self.0);
        let setze = move |vergleichen: bool, aendern: &dyn Fn(&mut Wunsch)| {
            let Some(t) = t.upgrade() else { return Wunsch::default() };
            let mut f = t.ansicht.fassung();
            aendern(&mut f);
            t.ansicht.setze_fassung(f);
            t.mpr.fassung_geaendert();
            t.felder.fassung_geaendert();
            // Der Vergleich beginnt und endet mit der Verbesserung
            let an = t.ansicht.serie().is_some_and(|s| t.verbessert(s));
            if t.vergleicht() && !an {
                t.verlasse_felder();
                t.zeige_flaeche();
            } else if vergleichen {
                t.vergleiche(true);
            }
            f
        };
        // In the single image the key opens the comparison, even if the filter is already on. None: nothing to do here
        let t = Rc::downgrade(&self.0);
        let oeffnet = move |modalitaet: &str, ist_an: bool| -> Option<bool> {
            let t = t.upgrade()?;
            if t.im_einzelbild(modalitaet) {
                return Some(true);
            }
            // One series alone, and of the other kind: the key would have an effect nobody sees
            let bild = t.stapel.visible_child_name().as_deref() == Some("bild");
            let fremd = t.vergleicht() && t.ansicht.serie().is_some_and(|s| t.serien.borrow()[s].modalitaet != modalitaet);
            if (bild || fremd) && !ist_an {
                t.hinweis(if modalitaet == "CT" { "Das gilt nur für CT" } else { "Das gilt nur für PET" });
                return None;
            }
            Some(false)
        };
        type Setzer = fn(&mut Wunsch, Option<Staerke>);
        let pet = gio::SimpleAction::new_stateful("pet-glatt", Some(glib::VariantTy::STRING), &"aus".to_variant());
        let stufen: [(&gio::SimpleAction, &str, Setzer); 2] = [(&glatt, "CT", |w, s| w.ct.glatt = s), (&pet, "PT", |w, s| w.pet = s)];
        for (aktion, modalitaet, stelle) in stufen {
            let (s, oeffnet) = (setze.clone(), oeffnet.clone());
            aktion.connect_activate(move |a, p| {
                let Some(p) = p else { return };
                let Some(oeffnet) = (if p.str() == Some("aus") { Some(false) } else { oeffnet(modalitaet, a.state().as_ref() == Some(p)) }) else { return };
                // Dieselbe Taste noch einmal zeigt wieder das Original
                let neu = match p.str().filter(|_| oeffnet || a.state().as_ref() != Some(p)) {
                    Some("leicht") => Some(Staerke::Leicht),
                    Some("stark") => Some(Staerke::Stark),
                    _ => None,
                };
                s(oeffnet, &|w| stelle(w, neu));
                a.set_state(&match neu { None => "aus", Some(Staerke::Leicht) => "leicht", Some(Staerke::Stark) => "stark" }.to_variant());
            });
        }
        self.0.fenster.add_action(&pet);
        scharf.connect_activate(move |a, _| {
            let Some(oeffnet) = oeffnet("CT", a.state().and_then(|z| z.get()) == Some(true)) else { return };
            let f = setze(oeffnet, &|w| w.ct.scharf = oeffnet || !w.ct.scharf);
            a.set_state(&f.ct.scharf.to_variant());
        });
        self.0.fenster.add_action(&glatt);
        self.0.fenster.add_action(&scharf);
        let fein = gio::SimpleAction::new_stateful("ct-fein", None, &false.to_variant());
        let t = Rc::downgrade(&self.0);
        fein.connect_activate(move |a, _| {
            let Some(t) = t.upgrade() else { return };
            let an = a.state().and_then(|z| z.get()) != Some(true);
            // Elsewhere nobody would see it
            if an && !t.mpr_an() {
                return t.hinweis(&mit_taste("Feinere Übergänge gibt es in den drei Ebenen", "mpr"));
            }
            match t.mpr.setze_fein(an) {
                Ok(()) => a.set_state(&an.to_variant()),
                Err(grund) => t.hinweis(grund),
            }
        });
        self.0.fenster.add_action(&fein);
        let art = gio::SimpleAction::new_stateful("mpr-art", Some(glib::VariantTy::STRING), &ARTEN[0].0.to_variant());
        let s = self.0.mpr.downgrade();
        art.connect_activate(move |a, p| {
            let (Some(s), Some(p)) = (s.upgrade(), p) else { return };
            if let Some(x) = ARTEN.iter().find(|x| Some(x.0) == p.str()) {
                a.set_state(p);
                s.setze_art(x.2);
            }
        });
        self.0.fenster.add_action(&art);

        let ct = gio::SimpleAction::new("fenster-ct", Some(glib::VariantTy::STRING));
        ct.set_enabled(false);
        let s = self.0.ansicht.downgrade();
        let fe = self.0.felder.downgrade();
        ct.connect_activate(move |_, p| {
            let (Some(p), Some(s)) = (p.and_then(|p| p.str()), s.upgrade()) else { return };
            if let Some(f) = belegung::mit(|b| b.ct.iter().find(|v| v.id == p).map(|v| v.fenster)) {
                match fe.upgrade().filter(|f| !f.ist_leer()) {
                    Some(x) => x.setze_fenster("CT", f),
                    None => s.setze_fenster(Some(f)),
                }
            }
        });
        self.0.fenster.add_action(&ct);
        let pet = gio::SimpleAction::new("fenster-pet", Some(glib::VariantTy::STRING));
        pet.set_enabled(false);
        let s = self.0.ansicht.downgrade();
        let fe = self.0.felder.downgrade();
        pet.connect_activate(move |_, p| {
            let Some(f) = p.and_then(|p| p.str()).and_then(|p| p.split_once(' ')).and_then(|(a, b)| belegung::gueltig(a.parse().ok()?, b.parse().ok()?)) else { return };
            match fe.upgrade().filter(|f| !f.ist_leer()) {
                Some(x) => x.setze_fenster("PT", f),
                // Ohne SUV wären es Bq/ml
                None => s.upgrade().filter(|s| s.hat_suv()).into_iter().for_each(|s| s.setze_fenster(Some(f))),
            }
        });
        self.0.fenster.add_action(&pet);
        // Die Ziffern gelten für das, was gerade zu sehen ist
        for (platz, _) in belegung::PLAETZE {
            let (ct, pet) = (ct.downgrade(), pet.downgrade());
            self.aktion(platz, move |h| {
                let gilt = |m: &str| h.0.felder.ziffern().is_none_or(|z| z == m);
                let Some(p) = belegung::mit(|b| b.plaetze.get(platz).cloned()) else { return };
                if let (Some(ct), Some(pet)) = (ct.upgrade(), pet.upgrade()) {
                    // Eine gesperrte Aktion tut nichts
                    if let Some(id) = p.ct.filter(|_| gilt("CT")) {
                        ct.activate(Some(&id.to_variant()));
                    }
                    if let Some(f) = p.pet.filter(|_| gilt("PT")) {
                        pet.activate(Some(&petziel(&f).to_variant()));
                    }
                }
            });
        }

        let abg = gio::SimpleAction::new_stateful("abgrenzung", Some(glib::VariantTy::STRING), &ABGRENZUNGEN[0].0.to_variant());
        let s = self.0.ansicht.downgrade();
        abg.connect_activate(move |a, p| {
            let (Some(p), Some(s)) = (p, s.upgrade()) else { return };
            if let Some(x) = ABGRENZUNGEN.iter().find(|x| Some(x.0) == p.str()) {
                a.set_state(p);
                s.setze_abgrenzung(x.2);
            }
        });
        self.0.fenster.add_action(&abg);

        let t = Rc::downgrade(&self.0);
        self.0.liste.connect_row_selected(move |_, z| {
            let (Some(t), Some(z)) = (t.upgrade(), z) else { return };
            let i = z.index() as usize;
            let s = t.serien.borrow().clone();
            let Some(s) = s.get(i) else { return };
            t.titel.set_title(if s.name.is_empty() { "Ohne Bezeichnung" } else { &s.name });
            t.titel.set_subtitle(&s.studie);
            // Bei mehreren Feldern kommt die Serie ins aktive
            if t.anordnung.borrow().is_some() {
                return t.belege(t.felder.aktives_feld(), i);
            }
            t.ansicht.zeige_serie(i);
            t.sperre_aktionen();
        });

        // Serie aus der Liste auf ein Feld oder ins Bild gezogen
        let t = Rc::downgrade(&self.0);
        self.0.felder.bei_ablage(move |feld, serie| {
            if let Some(t) = t.upgrade() && let Some(serie) = t.gezogene(serie) {
                t.belege(feld, serie);
            }
        });
        for w in [self.0.ansicht.upcast_ref::<gtk::Widget>(), self.0.mpr.upcast_ref()] {
            let ziel = gtk::DropTarget::new(u64::static_type(), gdk::DragAction::COPY);
            let t = Rc::downgrade(&self.0);
            ziel.connect_drop(move |_, wert, _, _| {
                let (Some(t), Ok(serie)) = (t.upgrade(), wert.get::<u64>()) else { return false };
                let Some(serie) = t.gezogene(serie) else { return false };
                let zeile = t.liste.row_at_index(serie as i32);
                t.liste.select_row(zeile.as_ref());
                zeile.is_some()
            });
            w.add_controller(ziel);
        }

        // Nach einem Klick in die Liste gehen die Pfeiltasten ans Bild
        let t = Rc::downgrade(&self.0);
        self.0.liste.connect_row_activated(move |_, z| {
            if let Some(t) = t.upgrade() {
                // Auch wenn die Zeile schon gewählt war: Das aktive Feld kann inzwischen ein anderes sein
                if t.anordnung.borrow().is_some() {
                    t.belege(t.felder.aktives_feld(), z.index() as usize);
                }
                t.zeige_flaeche();
            }
        });

        let t = Rc::downgrade(&self.0);
        self.0.ansicht.bei_vorschau(move |i, tex| {
            if let Some(t) = t.upgrade()
                && let Some(b) = t.vorschau.borrow().get(i)
            {
                b.set_paintable(Some(&tex));
            }
        });

        let t = Rc::downgrade(&self.0);
        self.0.start.abbrechen.connect_clicked(move |_| {
            if let Some(t) = t.upgrade() {
                Hauptfenster(t).neuer_lauf();
            }
        });

        let ziel = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let t = Rc::downgrade(&self.0);
        ziel.connect_drop(move |_, wert, _, _| {
            let (Some(t), Ok(l)) = (t.upgrade(), wert.get::<gdk::FileList>()) else { return false };
            let pfade: Vec<PathBuf> = l.files().iter().filter_map(|f| f.path()).collect();
            let da = !pfade.is_empty();
            if da {
                Hauptfenster(t).lade(pfade);
            }
            da
        });
        self.0.fenster.add_controller(ziel);

        // Das Fenster hält seine Teile selbst am Leben. Loslassen beim Schließen, nicht erst bei „destroy“: Das kommt
        // erst nach dem letzten Verweis, also nie.
        let halten = RefCell::new(Some(self.0.clone()));
        self.0.fenster.connect_close_request(move |_| {
            if let Some(t) = halten.take() {
                // Laufendes Einlesen beenden; sein Ergebnis zählt nicht mehr
                Hauptfenster(t.clone()).neuer_lauf();
                if let Some(p) = t.pacs.get() {
                    p.beende();
                }
                // Patientendaten sofort entfernen, auch wenn noch jemand auf das Fenster verweist
                t.ordner.take();
                t.serien.take();
                t.vorschau.take();
                t.mpr.setze_an(false);
                t.felder.leere();
                t.ansicht.setze_serien(Arc::default());
                t.liste.unset_header_func();
                t.liste.remove_all();
                t.titel.set_title("");
                t.titel.set_subtitle("");
                crate::vorrat::raeume();
            }
            glib::Propagation::Proceed
        });
    }

    fn waehle(&self, ordner: bool) {
        let d = gtk::FileDialog::builder().title(if ordner { "DICOM-Ordner öffnen" } else { "DICOM-Dateien öffnen" }).build();
        let h = self.clone();
        glib::spawn_future_local(async move {
            let pfade = if ordner {
                d.select_folder_future(Some(&h.0.fenster)).await.ok().and_then(|f| f.path()).into_iter().collect()
            } else {
                match d.open_multiple_future(Some(&h.0.fenster)).await {
                    Ok(l) => l.iter::<gio::File>().flatten().filter_map(|f| f.path()).collect::<Vec<_>>(),
                    Err(_) => Vec::new(),
                }
            };
            if !pfade.is_empty() {
                h.lade(pfade);
            }
        });
    }

    /// Studie aus dem Zwischenspeicher zeigen; der Ordner bleibt, solange ihre Bilder zu sehen sind.
    pub fn zeige_studie(&self, serien: Vec<Serie>, ordner: Ordner, warnung: Option<String>) {
        // Ein noch laufendes Einlesen darf diese Bilder nicht gleich wieder ersetzen
        self.neuer_lauf();
        if self.zeige(serien, warnung) {
            // Erst jetzt den bisherigen Ordner freigeben: Bis hierher waren seine Bilder zu sehen
            self.0.ordner.replace(Some(ordner));
        }
    }

    fn neuer_lauf(&self) -> (u64, Arc<AtomicBool>) {
        let abbruch = Arc::new(AtomicBool::new(false));
        self.0.abbruch.replace(abbruch.clone()).store(true, Ordering::Relaxed);
        self.0.lauf.set(self.0.lauf.get() + 1);
        self.0.balken.set_visible(false);
        self.0.start.bereit();
        (self.0.lauf.get(), abbruch)
    }

    pub fn lade(&self, pfade: Vec<PathBuf>) {
        let (lauf, abbruch) = self.neuer_lauf();
        // Sind schon Bilder da, bleiben sie stehen, bis die neuen gelesen sind
        if self.0.serien.borrow().is_empty() {
            self.0.start.fortschritt(None);
        } else {
            self.0.balken.set_fraction(0.0);
            self.0.balken.set_visible(true);
        }
        let (s, r) = async_channel::unbounded();
        std::thread::spawn(move || {
            let (serien, kaputt) = modell::lies_pfade(&pfade, &abbruch, |i, n| {
                let _ = s.send_blocking(Meldung::Stand(i, n));
            });
            let _ = s.send_blocking(Meldung::Fertig(serien, kaputt));
        });
        let t = Rc::downgrade(&self.0);
        glib::spawn_future_local(async move {
            while let Ok(m) = r.recv().await {
                let Some(t) = t.upgrade() else { return };
                if t.lauf.get() != lauf {
                    return;
                }
                match m {
                    Meldung::Stand(i, n) if t.start.laedt() => t.start.fortschritt(Some((i, n))),
                    Meldung::Stand(i, n) => t.balken.set_fraction(i as f64 / n.max(1) as f64),
                    Meldung::Fertig(serien, kaputt) => {
                        t.balken.set_visible(false);
                        t.start.bereit();
                        let h = Hauptfenster(t);
                        if h.zeige(serien, unlesbar(kaputt)) {
                            h.0.ordner.take();
                        }
                        return;
                    }
                }
            }
        });
    }

    /// false: nichts zu zeigen, die bisherigen Bilder bleiben
    fn zeige(&self, serien: Vec<Serie>, warnung: Option<String>) -> bool {
        let t = &self.0;
        if serien.is_empty() {
            t.hinweise.add_toast(adw::Toast::new("Keine DICOM-Bilder gefunden"));
            return false;
        }
        let serien = Arc::new(serien);
        // Andere Bilder beginnen in derselben Anordnung, wenn sie dafür passende Serien haben
        let anordnung = t.anordnung.take().map(|a| a.id).filter(|id| id != anordnung::VERGLEICH);
        t.verwirf_angebot();
        t.felder.leere();
        if let Some(a) = t.schalter("anordnung") {
            a.set_state(&"".to_variant());
        }
        t.liste.remove_all();
        static LISTEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        t.liste_nr.set(LISTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        t.serien.replace(serien.clone());
        t.vorschau.replace(serien.iter().map(|_| gtk::Image::builder().pixel_size(64).build()).collect());
        for (n, (s, b)) in serien.iter().zip(t.vorschau.borrow().iter()).enumerate() {
            let z = zeile(s, b);
            let zieh = gtk::DragSource::builder().actions(gdk::DragAction::COPY).content(&gdk::ContentProvider::for_value(&((t.liste_nr.get() << 32) | n as u64).to_value())).build();
            let bild = b.downgrade();
            zieh.connect_drag_begin(move |q, _| {
                if let Some(p) = bild.upgrade().and_then(|b| b.paintable()) {
                    q.set_icon(Some(&p.current_image()), 0, 0);
                }
            });
            z.add_controller(zieh);
            t.liste.append(&z);
        }
        let fuer_kopf = serien.clone();
        t.liste.set_header_func(move |z, vor| {
            let s = &fuer_kopf[(z.index() as usize).min(fuer_kopf.len() - 1)];
            let neu = vor.is_none_or(|v| fuer_kopf.get(v.index() as usize).is_none_or(|v| v.studie_uid != s.studie_uid));
            z.set_header(neu.then(|| studienkopf(s)).as_ref());
        });
        t.ansicht.setze_warnung(warnung);
        t.ansicht.setze_serien(serien);
        t.liste.select_row(t.liste.row_at_index(0).as_ref());
        t.felder.setze_deckkraft(belegung::mit(|b| b.start.deckkraft));
        t.zeige_flaeche();
        let id = anordnung.unwrap_or_else(|| belegung::mit(|b| anordnung::beginn(&t.serien.borrow(), &b.beginn_petct, &b.beginn_ct).to_string()));
        if !id.is_empty() {
            t.ordne_an(&id);
        }
        true
    }

    fn info(&self) {
        adw::AboutDialog::builder()
            .application_name(programm::NAME)
            .application_icon(APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name(programm::URHEBER)
            .copyright(programm::urheber())
            .license_type(gtk::License::Agpl30)
            .comments(format!("Betrachter für DICOM-Bilder.\n\n{}\n{}", programm::version(), programm::ZWECK))
            .debug_info(programm::angaben())
            .debug_info_filename("temnora.txt")
            .build()
            .present(Some(&self.0.fenster));
    }
}

fn beschriftung(text: &str, klassen: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .tooltip_text(text)
        .css_classes(klassen.iter().copied().collect::<Vec<_>>())
        .build()
}

fn studienkopf(s: &Serie) -> gtk::Box {
    let b = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(12)
        .margin_bottom(4)
        .margin_start(12)
        .margin_end(12)
        .build();
    let name = if s.patient.is_empty() { "Ohne Namen" } else { &s.patient };
    b.append(&beschriftung(name, &["heading"]));
    let zusatz = [s.datum.as_str(), s.studie.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>();
    b.append(&beschriftung(&zusatz.join(" · "), &["caption", "dim-label"]));
    b
}

fn zeile(s: &Serie, bild: &gtk::Image) -> gtk::Box {
    let b = gtk::Box::builder().spacing(10).margin_top(6).margin_bottom(6).build();
    b.append(bild);
    let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
    t.append(&beschriftung(if s.name.is_empty() { "Ohne Bezeichnung" } else { &s.name }, &[]));
    let n = s.bilder.len();
    let info = format!("{} · {n} {}", s.modalitaet, if n == 1 { "Bild" } else { "Bilder" });
    t.append(&beschriftung(&info, &["caption", "dim-label"]));
    b.append(&t);
    b
}
