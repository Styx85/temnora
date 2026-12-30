//! Einstellungen: Tasten, Maus und Standardfenster. Jede Änderung gilt sofort.
use crate::anordnung::{EBENEN, Eigene, RASTER, Rolle};
use crate::ansicht::zahl;
use crate::belegung::{self, Befehl, Belegung, CtFenster, DAZU, KLICKS, MAUSTASTEN, PLAETZE, Rad, Zug};
use crate::bild::{CT_FENSTER, Fenster};
use crate::farbe::Farbe;
use crate::grenzen::Grenzen;
use crate::mpr::Ebene;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Auffrischer = Rc<RefCell<Vec<Box<dyn Fn()>>>>;

/// Der offene Dialog; seine Zeilen lesen nach jeder Änderung neu
#[derive(Clone)]
struct Blatt {
    dialog: glib::WeakRef<adw::PreferencesDialog>,
    zeilen: Auffrischer,
    /// Während die Zeilen neu gefüllt werden, ist eine geänderte Auswahl keine Eingabe
    still: Rc<Cell<bool>>,
}

impl Blatt {
    fn aendere(&self, f: impl FnOnce(&mut Belegung)) {
        if let (Err(e), Some(d)) = (belegung::aendere(f), self.dialog.upgrade()) {
            d.add_toast(adw::Toast::new(&e));
        }
        self.frische_auf();
    }

    fn frische_auf(&self) {
        self.still.set(true);
        self.zeilen.borrow().iter().for_each(|f| f());
        self.still.set(false);
    }

    fn folge(&self, f: impl Fn() + 'static) {
        f();
        self.zeilen.borrow_mut().push(Box::new(f));
    }

    fn sage(&self, text: &str) {
        if let Some(d) = self.dialog.upgrade() {
            d.add_toast(adw::Toast::new(text));
        }
    }

    /// Auswahl aus festen Möglichkeiten
    fn auswahl(&self, titel: &str, namen: &[&str], suchbar: bool, ist: impl Fn() -> usize + 'static, setze: impl Fn(&Blatt, usize) + 'static) -> adw::ComboRow {
        let z = adw::ComboRow::builder().title(titel).model(&gtk::StringList::new(namen)).build();
        // Vor dem ersten Setzen, denn beides verwirft die Auswahl
        if suchbar {
            z.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string")));
            z.set_enable_search(true);
        }
        let s = z.downgrade();
        self.still.set(true);
        self.folge(move || s.upgrade().into_iter().for_each(|s| s.set_selected(ist() as u32)));
        self.still.set(false);
        let b = self.clone();
        z.connect_selected_notify(move |z| {
            if !b.still.get() && z.selected() != gtk::INVALID_LIST_POSITION {
                setze(&b, z.selected() as usize);
            }
        });
        z
    }
}

pub fn zeige(eltern: &adw::ApplicationWindow) -> adw::PreferencesDialog {
    let d = adw::PreferencesDialog::builder().title("Einstellungen").search_enabled(true).content_width(720).content_height(760).build();
    let b = Blatt { dialog: d.downgrade(), zeilen: Auffrischer::default(), still: Rc::default() };
    d.add(&tastenseite(&b, eltern));
    d.add(&mausseite(&b));
    d.add(&fensterseite(&b));
    d.add(&anordnungsseite(&b));
    // Die Zeilen halten den Dialog nur schwach; mit ihm verschwinden auch sie
    let z = b.zeilen.clone();
    d.connect_closed(move |_| {
        z.borrow_mut().clear();
    });
    d.present(Some(eltern));
    d
}

fn seite(titel: &str, name: &str, bild: &str) -> adw::PreferencesPage {
    adw::PreferencesPage::builder().title(titel).name(name).icon_name(bild).build()
}

fn knopf(bild: &str, tipp: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(bild).tooltip_text(tipp).valign(gtk::Align::Center).css_classes(["flat"]).build()
}

fn zuruecksetzen(b: &Blatt, was: &'static str, tun: fn(&mut Belegung)) -> gtk::Button {
    let k = gtk::Button::builder().label("Zurücksetzen").valign(gtk::Align::Center).css_classes(["flat"]).build();
    let b = b.clone();
    k.connect_clicked(move |_| {
        let Some(d) = b.dialog.upgrade() else { return };
        let f = adw::AlertDialog::builder().heading(format!("{was} zurücksetzen?")).body("Eigene Änderungen gehen verloren.").default_response("nein").close_response("nein").build();
        f.add_responses(&[("nein", "Abbrechen"), ("ja", "Zurücksetzen")]);
        f.set_response_appearance("ja", adw::ResponseAppearance::Destructive);
        let b = b.clone();
        f.connect_response(Some("ja"), move |_, _| b.aendere(tun));
        f.present(Some(&d));
    });
    k
}

// ---------------------------------------------------------------- Tasten

fn tastenseite(b: &Blatt, fenster: &adw::ApplicationWindow) -> adw::PreferencesPage {
    let s = seite("Tasten", "tasten", "input-keyboard-symbolic");
    let datei = adw::PreferencesGroup::builder().title("Tastenkürzel").description("Zeile anklicken, dann die neue Taste drücken. Oben links lässt sich nach Befehlen suchen.").build();
    datei.set_header_suffix(Some(&zuruecksetzen(b, "Alle Tasten", Belegung::setze_tasten_zurueck)));
    let z = adw::ActionRow::builder().title("Alle Einstellungen als Datei").subtitle("Tasten, Maus und Fenster an einen anderen Arbeitsplatz mitnehmen").build();
    for (text, laden) in [("Sichern …", false), ("Laden …", true)] {
        let k = gtk::Button::builder().label(text).valign(gtk::Align::Center).build();
        let (b, w) = (b.clone(), fenster.downgrade());
        k.connect_clicked(move |_| w.upgrade().into_iter().for_each(|w| if laden { lade(&b, &w) } else { sichere(&b, &w) }));
        z.add_suffix(&k);
    }
    datei.add(&z);
    s.add(&datei);
    let f = fenster.downgrade();
    folge_befehlen(b, &s, move |b| {
        let mut v: Vec<(&str, adw::PreferencesGroup)> = Vec::new();
        let Some(f) = f.upgrade() else { return Vec::new() };
        for x in belegung::mit(Belegung::befehle) {
            if v.last().is_none_or(|g| g.0 != x.bereich) {
                v.push((x.bereich, adw::PreferencesGroup::builder().title(x.bereich).build()));
            }
            if let Some((_, g)) = v.last() {
                g.add(&tastenzeile(b, x, &f));
            }
        }
        v.into_iter().map(|g| g.1).collect()
    });
    s
}

/// Gruppen am Ende der Seite, die neu entstehen, wenn Befehle dazukommen oder wegfallen
fn folge_befehlen(b: &Blatt, s: &adw::PreferencesPage, baue: impl Fn(&Blatt) -> Vec<adw::PreferencesGroup> + 'static) {
    let namen = || belegung::mit(|b| b.befehle().into_iter().map(|x| (x.id, x.name)).collect::<Vec<_>>());
    let erste = baue(b);
    erste.iter().for_each(|g| s.add(g));
    let stand = Rc::new((RefCell::new(namen()), RefCell::new(erste)));
    let (s, baue, b2) = (s.downgrade(), Rc::new(baue), b.clone());
    b.folge(move || {
        let neu = namen();
        if *stand.0.borrow() == neu {
            return;
        }
        stand.0.replace(neu);
        // Nicht mitten im Auffrischen: Neue Zeilen melden sich dort selbst an
        let (s, baue, b, stand) = (s.clone(), baue.clone(), b2.clone(), stand.clone());
        glib::idle_add_local_once(move || {
            let Some(s) = s.upgrade() else { return };
            stand.1.take().iter().for_each(|g| s.remove(g));
            let neu = baue(&b);
            neu.iter().for_each(|g| s.add(g));
            stand.1.replace(neu);
        });
    });
}

fn tastenzeile(b: &Blatt, x: Befehl, fenster: &adw::ApplicationWindow) -> adw::ActionRow {
    let z = adw::ActionRow::builder().title(glib::markup_escape_text(&x.name)).activatable(true).build();
    let text = gtk::Label::builder().css_classes(["dim-label"]).wrap(true).xalign(1.0).max_width_chars(30).build();
    let weg = knopf("edit-undo-symbolic", "Zurück zur Vorgabe");
    z.add_suffix(&weg);
    z.add_suffix(&text);
    let (t, w, zz, id) = (text.downgrade(), weg.downgrade(), z.downgrade(), x.clone());
    b.folge(move || {
        let (Some(t), Some(w), Some(zz)) = (t.upgrade(), w.upgrade(), zz.upgrade()) else { return };
        let (tasten, anders) = belegung::mit(|b| (b.tasten(&id), b.geaendert(&id)));
        let namen: Vec<String> = tasten.iter().map(|t| belegung::beschriftung(t)).collect();
        t.set_label(&if namen.is_empty() { "–".into() } else { namen.join("  ·  ") });
        w.set_visible(anders);
        // Was auf dem Platz liegt, ist hier die eigentliche Auskunft
        if let Some(p) = belegung::mit(|b| b.plaetze.get(&id.id).map(|p| platztext(b, p))) {
            zz.set_subtitle(&glib::markup_escape_text(&p));
        }
    });
    let (bb, xx) = (b.clone(), x.clone());
    weg.connect_clicked(move |_| {
        // Die Vorgabe kann inzwischen einem anderen Befehl gehören; dort nichts wegnehmen
        let (frei, belegt): (Vec<String>, Vec<String>) = xx.vorgabe.iter().cloned().partition(|t| belegung::mit(|b| b.inhaber(t, &xx.id).is_none()));
        bb.aendere(|b| b.setze_tasten(&xx, frei));
        if let Some(t) = belegt.first()
            && let Some(i) = belegung::mit(|b| b.inhaber(t, &xx.id))
        {
            bb.sage(&format!("„{}“ bleibt bei „{}“", belegung::beschriftung(t), i.name));
        }
    });
    let (b, f) = (b.clone(), fenster.downgrade());
    z.connect_activated(move |_| {
        if let Some(f) = f.upgrade() {
            frage_taste(&b, &x, &f);
        }
    });
    z
}

fn platztext(b: &Belegung, p: &belegung::Platz) -> String {
    let ct = p.ct.as_ref().and_then(|id| b.ct.iter().find(|f| f.id == *id)).map(|f| format!("CT {}", f.name));
    let pet = p.pet.map(|f| bereich(&f));
    let t: Vec<String> = ct.into_iter().chain(pet).collect();
    if t.is_empty() { "Noch kein Fenster, siehe Seite „Fenster“".into() } else { t.join("  ·  ") }
}

fn bereich(f: &Fenster) -> String {
    format!("SUV {} bis {}", zahl(f.unten()), zahl(f.oben()))
}

/// Taste aus dem Ereignis, wie GTK sie beim Vergleichen braucht; None bei Strg, Umschalt und Ähnlichem allein
fn gedrueckt(e: &gdk::KeyEvent) -> Option<belegung::Taste> {
    use gdk::ModifierType as M;
    if e.is_modifier() {
        return None;
    }
    let k = e.keyval();
    let mut m = e.modifier_state() & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK | M::SUPER_MASK);
    // Umschalt steckt bei „!“ schon im Zeichen, bei Buchstaben nicht
    if e.consumed_modifiers().contains(M::SHIFT_MASK) && k.to_lower() == k.to_upper() {
        m.remove(M::SHIFT_MASK);
    }
    Some((k.to_lower(), m))
}

fn frage_taste(b: &Blatt, x: &Befehl, fenster: &adw::ApplicationWindow) {
    let (Some(eltern), Some(app)) = (b.dialog.upgrade(), fenster.application()) else { return };
    let kasten = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(12).margin_bottom(24).margin_start(24).margin_end(24).build();
    let aufruf = gtk::Label::builder().label("Neue Taste drücken").css_classes(["title-2"]).wrap(true).justify(gtk::Justification::Center).build();
    let meldung = gtk::Label::builder().label("Auch mit Strg, Umschalt oder Alt. Escape schließt.").css_classes(["dim-label"]).wrap(true).justify(gtk::Justification::Center).build();
    let nehmen = gtk::Button::builder().label("Trotzdem nehmen").halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).visible(false).focusable(false).build();
    let liste = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    for w in [aufruf.upcast_ref::<gtk::Widget>(), meldung.upcast_ref(), nehmen.upcast_ref(), liste.upcast_ref()] {
        kasten.append(w);
    }
    let blatt = adw::ToolbarView::builder().content(&kasten).build();
    blatt.add_top_bar(&adw::HeaderBar::new());
    let d = adw::Dialog::builder().title(&x.name).content_width(420).child(&blatt).build();

    let (l, xx, bb) = (liste.downgrade(), x.clone(), b.clone());
    let zeige: Rc<dyn Fn()> = Rc::new(move || {
        let Some(l) = l.upgrade() else { return };
        l.remove_all();
        let tasten = belegung::mit(|b| b.tasten(&xx));
        l.set_visible(!tasten.is_empty());
        for t in tasten {
            let z = adw::ActionRow::builder().title(glib::markup_escape_text(&belegung::beschriftung(&t))).build();
            let k = knopf("user-trash-symbolic", "Taste entfernen");
            k.set_focusable(false);
            let (bb, xx, ll, zz) = (bb.clone(), xx.clone(), l.downgrade(), z.downgrade());
            k.connect_clicked(move |_| {
                let rest = belegung::mit(|b| b.tasten(&xx)).into_iter().filter(|a| *a != t).collect();
                bb.aendere(|b| b.setze_tasten(&xx, rest));
                if let (Some(l), Some(z)) = (ll.upgrade(), zz.upgrade()) {
                    l.remove(&z);
                    l.set_visible(l.first_child().is_some());
                }
            });
            z.add_suffix(&k);
            l.append(&z);
        }
    });
    zeige();

    // Sonst löste die gedrückte Taste ihren alten Befehl aus
    belegung::ruhe(&app, true);
    let offen = Rc::new(RefCell::new(None::<String>));
    let nimm = {
        let (b, x, d) = (b.clone(), x.clone(), d.downgrade());
        move |t: &str| {
            b.aendere(|b| b.vergib(&x, t));
            if let Some(d) = d.upgrade() {
                d.close();
            }
        }
    };
    let tasten = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    let (n, m, o, xx, auf) = (nimm.clone(), meldung.downgrade(), offen.clone(), x.clone(), aufruf.downgrade());
    let nk = nehmen.downgrade();
    tasten.connect_key_pressed(move |c, key, _, _| {
        if key == gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        let Some(t) = c.current_event().and_then(|e| e.downcast::<gdk::KeyEvent>().ok()).and_then(|e| gedrueckt(&e)) else { return glib::Propagation::Stop };
        let (Some(m), Some(nk), Some(auf)) = (m.upgrade(), nk.upgrade(), auf.upgrade()) else { return glib::Propagation::Stop };
        let name = gtk::accelerator_name(t.0, t.1).to_string();
        auf.set_label(&belegung::beschriftung(&name));
        nk.set_visible(false);
        o.replace(None);
        if let Err(grund) = belegung::erlaubt(t, &xx.id) {
            m.set_label(grund);
        } else if let Some(i) = belegung::mit(|b| b.inhaber(&name, &xx.id)) {
            m.set_label(&format!("Gehört schon zu „{}“ ({}).", i.name, i.bereich));
            o.replace(Some(name));
            nk.set_visible(true);
        } else if belegung::mit(|b| b.tasten(&xx)).iter().any(|a| belegung::lies(a) == Some(t)) {
            m.set_label("Diese Taste gilt hier schon.");
        } else {
            n(&name);
        }
        glib::Propagation::Stop
    });
    d.add_controller(tasten);
    nehmen.connect_clicked(move |_| {
        if let Some(t) = offen.take() {
            nimm(&t);
        }
    });
    d.connect_closed(move |_| belegung::ruhe(&app, false));
    d.present(Some(&eltern));
}

fn filter() -> gio::ListStore {
    let f = gtk::FileFilter::new();
    f.set_name(Some("Einstellungen von Temnora"));
    f.add_pattern("*.ini");
    let l = gio::ListStore::new::<gtk::FileFilter>();
    l.append(&f);
    l
}

fn sichere(b: &Blatt, w: &adw::ApplicationWindow) {
    let f = gtk::FileDialog::builder().title("Einstellungen sichern").initial_name("temnora-belegung.ini").filters(&filter()).build();
    let (b, w) = (b.clone(), w.clone());
    glib::spawn_future_local(async move {
        let Ok(ziel) = f.save_future(Some(&w)).await else { return };
        let r = ziel.replace_contents_future(belegung::mit(Belegung::text).into_bytes(), None, false, gio::FileCreateFlags::NONE).await;
        b.sage(&r.map_or_else(|(_, e)| format!("Nicht gesichert: {e}"), |_| "Einstellungen gesichert".into()));
    });
}

fn lade(b: &Blatt, w: &adw::ApplicationWindow) {
    let f = gtk::FileDialog::builder().title("Einstellungen laden").filters(&filter()).build();
    let (b, w) = (b.clone(), w.clone());
    glib::spawn_future_local(async move {
        let Ok(quelle) = f.open_future(Some(&w)).await else { return };
        let text = quelle.load_contents_future().await.ok().and_then(|x| String::from_utf8(x.0.to_vec()).ok());
        match text.and_then(|t| Belegung::aus_text(&t)) {
            Some(neu) => {
                b.aendere(|x| *x = neu);
                b.sage("Einstellungen geladen");
            }
            None => b.sage("Diese Datei enthält keine Einstellungen von Temnora"),
        }
    });
}

// ---------------------------------------------------------------- Maus

fn mausseite(b: &Blatt) -> adw::PreferencesPage {
    let s = seite("Maus", "maus", "input-mouse-symbolic");
    let namen = Zug::ALLE.map(|z| z.1);
    for (t, (_, titel, _)) in MAUSTASTEN.iter().enumerate() {
        let g = adw::PreferencesGroup::builder().title(format!("{titel} halten und ziehen")).build();
        if t == 0 {
            g.set_description(Some("Ein einfacher Linksklick setzt weiter den Punkt oder öffnet die angeklickte Beschriftung."));
            g.set_header_suffix(Some(&zuruecksetzen(b, "Maus", Belegung::setze_maus_zurueck)));
        }
        for (d, (_, titel)) in DAZU.iter().enumerate() {
            let ist = move || belegung::mit(|b| Zug::ALLE.iter().position(|z| z.2 == b.ziehen(t, d))).unwrap_or(0);
            g.add(&b.auswahl(titel, &namen, false, ist, move |b, i| b.aendere(|b| b.setze_ziehen(t, d, Zug::ALLE[i].2))));
        }
        s.add(&g);
    }
    let g = adw::PreferencesGroup::builder().title("Mausrad").build();
    for (d, (_, titel)) in DAZU.iter().enumerate() {
        let ist = move || belegung::mit(|b| Rad::ALLE.iter().position(|r| r.2 == b.rad(d))).unwrap_or(0);
        g.add(&b.auswahl(titel, &Rad::ALLE.map(|r| r.1), false, ist, move |b, i| b.aendere(|b| b.setze_rad(d, Rad::ALLE[i].2))));
    }
    s.add(&g);
    folge_befehlen(b, &s, |b| vec![klickgruppe(b)]);
    s
}

fn klickgruppe(b: &Blatt) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title("Klicken").description("Jeder Befehl der Seite „Tasten“ ist möglich.").build();
    let befehle = Rc::new(belegung::mit(Belegung::befehle));
    let namen: Vec<String> = std::iter::once("Nichts".to_string()).chain(befehle.iter().map(|x| format!("{} ({})", x.name, x.bereich))).collect();
    let namen: Vec<&str> = namen.iter().map(String::as_str).collect();
    for (id, titel) in KLICKS {
        let (l, m) = (befehle.clone(), befehle.clone());
        let ist = move || belegung::mit(|b| l.iter().position(|x| x.id == b.klick(id))).map_or(0, |i| i + 1);
        let z = b.auswahl(titel, &namen, true, ist, move |b, i| b.aendere(|b| b.setze_klick(id, if i == 0 { "" } else { &m[i - 1].id })));
        g.add(&z);
    }
    g
}

// ---------------------------------------------------------------- Fenster

fn fensterseite(b: &Blatt) -> adw::PreferencesPage {
    let s = seite("Fenster", "fenster", "temnora-fenstern-symbolic");
    let g = adw::PreferencesGroup::builder().title("Standardfenster auf Tasten").description("Je Taste ein Fenster für das CT und eins für das PET. Es gilt, was gerade zu sehen ist, in der Fusion das PET.").build();
    g.set_header_suffix(Some(&zuruecksetzen(b, "Alle Fenster", Belegung::setze_fenster_zurueck)));
    for (i, (id, _)) in PLAETZE.iter().enumerate() {
        g.add(&platzzeile(b, i, id));
    }
    s.add(&g);

    let ct = adw::PreferencesGroup::builder().title("CT-Fenster").description("Mitte und Breite in HU. „Weichteil“, „Lunge“ und „Knochen“ sind auch die Startfenster der Felder.").build();
    let neu = knopf("list-add-symbolic", "Neues CT-Fenster");
    ct.set_header_suffix(Some(&neu));
    let bb = b.clone();
    neu.connect_clicked(move |_| {
        // Nie eine Kennung zweimal vergeben, sonst träfen alte Tasten das neue Fenster
        let id = belegung::mit(|b| (1..).map(|n| format!("eigen-{n}")).find(|n| b.ct.iter().all(|f| f.id != *n))).unwrap_or_default();
        frage_ct(&bb, CtFenster { id, name: String::new(), fenster: Fenster { mitte: 40.0, breite: 400.0 } }, true);
    });
    reihen(b, &ct, |b| belegung::mit(|x| x.ct.clone()).into_iter().map(|f| {
        let z = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&f.name))
            .subtitle(format!("Mitte {}, Breite {}, also {} bis {} HU", zahl(f.fenster.mitte), zahl(f.fenster.breite), zahl(f.fenster.unten()), zahl(f.fenster.oben())))
            .activatable(true)
            .build();
        z.add_suffix(&gtk::Image::from_icon_name("document-edit-symbolic"));
        let b = b.clone();
        z.connect_activated(move |_| frage_ct(&b, f.clone(), false));
        z
    }).collect());
    s.add(&ct);

    let g = adw::PreferencesGroup::builder().title("Beim Öffnen").description("Gilt für Serien, die danach geöffnet werden.").build();
    let z = adw::ActionRow::builder().title("PET-Bereich").activatable(true).build();
    z.add_suffix(&gtk::Image::from_icon_name("document-edit-symbolic"));
    let s2 = z.downgrade();
    b.folge(move || s2.upgrade().into_iter().for_each(|z| z.set_subtitle(&belegung::mit(|b| bereich(&b.start.pet)))));
    let bb = b.clone();
    z.connect_activated(move |_| frage_pet(&bb, "PET-Bereich beim Öffnen", belegung::mit(|b| b.start.pet), |b, f| b.start.pet = f));
    g.add(&z);
    type Feld = fn(&mut belegung::Start) -> &mut Farbe;
    let felder: [(&str, Feld); 3] = [("Farbe des PET", |s| &mut s.farbe_pet), ("Farbe der Szintigrafie und SPECT", |s| &mut s.farbe_spect), ("Farbe der Überlagerung in der Fusion", |s| &mut s.farbe_fusion)];
    for (titel, feld) in felder {
        let ist = move || belegung::mit(|b| Farbe::ALLE.iter().position(|f| f.2 == *feld(&mut b.start.clone()))).unwrap_or(0);
        g.add(&b.auswahl(titel, &Farbe::ALLE.map(|f| f.1), false, ist, move |b, i| b.aendere(|b| *feld(&mut b.start) = Farbe::ALLE[i].2)));
    }
    let namen: Vec<&str> = std::iter::once("Noch keine gewählt").chain(Farbe::ALLE.map(|f| f.1)).collect();
    let ist = || belegung::mit(|b| b.start.farbe_herz).and_then(|x| Farbe::ALLE.iter().position(|f| f.2 == x)).map_or(0, |i| i + 1);
    let z = b.auswahl("Farbe von Herzaufnahmen", &namen, false, ist, |b, i| b.aendere(|b| b.start.farbe_herz = i.checked_sub(1).map(|i| Farbe::ALLE[i].2)));
    z.set_subtitle("Folgt der letzten Wahl im Bild. Nur wenn die Datei als Körperteil das Herz nennt");
    g.add(&z);
    let dicken = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 10.0];
    let namen: Vec<String> = dicken.iter().map(|d| if *d == 0.0 { "Dünn".into() } else { format!("{d} mm") }).collect();
    let ist = move || belegung::mit(|b| dicken.iter().position(|d| *d == b.start.mpr_dicke)).unwrap_or(3);
    let z = b.auswahl("Schichtdicke der drei Ebenen beim CT", &namen.iter().map(String::as_str).collect::<Vec<_>>(), false, ist, move |b, i| b.aendere(|b| b.start.mpr_dicke = dicken[i]));
    z.set_subtitle("Geblättert wird in halber Dicke, nie feiner als aufgenommen");
    g.add(&z);
    let namen = belegung::FILM.map(|f| format!("{f} Bilder je Sekunde"));
    let ist = || belegung::mit(|b| belegung::FILM.iter().position(|f| *f == b.start.film)).unwrap_or(4);
    g.add(&b.auswahl("Tempo des Films", &namen.each_ref().map(|n| n.as_str()), false, ist, |b, i| b.aendere(|b| b.start.film = belegung::FILM[i])));
    let stufen: Vec<String> = (0..=10).map(|i| format!("{} %", i * 10)).collect();
    let namen: Vec<&str> = stufen.iter().map(String::as_str).collect();
    g.add(&b.auswahl("Deckkraft der Überlagerung", &namen, false, || belegung::mit(|b| (b.start.deckkraft * 10.0).round() as usize), |b, i| b.aendere(|b| b.start.deckkraft = i as f64 / 10.0)));
    s.add(&g);

    let pet = adw::PreferencesGroup::builder().title("PET-Bereiche").description("Stehen im Menü „Fenster“ und an der SUV-Skala zur Wahl.").build();
    let neu = knopf("list-add-symbolic", "Neuer PET-Bereich");
    pet.set_header_suffix(Some(&neu));
    let bb = b.clone();
    neu.connect_clicked(move |_| {
        frage_pet(&bb, "Neuer PET-Bereich", Fenster::bis(10.0), |b, f| {
            if !b.pet.contains(&f) {
                b.pet.push(f);
                b.pet.sort_by(|a, b| (a.oben(), a.unten()).partial_cmp(&(b.oben(), b.unten())).unwrap_or(std::cmp::Ordering::Equal));
            }
        })
    });
    reihen(b, &pet, |b| belegung::mit(|x| x.pet.clone()).into_iter().map(|f| {
        let z = adw::ActionRow::builder().title(bereich(&f)).build();
        let k = knopf("user-trash-symbolic", "Bereich entfernen");
        let b = b.clone();
        k.set_sensitive(belegung::mit(|x| x.pet.len() > 1));
        k.connect_clicked(move |_| b.aendere(|x| x.pet.retain(|y| *y != f)));
        z.add_suffix(&k);
        z
    }).collect());
    s.add(&pet);
    s
}

/// Gruppe, deren Zeilen sich mit den Einstellungen ändern
fn reihen(b: &Blatt, g: &adw::PreferencesGroup, baue: impl Fn(&Blatt) -> Vec<adw::ActionRow> + 'static) {
    let (g, alt) = (g.downgrade(), RefCell::new(Vec::<adw::ActionRow>::new()));
    // Ohne die Liste der Zeilen, sonst hielte sie sich selbst am Leben
    let b2 = b.clone();
    b.folge(move || {
        let Some(g) = g.upgrade() else { return };
        for z in alt.take() {
            g.remove(&z);
        }
        let neu = baue(&b2);
        neu.iter().for_each(|z| g.add(z));
        alt.replace(neu);
    });
}

fn platzzeile(b: &Blatt, i: usize, id: &'static str) -> adw::ActionRow {
    let z = adw::ActionRow::builder().build();
    let (ct, pet) = (gtk::DropDown::builder().valign(gtk::Align::Center).tooltip_text("Fenster für das CT").build(), gtk::DropDown::builder().valign(gtk::Align::Center).tooltip_text("Bereich für das PET").build());
    z.add_suffix(&ct);
    z.add_suffix(&pet);
    // Ein eigener Bereich bleibt wählbar, auch wenn er nicht mehr in der Liste steht
    let bereiche = move || {
        belegung::mit(|b| {
            let mut v = b.pet.clone();
            v.extend(b.plaetze.get(id).and_then(|p| p.pet).filter(|f| !v.contains(f)));
            v
        })
    };
    let (zz, c, p) = (z.downgrade(), ct.downgrade(), pet.downgrade());
    b.still.set(true);
    b.folge(move || {
        let (Some(z), Some(c), Some(p)) = (zz.upgrade(), c.upgrade(), p.upgrade()) else { return };
        let taste = belegung::taste_von(id);
        z.set_title(&taste.map_or_else(|| format!("Standardfenster {}", i + 1), |t| format!("Taste {t}")));
        let (fenster, platz) = belegung::mit(|b| (b.ct.clone(), b.plaetze.get(id).cloned().unwrap_or_default()));
        let namen: Vec<&str> = std::iter::once("CT –").chain(fenster.iter().map(|f| f.name.as_str())).collect();
        c.set_model(Some(&gtk::StringList::new(&namen)));
        c.set_selected(platz.ct.and_then(|x| fenster.iter().position(|f| f.id == x)).map_or(0, |i| i as u32 + 1));
        let alle = bereiche();
        let namen: Vec<String> = std::iter::once("PET –".to_string()).chain(alle.iter().map(bereich)).collect();
        p.set_model(Some(&gtk::StringList::new(&namen.iter().map(String::as_str).collect::<Vec<_>>())));
        p.set_selected(platz.pet.and_then(|x| alle.iter().position(|f| *f == x)).map_or(0, |i| i as u32 + 1));
    });
    b.still.set(false);
    let bb = b.clone();
    ct.connect_selected_notify(move |c| {
        if !bb.still.get() {
            let neu = (c.selected() as usize).checked_sub(1).and_then(|i| belegung::mit(|b| b.ct.get(i).map(|f| f.id.clone())));
            spaeter(&bb, move |b| b.plaetze.entry(id.into()).or_default().ct = neu);
        }
    });
    let bb = b.clone();
    pet.connect_selected_notify(move |p| {
        if !bb.still.get() {
            let neu = (p.selected() as usize).checked_sub(1).and_then(|i| bereiche().get(i).copied());
            spaeter(&bb, move |b| b.plaetze.entry(id.into()).or_default().pet = neu);
        }
    });
    z
}

/// Nach dem laufenden Ereignis, denn die Änderung tauscht die Liste der Auswahl aus
fn spaeter(b: &Blatt, f: impl FnOnce(&mut Belegung) + 'static) {
    let b = b.clone();
    glib::idle_add_local_once(move || b.aendere(f));
}

fn frage_ct(b: &Blatt, f: CtFenster, neu: bool) {
    let Some(eltern) = b.dialog.upgrade() else { return };
    let name = gtk::Entry::builder().text(&f.name).placeholder_text("Name").activates_default(true).max_length(40).build();
    let z = crate::zahlen::Zeichen::system();
    let feld = |w: f64| gtk::Entry::builder().text(z.text(w, 3)).width_chars(7).max_width_chars(9).hexpand(true).activates_default(true).input_purpose(gtk::InputPurpose::Number).build();
    let (mitte, breite) = (feld(f.fenster.mitte), feld(f.fenster.breite));
    let reihe = gtk::Box::builder().spacing(6).build();
    for w in [gtk::Label::new(Some("Mitte")).upcast_ref::<gtk::Widget>(), mitte.upcast_ref(), gtk::Label::new(Some("Breite")).upcast_ref(), breite.upcast_ref()] {
        reihe.append(w);
    }
    let kasten = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
    kasten.append(&name);
    kasten.append(&reihe);
    let d = adw::AlertDialog::builder().heading(if neu { "Neues CT-Fenster" } else { "CT-Fenster ändern" }).body("Mitte und Breite in HU").extra_child(&kasten).default_response("ja").close_response("nein").build();
    d.add_responses(&[("nein", "Abbrechen")]);
    let werk = CT_FENSTER.iter().find(|x| x.0 == f.id);
    match werk {
        Some(_) => d.add_response("werk", "Vorgabe"),
        None if !neu => {
            d.add_response("weg", "Löschen");
            d.set_response_appearance("weg", adw::ResponseAppearance::Destructive);
        }
        None => {}
    }
    d.add_response("ja", "Übernehmen");
    d.set_response_appearance("ja", adw::ResponseAppearance::Suggested);
    let lies = {
        let (n, m, b) = (name.downgrade(), mitte.downgrade(), breite.downgrade());
        move || {
            let (n, m, b) = (n.upgrade()?, m.upgrade()?, b.upgrade()?);
            let (m, b) = (crate::grenzen::zahl_mit_vorzeichen(&m.text(), &z)?, crate::grenzen::zahl_mit_vorzeichen(&b.text(), &z)?);
            let name = n.text().trim().to_string();
            belegung::gueltig(m - b / 2.0, m + b / 2.0).filter(|_| !name.is_empty())?;
            Some((name, Fenster { mitte: m, breite: b }))
        }
    };
    d.set_response_enabled("ja", lies().is_some());
    for e in [&name, &mitte, &breite] {
        let (d, lies) = (d.downgrade(), lies.clone());
        e.connect_changed(move |_| d.upgrade().into_iter().for_each(|d| d.set_response_enabled("ja", lies().is_some())));
    }
    let b = b.clone();
    d.connect_response(None, move |_, antwort| {
        let id = f.id.clone();
        let setze = |name: String, fenster: Fenster| {
            b.aendere(|b| match b.ct.iter_mut().find(|x| x.id == id) {
                Some(x) => (x.name, x.fenster) = (name, fenster),
                None => b.ct.push(CtFenster { id: id.clone(), name, fenster }),
            })
        };
        match antwort {
            "ja" => lies().into_iter().for_each(|(n, f)| setze(n, f)),
            "werk" => werk.into_iter().for_each(|w| setze(w.1.into(), Fenster { mitte: w.2, breite: w.3 })),
            "weg" => b.aendere(|b| b.loesche_ct(&id)),
            _ => {}
        }
    });
    d.present(Some(&eltern));
}

fn frage_pet(b: &Blatt, titel: &str, ist: Fenster, setze: fn(&mut Belegung, Fenster)) {
    let Some(eltern) = b.dialog.upgrade() else { return };
    let g = Grenzen::neu(Some(ist), false);
    let d = adw::AlertDialog::builder().heading(titel).body("Untere und obere Grenze in SUV").extra_child(&g.kasten).default_response("ja").close_response("nein").build();
    d.add_responses(&[("nein", "Abbrechen"), ("ja", "Übernehmen")]);
    d.set_response_appearance("ja", adw::ResponseAppearance::Suggested);
    let s = d.downgrade();
    g.bei_aenderung(move |gut| s.upgrade().into_iter().for_each(|d| d.set_response_enabled("ja", gut)));
    let b = b.clone();
    d.connect_response(Some("ja"), move |_, _| {
        if let Some(f) = g.fenster() {
            b.aendere(|b| setze(b, f));
        }
    });
    d.present(Some(&eltern));
}

// ---------------------------------------------------------------- Anordnungen

fn anordnungsseite(b: &Blatt) -> adw::PreferencesPage {
    let s = seite("Anordnungen", "anordnungen", "view-grid-symbolic");
    let g = adw::PreferencesGroup::builder().title("Eigene Anordnungen").description("Felder frei zusammenstellen. Sie stehen im Menü „Mehrere Felder“, eine Taste bekommen sie auf der Seite „Tasten“.").build();
    let neu = knopf("list-add-symbolic", "Neue Anordnung");
    g.set_header_suffix(Some(&neu));
    let bb = b.clone();
    neu.connect_clicked(move |_| {
        let id = belegung::mit(|b| (1..).map(|n| format!("eigen-{n}")).find(|n| b.eigene.iter().all(|f| f.id != *n))).unwrap_or_default();
        let raster = RASTER.iter().position(|r| r.id == "2x2").unwrap_or(0);
        let felder = [Rolle::Weichteil, Rolle::Pet, Rolle::Fusion, Rolle::Mip].map(|r| (r, Ebene::Axial)).to_vec();
        frage_anordnung(&bb, Eigene { id, name: String::new(), raster, felder }, true);
    });
    reihen(b, &g, |b| {
        let eigene = belegung::mit(|b| b.eigene.clone());
        if eigene.is_empty() {
            return vec![adw::ActionRow::builder().title("Noch keine").css_classes(["dim-label"]).build()];
        }
        eigene.into_iter().map(|e| {
            let felder: Vec<String> = e.felder.iter().map(|(r, w)| if *w == Ebene::Axial || *r == Rolle::Mip { r.name().into() } else { format!("{} {}", r.name(), ebenenname(*w).to_lowercase()) }).collect();
            let z = adw::ActionRow::builder().title(glib::markup_escape_text(&e.name)).subtitle(felder.join(" | ")).activatable(true).build();
            z.add_suffix(&gtk::Image::from_icon_name("document-edit-symbolic"));
            let b = b.clone();
            z.connect_activated(move |_| frage_anordnung(&b, e.clone(), false));
            z
        }).collect()
    });
    s.add(&g);
    folge_befehlen(b, &s, |b| {
        let g = adw::PreferencesGroup::builder().title("Beim Öffnen einer Untersuchung").description("Ist schon eine Anordnung zu sehen, bleibt sie.").build();
        let alle = Rc::new(belegung::mit(Belegung::anordnungen));
        let namen: Vec<&str> = std::iter::once("Einzelbild").chain(alle.iter().map(|a| a.name.as_str())).collect();
        type Feld = fn(&mut Belegung) -> &mut String;
        let wahl: [(&str, Feld); 2] = [("PET/CT", |b| &mut b.beginn_petct), ("Nur CT", |b| &mut b.beginn_ct)];
        for (titel, feld) in wahl {
            let (l, m) = (alle.clone(), alle.clone());
            let ist = move || belegung::mit(|b| l.iter().position(|a| a.id == *feld(&mut b.clone()))).map_or(0, |i| i + 1);
            g.add(&b.auswahl(titel, &namen, false, ist, move |b, i| b.aendere(|b| *feld(b) = if i == 0 { String::new() } else { m[i - 1].id.clone() })));
        }
        vec![g]
    });
    s
}

fn ebenenname(e: Ebene) -> &'static str {
    EBENEN.iter().find(|x| x.2 == e).map_or("", |x| x.1)
}

fn frage_anordnung(b: &Blatt, e: Eigene, neu: bool) {
    let Some(eltern) = b.dialog.upgrade() else { return };
    let name = adw::EntryRow::builder().title("Name").text(&e.name).activates_default(true).build();
    let raster = adw::ComboRow::builder().title("Aufteilung").model(&gtk::StringList::new(&RASTER.each_ref().map(|r| r.name))).selected(e.raster as u32).build();
    let liste = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    liste.append(&name);
    liste.append(&raster);
    let meiste = RASTER.iter().map(|r| r.plaetze.len()).max().unwrap_or(1);
    let zeilen: Vec<(adw::ActionRow, gtk::DropDown, gtk::DropDown)> = (0..meiste)
        .map(|i| {
            let (rolle, ebene) = e.felder.get(i).copied().unwrap_or((Rolle::Weichteil, Ebene::Axial));
            let r = gtk::DropDown::from_strings(&Rolle::ALLE.map(|x| x.1.name()));
            r.set_selected(Rolle::ALLE.iter().position(|x| x.1 == rolle).unwrap_or(0) as u32);
            let w = gtk::DropDown::from_strings(&EBENEN.map(|x| x.1));
            w.set_selected(EBENEN.iter().position(|x| x.2 == ebene).unwrap_or(0) as u32);
            let z = adw::ActionRow::builder().title(format!("Feld {}", i + 1)).visible(i < e.felder.len()).build();
            for d in [&r, &w] {
                d.set_valign(gtk::Align::Center);
                z.add_suffix(d);
            }
            // Die MIP dreht sich um die Körperachse, eine Ebene hat sie nicht
            w.set_sensitive(rolle != Rolle::Mip);
            let ww = w.downgrade();
            r.connect_selected_notify(move |r| ww.upgrade().into_iter().for_each(|w| w.set_sensitive(Rolle::ALLE[r.selected() as usize].1 != Rolle::Mip)));
            liste.append(&z);
            (z, r, w)
        })
        .collect();
    let d = adw::AlertDialog::builder().heading(if neu { "Neue Anordnung" } else { "Anordnung ändern" }).extra_child(&liste).default_response("ja").close_response("nein").build();
    d.add_responses(&[("nein", "Abbrechen")]);
    if !neu {
        d.add_response("weg", "Löschen");
        d.set_response_appearance("weg", adw::ResponseAppearance::Destructive);
    }
    d.add_response("ja", "Übernehmen");
    d.set_response_appearance("ja", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("ja", !e.name.is_empty());
    let s = d.downgrade();
    name.connect_changed(move |n| s.upgrade().into_iter().for_each(|d| d.set_response_enabled("ja", !n.text().trim().is_empty())));
    let sichtbar: Vec<_> = zeilen.iter().map(|z| z.0.downgrade()).collect();
    raster.connect_selected_notify(move |r| {
        let n = RASTER[r.selected() as usize].plaetze.len();
        sichtbar.iter().enumerate().for_each(|(i, z)| z.upgrade().into_iter().for_each(|z| z.set_visible(i < n)));
    });
    let b = b.clone();
    d.connect_response(None, move |_, antwort| match antwort {
        "ja" => {
            let raster = raster.selected() as usize;
            let felder = zeilen.iter().take(RASTER[raster].plaetze.len()).map(|(_, r, w)| (Rolle::ALLE[r.selected() as usize].1, EBENEN[w.selected() as usize].2)).collect();
            let neu = Eigene { id: e.id.clone(), name: name.text().trim().into(), raster, felder };
            b.aendere(|b| match b.eigene.iter_mut().find(|x| x.id == neu.id) {
                Some(x) => *x = neu,
                None => b.eigene.push(neu),
            });
        }
        "weg" => b.aendere(|b| b.loesche_anordnung(&e.id)),
        _ => {}
    });
    d.present(Some(&eltern));
}
