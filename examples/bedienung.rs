//! Bedienungstest mit echten Maus- und Tastaturereignissen: `bedienung ORDNER [BILDER]`.
//! Nur in einer isolierten Sitzung (`mutter --headless`), siehe docs/PLAN.md: Er steuert den Mauszeiger über Mutter.
//! ORDNER enthält die Testbilder aus `testdaten`; nach BILDER kommen Bildschirmfotos.
use adw::prelude::*;
use gtk::glib::translate::IntoGlib;
use gtk::{gdk, gio, glib};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tomela::ansicht::Zustand;
use tomela::gegenstelle::{Verhalten, starte};
use tomela::hauptfenster::Hauptfenster;

const LINKS: i32 = 0x110;
const RECHTS: i32 = 0x111;
const MITTE: i32 = 0x112;

struct Eingabe {
    bus: gio::DBusConnection,
    sitzung: String,
}

async fn warte(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

impl Eingabe {
    fn neu() -> Self {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).expect("Sitzungsbus");
        let name = "org.gnome.Mutter.RemoteDesktop";
        let r = bus
            .call_sync(Some(name), "/org/gnome/Mutter/RemoteDesktop", name, "CreateSession", None, None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
            .expect("Mutter-Fernsteuerung");
        let sitzung = r.child_value(0).str().expect("Pfad").to_string();
        let e = Eingabe { bus, sitzung };
        e.rufe("Start", None);
        e
    }

    fn rufe(&self, was: &str, p: Option<glib::Variant>) {
        self.bus
            .call_sync(Some("org.gnome.Mutter.RemoteDesktop"), &self.sitzung, "org.gnome.Mutter.RemoteDesktop.Session", was, p.as_ref(), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
            .unwrap_or_else(|e| panic!("{was}: {e}"));
    }

    async fn bewege(&self, dx: f64, dy: f64) {
        self.rufe("NotifyPointerMotionRelative", Some((dx, dy).to_variant()));
        warte(25).await;
    }

    /// Fenster ist im Vollbild, also sind Fenster- und Bildschirmkoordinaten gleich
    async fn zeige_auf(&self, x: f64, y: f64) {
        self.bewege(-10000.0, -10000.0).await;
        self.bewege(x, y).await;
    }

    async fn knopf(&self, k: i32, an: bool) {
        self.rufe("NotifyPointerButton", Some((k, an).to_variant()));
        warte(40).await;
    }

    async fn klick(&self, x: f64, y: f64) {
        self.zeige_auf(x, y).await;
        self.knopf(LINKS, true).await;
        self.knopf(LINKS, false).await;
        warte(250).await;
    }

    async fn ziehe(&self, k: i32, von: (f64, f64), um: (f64, f64)) {
        self.zeige_auf(von.0, von.1).await;
        self.knopf(k, true).await;
        for _ in 0..10 {
            self.bewege(um.0 / 10.0, um.1 / 10.0).await;
        }
        self.knopf(k, false).await;
        warte(200).await;
    }

    async fn rad(&self, schritte: i32) {
        for _ in 0..schritte.abs() {
            self.rufe("NotifyPointerAxisDiscrete", Some((0u32, schritte.signum()).to_variant()));
            warte(40).await;
        }
        warte(250).await;
    }

    fn taste_roh(&self, k: gdk::Key, an: bool) {
        self.rufe("NotifyKeyboardKeysym", Some((k.into_glib(), an).to_variant()));
    }

    async fn taste(&self, k: gdk::Key) {
        self.taste_roh(k, true);
        warte(30).await;
        self.taste_roh(k, false);
        warte(200).await;
    }

    async fn mit_strg(&self, k: gdk::Key) {
        self.taste_roh(gdk::Key::Control_L, true);
        warte(30).await;
        self.taste(k).await;
        self.taste_roh(gdk::Key::Control_L, false);
        warte(200).await;
    }
}

struct Pruefer {
    gut: Cell<u32>,
    schlecht: Cell<u32>,
}

impl Pruefer {
    fn pruefe(&self, was: &str, ok: bool, z: &impl std::fmt::Debug) {
        if ok {
            self.gut.set(self.gut.get() + 1);
            println!("ok      {was}");
        } else {
            self.schlecht.set(self.schlecht.get() + 1);
            println!("FEHLER  {was}: {z:?}");
        }
    }
}

fn mitte(w: &impl IsA<gtk::Widget>, f: &impl IsA<gtk::Widget>) -> (f64, f64) {
    let p = w.compute_point(f, &gtk::graphene::Point::new(w.width() as f32 / 2.0, w.height() as f32 / 2.0)).expect("im Fenster");
    (p.x() as f64, p.y() as f64)
}

fn foto(f: &adw::ApplicationWindow, ordner: Option<&PathBuf>, name: &str) {
    let Some(o) = ordner else { return };
    let s = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(f)).snapshot(&s, f.width() as f64, f.height() as f64);
    if let (Some(n), Some(r)) = (s.to_node(), f.renderer()) {
        r.render_texture(n, None).save_to_png(o.join(name)).expect("PNG schreiben");
    }
}

async fn bis(sek: f64, f: impl Fn() -> bool) -> bool {
    for _ in 0..(sek * 20.0) as u32 {
        if f() {
            return true;
        }
        warte(50).await;
    }
    f()
}

fn cache_ordner() -> usize {
    std::fs::read_dir(glib::user_cache_dir().join("tomela/pacs")).map_or(0, |d| d.count())
}

async fn ablauf(h: Hauptfenster, daten: PathBuf, bilder: Option<PathBuf>, p: Rc<Pruefer>) {
    let f = h.fenster().clone();
    let a = h.ansicht().clone();
    let z = || a.zustand();
    let geladen = || z().gezeigt == Some(z().index);
    // Startseite, Fortschritt, Abbrechen
    let s = h.startseite().clone();
    let auf_start = || h.flaeche().as_deref() == Some("start");
    p.pruefe("Startseite ohne Bilder", bis(5.0, || s.seite.is_mapped()).await && auf_start() && !s.laedt(), &h.flaeche());
    let text = s.seite.description().unwrap_or_default();
    p.pruefe("Startseite nennt Version und Urheber", text.contains(env!("CARGO_PKG_VERSION")) && text.contains("© 2026"), &text);
    warte(500).await;
    foto(&f, bilder.as_ref(), "00-start.png");
    s.fortschritt(Some((26, 1800)));
    warte(400).await;
    foto(&f, bilder.as_ref(), "00-laden.png");
    s.bereit();
    h.lade(vec![daten.clone()]);
    p.pruefe("Laden zeigt den Fortschritt auf der Startseite", s.laedt() && auf_start(), &s.stand.label());
    s.abbrechen.emit_clicked();
    p.pruefe("Abbrechen führt zurück", !s.laedt() && auf_start(), &s.stand.label());
    warte(1500).await;
    p.pruefe("Nach dem Abbrechen erscheint nichts mehr", h.serien().is_empty() && auf_start() && !s.laedt(), &h.serien().len());
    h.lade(vec!["/gibt/es/nicht".into()]);
    p.pruefe("Nichts gefunden: zurück zur Startseite", bis(5.0, || !s.laedt()).await && auf_start(), &h.flaeche());
    h.lade(vec![daten.clone()]);
    p.pruefe("Bilder laden", bis(20.0, || h.serien().len() == 4 && geladen()).await, &h.serien().len());
    warte(500).await;
    let e = Eingabe::neu();
    // Mutter meldet die virtuelle Tastatur erst mit der ersten Taste an, diese geht verloren
    e.taste(gdk::Key::Shift_L).await;
    warte(300).await;
    let m = mitte(&a, &f);
    let start: Zustand = z();
    e.klick(m.0, m.1).await;

    // Blättern
    e.rad(3).await;
    p.pruefe("Mausrad nach unten: 3 Bilder weiter", z().index == start.index + 3, &z().index);
    e.rad(-5).await;
    p.pruefe("Mausrad nach oben: 5 zurück", z().index == start.index - 2, &z().index);
    e.taste(gdk::Key::Down).await;
    p.pruefe("Pfeil ab: 1 weiter", z().index == start.index - 1, &z().index);
    e.taste(gdk::Key::Page_Down).await;
    p.pruefe("Bild ab: 10 weiter", z().index == start.index + 9, &z().index);
    e.taste(gdk::Key::Home).await;
    p.pruefe("Pos1: erstes Bild", z().index == 0 && bis(3.0, geladen).await, &z());
    e.rad(-2).await;
    p.pruefe("Am Anfang bleibt es stehen", z().index == 0, &z().index);

    // Fenster
    let w = |z: Zustand| z.fenster.map_or((f64::NAN, f64::NAN), |f| (f.mitte, f.breite));
    p.pruefe("Fenster der Datei 40/400", w(z()) == (40.0, 400.0), &w(z()));
    e.ziehe(LINKS, m, (100.0, 0.0)).await;
    p.pruefe("Ziehen nach rechts: breiter, Mitte bleibt", w(z()).1 > 500.0 && (w(z()).0 - 40.0).abs() < 1.0, &w(z()));
    let vor = w(z());
    e.ziehe(LINKS, m, (0.0, -100.0)).await;
    p.pruefe("Ziehen nach oben: Mitte kleiner, also heller", w(z()).0 < vor.0 - 50.0 && (w(z()).1 - vor.1).abs() < 1.0, &w(z()));
    e.taste(gdk::Key::_2).await;
    p.pruefe("Taste 2: Lungenfenster", w(z()) == (-600.0, 1500.0), &w(z()));
    e.taste(gdk::Key::_0).await;
    p.pruefe("Taste 0: Vorgabe der Datei", w(z()) == (40.0, 400.0), &w(z()));

    // Zoom und Verschieben
    e.ziehe(RECHTS, m, (0.0, -100.0)).await;
    let gross = z().zoom;
    p.pruefe("Rechts nach oben ziehen: größer", gross > 1.5, &gross);
    e.ziehe(MITTE, m, (60.0, 30.0)).await;
    let v = z().versatz;
    p.pruefe("Mittlere Taste verschiebt um 60/30", (v.0 - 60.0).abs() < 2.0 && (v.1 - 30.0).abs() < 2.0, &v);
    e.taste(gdk::Key::f).await;
    p.pruefe("F passt ein", z().zoom == 1.0 && z().versatz == (0.0, 0.0), &z());
    e.zeige_auf(m.0, m.1).await;
    e.taste_roh(gdk::Key::Control_L, true);
    warte(50).await;
    let i = z().index;
    e.rad(-2).await;
    e.taste_roh(gdk::Key::Control_L, false);
    warte(100).await;
    p.pruefe("Strg+Mausrad zoomt und blättert nicht", z().zoom > 1.05 && z().index == i, &(z().zoom, z().index));
    e.taste(gdk::Key::f).await;
    e.taste(gdk::Key::v).await;
    e.ziehe(LINKS, m, (40.0, 0.0)).await;
    p.pruefe("V: linke Taste verschiebt", (z().versatz.0 - 40.0).abs() < 2.0 && w(z()) == (40.0, 400.0), &z());
    e.taste(gdk::Key::f).await;

    // Messen: 128 Bildpunkte zu 0,78125 mm sind 100 mm
    e.taste(gdk::Key::m).await;
    let auf = |b: (f64, f64)| {
        let q = a.auf_flaeche(b).expect("Bild da");
        let o = a.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    let (s, t) = (auf((192.0, 256.0)), auf((320.0, 256.0)));
    e.ziehe(LINKS, s, (t.0 - s.0, t.1 - s.1)).await;
    let l = z().messungen;
    p.pruefe("Gemessene Strecke 100 mm", l.len() == 1 && (l[0].0 - 100.0).abs() < 1.5 && l[0].1 == "mm", &l);
    foto(&f, bilder.as_ref(), "1-messen.png");
    e.taste(gdk::Key::Delete).await;
    p.pruefe("Entf löscht die Messung", z().messungen.is_empty(), &z().messungen);
    e.taste(gdk::Key::w).await;
    e.taste(gdk::Key::i).await;
    p.pruefe("I kehrt um", z().umkehren, &z().umkehren);
    e.taste(gdk::Key::i).await;

    // Serie in der Liste wählen
    let r = h.liste().row_at_index(2).expect("dritte Serie");
    let o = mitte(&r, &f);
    e.klick(o.0, o.1).await;
    p.pruefe("Klick in die Liste zeigt den Thorax", z().serie == Some(2) && bis(5.0, geladen).await && z().fehler.is_none(), &z());
    p.pruefe("Kontrast nach Datei", z().fenster.is_none(), &z().fenster);
    e.ziehe(LINKS, m, (30.0, 0.0)).await;
    p.pruefe("Eigenes Fenster statt Kontrasttabelle", z().fenster.is_some(), &z().fenster);
    e.taste(gdk::Key::_0).await;
    p.pruefe("Taste 0: wieder nach Datei", z().fenster.is_none(), &z().fenster);
    foto(&f, bilder.as_ref(), "2-thorax.png");

    // PACS
    let kennwort = "nur-zum-testen";
    let g = starte(&daten, Verhalten { anmeldung: Some(("test".into(), kennwort.into())), ..Verhalten::default() }).expect("Gegenstelle");
    e.mit_strg(gdk::Key::p).await;
    warte(600).await;
    let d = h.pacs().teile();
    d.adresse.set_text(&g.adresse);
    d.benutzer.set_text("test");
    d.kennwort.set_text("falsch");
    d.name.grab_focus();
    for k in [gdk::Key::m, gdk::Key::u, gdk::Key::s, gdk::Key::t] {
        e.taste(k).await;
    }
    p.pruefe("Tasten landen im Suchfeld", d.name.text() == "must", &d.name.text());
    e.taste(gdk::Key::Return).await;
    p.pruefe("Falsches Kennwort wird gemeldet", bis(5.0, || d.meldung.text().contains("Anmeldung")).await, &d.meldung.text());
    d.kennwort.set_text(kennwort);
    let o = mitte(&d.suchen, &f);
    e.klick(o.0, o.1).await;
    p.pruefe("Suche findet eine Studie", bis(5.0, || d.meldung.text() == "1 Studie").await, &d.meldung.text());
    warte(400).await;
    foto(&f, bilder.as_ref(), "3-pacs.png");
    let ini = std::fs::read_to_string(glib::user_config_dir().join("tomela/pacs.ini")).unwrap_or_default();
    p.pruefe("Adresse gespeichert, Kennwort nicht", ini.contains(&g.adresse) && !ini.contains(kennwort), &"pacs.ini");
    let vorher = h.serien();
    let r = d.ergebnis.row_at_index(0).expect("Treffer");
    r.grab_focus();
    warte(400).await;
    let o = mitte(&r, &f);
    e.klick(o.0, o.1).await;
    let neu = bis(30.0, || !std::sync::Arc::ptr_eq(&vorher, &h.serien())).await;
    let n: Vec<_> = h.serien().iter().map(|s| s.bilder.len()).collect();
    p.pruefe("Studie aus dem PACS vollständig geladen", neu && n == [60, 30, 1, 1], &n);
    p.pruefe("Erstes Bild erscheint", bis(10.0, geladen).await && z().fehler.is_none(), &z());
    p.pruefe("Keine Warnung bei vollständiger Studie", z().warnung.is_none(), &z().warnung);
    p.pruefe("Ein Ordner im Zwischenspeicher", cache_ordner() == 1, &cache_ordner());
    warte(600).await;
    foto(&f, bilder.as_ref(), "4-aus-pacs.png");
    let vorher = h.serien();
    h.lade(vec![daten.clone()]);
    bis(20.0, || !std::sync::Arc::ptr_eq(&vorher, &h.serien())).await;
    p.pruefe("Zwischenspeicher nach Wechsel leer", bis(3.0, || cache_ordner() == 0).await, &cache_ordner());

    // PET: Bett 1 bis Bild 30, die Läsion mit SUV 6 liegt über der Bettgrenze bei Bild 31
    let vorher = h.serien();
    let mut pet = daten.clone().into_os_string();
    pet.push("-pet");
    h.lade(vec![pet.into()]);
    bis(20.0, || !std::sync::Arc::ptr_eq(&vorher, &h.serien()) && geladen()).await;
    warte(300).await;
    let w = |z: Zustand| z.fenster_anzeige.map_or((f64::NAN, f64::NAN), |f| (f.mitte, f.breite));
    let nah = |a: f64, b: f64| (a - b).abs() <= 0.002 * b.abs();
    p.pruefe("PET beginnt mit SUV 0 bis 5, dunkel für viel", nah(w(z()).0, 2.5) && nah(w(z()).1, 5.0) && z().umkehren, &z());
    p.pruefe("Mittleres Bild ist 31 von 61", z().index == 30, &z().index);
    // Bildkoordinate eines Orts: (Ort + 198) / 4 + 0,5
    let ort = |x: f64, y: f64| auf(((x + 198.0) / 4.0 + 0.5, (y + 198.0) / 4.0 + 0.5));
    let o = ort(-50.0, 0.0);
    e.zeige_auf(o.0, o.1).await;
    warte(100).await;
    p.pruefe("Zeiger in Bett 2: SUV 6,00", z().zeiger.is_some_and(|t| t.contains("SUV 6,00")), &z().zeiger);
    let roh = z().fenster.map(|f| f.breite);
    e.rad(-1).await;
    bis(3.0, geladen).await;
    p.pruefe("Zeiger in Bett 1: SUV 6,00", z().zeiger.is_some_and(|t| t.contains("SUV 6,00")), &z().zeiger);
    let r2 = z().fenster.map(|f| f.breite);
    let q = r2.zip(roh).map_or(0.0, |(a, b)| a / b);
    p.pruefe("Gleiches SUV-Fenster, je Bett andere Messwerte", nah(q, 3584.713 / 3159.417), &q);
    e.rad(1).await;
    e.taste(gdk::Key::_3).await;
    p.pruefe("Taste 3: SUV 0 bis 10", nah(w(z()).1, 10.0), &w(z()));
    e.ziehe(LINKS, m, (100.0, 0.0)).await;
    p.pruefe("Fenster ziehen in SUV", w(z()).1 > 12.0 && nah(w(z()).0, 5.0), &w(z()));
    e.taste(gdk::Key::_1).await;

    e.taste(gdk::Key::k).await;
    let rand = ort(-28.0, 0.0);
    e.ziehe(LINKS, o, (rand.0 - o.0, rand.1 - o.1)).await;
    let fertig = || !z().kugeln.is_empty() && z().kugeln.iter().all(|k| k.1.is_some());
    p.pruefe("Kugel gesetzt und gemessen", bis(20.0, fertig).await && z().kugeln.len() == 1, &z().kugeln);
    let messung = || z().kugeln.first().and_then(|k| k.1.clone()).and_then(|m| m.ok());
    let k = z().kugeln[0].0;
    let lage = (0..3).all(|i| (k.mitte[i] - [-50.0, 0.0, 0.0][i]).abs() < 1.0) && (k.radius - 22.0).abs() < 1.0;
    p.pruefe("Kugel um (-50; 0; 0) mit 22 mm", lage, &k);
    p.pruefe("SUVmax und SUVpeak 6", messung().is_some_and(|m| nah(m.max, 6.0) && m.peak.is_ok_and(|p| nah(p.wert, 6.0))), &messung());
    foto(&f, bilder.as_ref(), "5-kugel.png");
    gtk::prelude::WidgetExt::activate_action(h.fenster(), "win.abgrenzung", Some(&"41".to_variant())).expect("Aktion");
    // Kugel mit 12 mm: 7,238 ml, auf ganze Bildpunkte gerundet
    let ab41 = || messung().is_some_and(|m| nah(m.mittel, 6.0) && (m.ml / 7.238 - 1.0).abs() < 0.08);
    p.pruefe("41 %: Läsion über beide Betten, SUVmean 6", bis(5.0, ab41).await, &messung());
    foto(&f, bilder.as_ref(), "6-isokontur.png");
    e.rad(4).await;
    p.pruefe("Kugel bleibt beim Blättern", bis(3.0, geladen).await && ab41(), &z().kugeln);
    e.rad(-4).await;
    bis(3.0, geladen).await;
    // Verschieben am Inneren, 60 mm nach rechts ins Körpergewebe
    let hin = ort(10.0, 0.0);
    e.ziehe(LINKS, o, (hin.0 - o.0, 0.0)).await;
    gtk::prelude::WidgetExt::activate_action(h.fenster(), "win.abgrenzung", Some(&"alles".to_variant())).expect("Aktion");
    let gewebe = || z().kugeln.len() == 1 && messung().is_some_and(|m| nah(m.max, 1.0) && nah(m.mittel, 1.0));
    p.pruefe("Verschobene Kugel misst Gewebe mit SUV 1", bis(5.0, gewebe).await, &z().kugeln);

    // Eigene Angaben: doppeltes Gewicht, also doppelter SUV
    e.mit_strg(gdk::Key::e).await;
    warte(600).await;
    p.pruefe("Strg+E öffnet die Angaben", f.visible_dialog().is_some(), &"kein Dialog");
    foto(&f, bilder.as_ref(), "7-angaben.png");
    f.visible_dialog().inspect(|d| { d.close(); });
    warte(500).await;
    let d = tomela::angaben::zeige(&h).expect("PET-Serie");
    warte(600).await;
    let zeichen = tomela::zahlen::Zeichen::system();
    let prozent = |s: &str| s.replace('.', &zeichen.dezimal.to_string());
    if zeichen.dezimal == ',' && zeichen.gruppe == Some('.') {
        d.dosis.set_text("3.700");
        p.pruefe("3.700 heißt unter de_DE 3700 MBq", d.ergebnis.text().contains("-90,0 %"), &d.ergebnis.text());
        d.dosis.set_text("3.7");
        p.pruefe("3.7 wird mit Vorschlag abgelehnt", !d.uebernehmen.is_sensitive() && d.ergebnis.text().contains("Bitte 3,7"), &d.ergebnis.text());
        d.dosis.set_text("");
    }
    d.gewicht.grab_focus();
    for k in [gdk::Key::_1, gdk::Key::_4, gdk::Key::_0] {
        e.taste(k).await;
    }
    p.pruefe("Vorschau zeigt +100 %", d.ergebnis.text().contains(&prozent("+100.0 %")), &d.ergebnis.text());
    foto(&f, bilder.as_ref(), "8-angaben-geaendert.png");
    d.uhrzeit.set_text("25:00");
    p.pruefe("Unlesbare Uhrzeit sperrt Übernehmen", !d.uebernehmen.is_sensitive(), &d.ergebnis.text());
    d.uhrzeit.set_text("");
    let o = mitte(&d.uebernehmen, &f);
    e.klick(o.0, o.1).await;
    warte(500).await;
    let doppelt = || z().geaendert && messung().is_some_and(|m| nah(m.max, 2.0));
    p.pruefe("Kugel rechnet sofort mit 140 kg", bis(5.0, doppelt).await, &z().kugeln);
    foto(&f, bilder.as_ref(), "9-geaendert.png");
    a.setze_eigene(Default::default());
    p.pruefe("Zurückgesetzt: wieder SUV 1", bis(5.0, || !z().geaendert && gewebe()).await, &z().kugeln);
    a.grab_focus();
    e.taste(gdk::Key::Delete).await;
    p.pruefe("Entf löscht die Kugel", z().kugeln.is_empty(), &z().kugeln);
    // Während der Dialog offen ist, kommen andere Bilder an
    let d = tomela::angaben::zeige(&h).expect("PET-Serie");
    d.gewicht.set_text("140");
    warte(400).await;
    let vorher = (h.serien(), a.serie());
    a.setze_serien(std::sync::Arc::new(vorher.0.to_vec()));
    a.zeige_serie(vorher.1.unwrap());
    d.uebernehmen.emit_clicked();
    warte(200).await;
    p.pruefe("Nach Wechsel der Bilder nichts übernommen", !z().geaendert && d.ergebnis.text().contains("andere Bilder"), &d.ergebnis.text());
    d.dialog.close();
    a.setze_serien(vorher.0);
    a.zeige_serie(vorher.1.unwrap());
    warte(500).await;

    // MPR: Läsionen mit SUV 10 bei (40; 0; 40) und SUV 6 bei (-50; 0; 0) über der Bettgrenze
    e.taste(gdk::Key::w).await;
    a.zeige_ort([0.0; 3]);
    let r = h.mpr().clone();
    let y = || r.zustand();
    e.taste(gdk::Key::r).await;
    p.pruefe("R öffnet die MPR", bis(15.0, || y().fertig).await && y().meldung.is_none(), &y());
    p.pruefe("MPR beginnt auf der gezeigten Schicht", y().punkt == [2.0, 2.0, 0.0], &y().punkt);
    let stelle = |ebene: usize, ort: [f64; 3]| {
        let q = r.stelle(ebene, ort).expect("Schnitt da");
        let o = r.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    let zeigt = |t: &'static str| y().zeiger.is_some_and(|z| z.contains(t));
    let o = stelle(1, [40.0, 2.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    p.pruefe("Koronar: SUV 10 links oben im Patienten", zeigt("SUV 10,00"), &y().zeiger);
    p.pruefe("Links im Patienten ist rechts im Bild, Kopf oben", o.0 > stelle(1, [-40.0, 2.0, 40.0]).0 && o.1 < stelle(1, [40.0, 2.0, -40.0]).1, &o);
    e.klick(o.0, o.1).await;
    let nah3 = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() <= 4.0);
    p.pruefe("Klick setzt den Punkt aller Ebenen", bis(5.0, || y().fertig).await && nah3(y().punkt, [40.0, 2.0, 40.0]), &y());
    for (ebene, name) in [(0, "axial"), (2, "sagittal")] {
        let o = stelle(ebene, y().punkt);
        e.zeige_auf(o.0, o.1).await;
        p.pruefe(&format!("Läsion am Kreuz auch {name}"), zeigt("SUV 10,00"), &y().zeiger);
    }
    let vorn = (stelle(2, [40.0, -50.0, 0.0]), stelle(2, [40.0, 50.0, 0.0]));
    p.pruefe("Sagittal: vorn ist links", vorn.0.0 < vorn.1.0, &vorn);
    foto(&f, bilder.as_ref(), "10-mpr.png");
    // Bettgrenze: zwischen z = -3 und 0 wechselt der Faktor, der SUV nicht
    for z in [-6.0, -3.0, -1.5, 0.0, 3.0] {
        let o = stelle(1, [-50.0, 2.0, z]);
        e.zeige_auf(o.0, o.1).await;
        if !zeigt("SUV 6,00") {
            p.pruefe("SUV 6 über die Bettgrenze", false, &(z, y().zeiger));
        }
    }
    let vor = y().punkt;
    let o = stelle(1, [0.0, 2.0, -60.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(2).await;
    p.pruefe("Rad blättert koronar um 2 Schichten", bis(5.0, || y().fertig).await && (y().punkt[1] - vor[1] - 8.0).abs() < 1e-6, &y().punkt);
    // Senkrechte Linie im axialen Bild ist die sagittale Ebene
    let (o, hin) = (stelle(0, [vor[0], 70.0, 0.0]), stelle(0, [vor[0] - 60.0, 70.0, 0.0]));
    e.ziehe(LINKS, o, (hin.0 - o.0, 0.0)).await;
    let q = y().punkt;
    p.pruefe("Linie ziehen verschiebt nur ihre Ebene", (q[0] - vor[0] + 60.0).abs() <= 4.0 && q[1] == vor[1] + 8.0 && q[2] == vor[2], &q);
    let vor = w(z());
    let o = stelle(1, [80.0, 2.0, -60.0]);
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    p.pruefe("Fenstern in der MPR gilt für alle", w(z()).1 > vor.1 * 1.1, &w(z()));
    e.taste(gdk::Key::_1).await;
    e.ziehe(RECHTS, o, (0.0, -60.0)).await;
    p.pruefe("Zoom nur in dieser Ebene", y().zoom[1] > 1.3 && y().zoom[0] == 1.0, &y().zoom);
    e.taste(gdk::Key::f).await;
    p.pruefe("F passt alle Ebenen ein", y().zoom == [1.0; 3], &y().zoom);
    // 40 mm vor den Läsionen findet nur die dicke MIP beide
    let o = stelle(1, [80.0, 2.0, -60.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(-10).await;
    let o = stelle(1, [40.0, 2.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    bis(5.0, || y().fertig).await;
    p.pruefe("Dünn: vor der Läsion SUV 1", zeigt("SUV 1,00"), &y());
    for (a, w) in [("win.mpr-dicke", "80"), ("win.mpr-art", "mip")] {
        gtk::prelude::WidgetExt::activate_action(h.fenster(), a, Some(&w.to_variant())).expect("Aktion");
    }
    p.pruefe("MIP 80 mm: SUV 10", bis(10.0, || y().fertig).await && zeigt("SUV 10,00"), &y());
    let o = stelle(1, [-50.0, 2.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    p.pruefe("MIP 80 mm: SUV 6", zeigt("SUV 6,00"), &y().zeiger);
    foto(&f, bilder.as_ref(), "11-mip.png");
    // Schräg: im koronaren Bild so drehen, dass die axiale Ebene durch beide Läsionen geht
    for (a, w) in [("win.mpr-dicke", "0"), ("win.mpr-art", "mittel")] {
        gtk::prelude::WidgetExt::activate_action(h.fenster(), a, Some(&w.to_variant())).expect("Aktion");
    }
    bis(5.0, || y().fertig).await;
    let o = stelle(0, [-50.0, 2.0, 0.0]);
    e.klick(o.0, o.1).await;
    let o = stelle(1, [-50.0, 2.0, 0.0]);
    e.klick(o.0, o.1).await;
    bis(5.0, || y().fertig).await;
    let vor = y();
    p.pruefe("Kreuz auf der zweiten Läsion", nah3(vor.punkt, [-50.0, 2.0, 0.0]), &vor.punkt);
    let im_fenster = |q: (f64, f64)| {
        let o = r.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    let griff = r.griffe(1).expect("Griffe").into_iter().map(im_fenster).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
    let (kreuz, ziel) = (stelle(1, vor.punkt), stelle(1, [40.0, 2.0, 40.0]));
    let (lang, w) = (griff.0 - kreuz.0, (ziel.1 - kreuz.1).atan2(ziel.0 - kreuz.0));
    e.ziehe(LINKS, griff, (lang * w.cos() - lang, lang * w.sin())).await;
    bis(5.0, || y().fertig).await;
    let n = y();
    let grad = n.achsen[0][0][2].atan2(n.achsen[0][0][0]).to_degrees();
    p.pruefe("Griff dreht die axiale Ebene um 24 Grad", (grad - 24.0).abs() < 1.5, &(grad, n.achsen));
    p.pruefe("Punkt und koronares Bild bleiben dabei stehen", n.punkt == vor.punkt && n.achsen[1] == vor.achsen[1], &n);
    for (ort, soll) in [([40.0, 2.0, 40.0], "SUV 10,00 (interpoliert)"), ([-50.0, 2.0, 0.0], "SUV 6,00 (interpoliert)")] {
        let o = stelle(0, ort);
        e.zeige_auf(o.0, o.1).await;
        p.pruefe(&format!("Schräge Ebene zeigt {soll}"), zeigt(soll), &y().zeiger);
    }
    foto(&f, bilder.as_ref(), "12-schraeg.png");
    let griff = im_fenster(r.griffe(2).expect("Griffe")[0]);
    let zwei = y();
    e.ziehe(LINKS, griff, (2.0, 0.0)).await;
    p.pruefe("Feines Drehen am Griff versetzt den Punkt nicht", y().punkt == zwei.punkt, &(zwei.punkt, y().punkt));
    e.ziehe(LINKS, griff, (-2.0, 0.0)).await;
    p.pruefe("Zurückgedreht", bis(5.0, || y().fertig).await && (0..3).all(|k| (y().achsen[0][1][k] - zwei.achsen[0][1][k]).abs() < 0.02), &y().achsen);
    let o = stelle(0, [40.0, 2.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(1).await;
    let q = y().punkt;
    let weg: Vec<f64> = (0..3).map(|k| q[k] - vor.punkt[k]).collect();
    p.pruefe("Rad blättert senkrecht zur schrägen Ebene", (weg.iter().map(|x| x * x).sum::<f64>().sqrt() - 3.0).abs() < 1e-6 && (weg[0] / weg[2] + w.tan().abs()).abs() < 0.05, &weg);
    gtk::prelude::WidgetExt::activate_action(h.fenster(), "win.mpr-gerade", None).expect("Aktion");
    p.pruefe("Ebenen wieder gerade", bis(5.0, || y().fertig).await && y().achsen == vor.achsen, &y().achsen);
    // Halb herum gedreht: Blick von hinten muss am Bild stehen
    let k = stelle(0, y().punkt);
    for _ in 0..2 {
        let g = r.griffe(0).expect("Griffe").map(im_fenster).into_iter().max_by(|a, b| (a.0 - a.1).total_cmp(&(b.0 - b.1))).unwrap();
        // Vierteldrehung im Uhrzeigersinn
        let (dx, dy) = (g.0 - k.0, g.1 - k.1);
        e.ziehe(LINKS, g, (-dy - dx, dx - dy)).await;
    }
    bis(5.0, || y().fertig).await;
    p.pruefe("Halbe Drehung: Koronar von hinten", y().achsen[1][0][0] < -0.95, &y().achsen[1]);
    foto(&f, bilder.as_ref(), "13-hinten.png");
    gtk::prelude::WidgetExt::activate_action(h.fenster(), "win.mpr-gerade", None).expect("Aktion");
    bis(5.0, || y().fertig).await;
    let o = stelle(1, [-50.0, 2.0, 0.0]);
    e.klick(o.0, o.1).await;
    for (a, w) in [("win.mpr-dicke", "80"), ("win.mpr-art", "mip")] {
        gtk::prelude::WidgetExt::activate_action(h.fenster(), a, Some(&w.to_variant())).expect("Aktion");
    }
    e.zeige_auf(o.0, o.1).await;
    bis(10.0, || y().fertig).await;
    a.setze_eigene(tomela::eigene::Eigene { gewicht: Some(140.0), ..Default::default() });
    let vor = y().punkt;
    p.pruefe("Eigene Angaben gelten auch in der MPR", bis(10.0, || y().fertig && zeigt("SUV 12,00")).await && a.hinweise().iter().any(|h| h == tomela::ansicht::GEAENDERT), &y());
    p.pruefe("Punkt bleibt dabei stehen", y().punkt == vor, &y().punkt);
    a.setze_eigene(Default::default());
    bis(10.0, || y().fertig).await;
    e.taste(gdk::Key::r).await;
    let schicht = ((vor[2] + 90.0) / 3.0).round() as usize;
    p.pruefe("Zurück im Einzelbild: dieselbe Schicht", bis(3.0, geladen).await && z().index == schicht, &(z().index, schicht));
    // Weiterblättern und wieder öffnen: MPR beginnt auf der neuen Schicht. Entf löscht nichts Verdecktes
    a.blaettere(-20);
    bis(3.0, geladen).await;
    a.fuege_messung_hinzu((10.0, 10.0), (20.0, 10.0));
    e.taste(gdk::Key::r).await;
    let soll = (schicht - 20) as f64 * 3.0 - 90.0;
    p.pruefe("Wieder geöffnet: gezeigte Schicht", bis(10.0, || y().fertig).await && y().punkt[2] == soll, &(y().punkt, soll));
    e.taste(gdk::Key::Delete).await;
    p.pruefe("Entf in der MPR löscht keine verdeckte Messung", z().messungen.len() == 1, &z().messungen);
    e.taste(gdk::Key::r).await;

    // Ein geschlossenes Fenster gibt seine Bilder frei, auch mit offener MPR
    let zweites = Hauptfenster::neu(&f.application().and_downcast::<adw::Application>().expect("Anwendung"));
    zweites.fenster().present();
    zweites.lade(vec![daten.clone()]);
    bis(10.0, || !zweites.serien().is_empty()).await;
    gtk::prelude::WidgetExt::activate_action(zweites.fenster(), "win.mpr", None).expect("Aktion");
    bis(5.0, || zweites.mpr().zustand().fertig).await;
    let (serien, fenster) = (std::sync::Arc::downgrade(&zweites.serien()), zweites.fenster().downgrade());
    zweites.fenster().close();
    drop(zweites);
    p.pruefe("Geschlossenes Fenster gibt Bilder frei", bis(5.0, || serien.upgrade().is_none()).await, &serien.strong_count());
    p.pruefe("Geschlossenes Fenster verschwindet selbst", bis(5.0, || fenster.upgrade().is_none()).await, &"noch da");
}

fn main() -> glib::ExitCode {
    let a: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // Schutz: nie in der echten Sitzung den Mauszeiger übernehmen
    assert!(std::env::var("TOMELA_ISOLIERT").is_ok_and(|v| v == "ja"), "Nur in einer isolierten Sitzung starten (TOMELA_ISOLIERT=ja)");
    assert!(a.first().is_some_and(|p| Path::new(p).is_dir()), "Ordner mit Testbildern angeben");
    let app = adw::Application::builder().application_id("io.github.Styx85.TomelaTest").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let p = Rc::new(Pruefer { gut: Cell::new(0), schlecht: Cell::new(0) });
    let q = p.clone();
    app.connect_activate(move |app| {
        let h = Hauptfenster::neu(app);
        h.fenster().fullscreen();
        h.fenster().present();
        let (app, a, q) = (app.clone(), a.clone(), q.clone());
        glib::spawn_future_local(async move {
            ablauf(h, a[0].clone(), a.get(1).cloned(), q).await;
            app.quit();
        });
    });
    app.run_with_args::<&str>(&[]);
    println!("{} gut, {} schlecht", p.gut.get(), p.schlecht.get());
    if p.schlecht.get() == 0 && p.gut.get() > 0 { glib::ExitCode::SUCCESS } else { glib::ExitCode::FAILURE }
}
