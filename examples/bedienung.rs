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
use temnora::ansicht::Zustand;
use temnora::belegung;
use temnora::gegenstelle::{Verhalten, starte};
use temnora::hauptfenster::Hauptfenster;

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

    /// Wie eine Hand: von der jetzigen Stelle in kleinen Schritten
    async fn fahre(&self, von: (f64, f64), nach: (f64, f64)) {
        self.zeige_auf(von.0, von.1).await;
        for _ in 0..25 {
            self.bewege((nach.0 - von.0) / 25.0, (nach.1 - von.1) / 25.0).await;
        }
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

    async fn doppelklick(&self, x: f64, y: f64) {
        self.zeige_auf(x, y).await;
        for an in [true, false, true] {
            self.knopf(LINKS, an).await;
        }
        // Eine echte Hand hält kurz und wackelt dabei
        for _ in 0..6 {
            warte(50).await;
            self.bewege(1.0, 0.0).await;
        }
        self.knopf(LINKS, false).await;
        warte(700).await;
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

    async fn mit_strg_rad(&self, schritte: i32) {
        self.taste_roh(gdk::Key::Control_L, true);
        warte(60).await;
        self.rad(schritte).await;
        self.taste_roh(gdk::Key::Control_L, false);
        warte(200).await;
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

/// Alle Eingabefelder unter `w`
fn eingaben(w: &gtk::Widget) -> Vec<gtk::Entry> {
    match w.downcast_ref::<gtk::Entry>() {
        Some(e) => vec![e.clone()],
        None => std::iter::successors(w.first_child(), |k| k.next_sibling()).flat_map(|k| eingaben(&k)).collect(),
    }
}

/// Aufgeklapptes Menü; es ist eine eigene Fläche und fehlt deshalb auf dem Foto des Fensters
fn menuefoto(eltern: &gtk::Widget, ordner: Option<&PathBuf>, name: &str) {
    let menue = std::iter::successors(eltern.first_child(), |k| k.next_sibling()).filter_map(|k| k.downcast::<gtk::Popover>().ok()).last();
    let (Some(o), Some(m)) = (ordner, menue) else { return };
    let s = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&m)).snapshot(&s, m.width() as f64, m.height() as f64);
    if let (Some(n), Some(r)) = (s.to_node(), gtk::prelude::NativeExt::renderer(&m)) {
        r.render_texture(n, None).save_to_png(o.join(name)).expect("PNG schreiben");
    }
}

/// Farbe an einer Stelle des Fensters, wie sie auf dem Schirm steht
fn farbpunkt(f: &adw::ApplicationWindow, (x, y): (f64, f64)) -> [i32; 3] {
    let s = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(f)).snapshot(&s, f.width() as f64, f.height() as f64);
    let t = f.renderer().expect("Zeichner").render_texture(s.to_node().expect("Bild"), None);
    let mut d = gdk::TextureDownloader::new(&t);
    d.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (b, zeile) = d.download_bytes();
    let n = y as usize * zeile + x as usize * 4;
    std::array::from_fn(|k| b[n + k] as i32)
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
    std::fs::read_dir(glib::user_cache_dir().join("temnora/pacs")).map_or(0, |d| d.count())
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
    p.pruefe("Taste 2: Lungenfenster", w(z()) == (-450.0, 1600.0), &w(z()));
    e.taste(gdk::Key::_0).await;
    p.pruefe("Taste 0: Vorgabe der Datei", w(z()) == (40.0, 400.0), &w(z()));
    for (t, soll) in [(gdk::Key::F6, (-450.0, 1600.0)), (gdk::Key::F7, (400.0, 1800.0)), (gdk::Key::F8, (30.0, 150.0)), (gdk::Key::F5, (40.0, 400.0))] {
        e.taste(t).await;
        p.pruefe("F5 bis F8: CT-Fenster", w(z()) == soll, &(t.name(), w(z())));
    }
    // Grenzen von Hand, mit echten Tasten: Ziffern dürfen hier kein Fenster schalten
    e.taste(gdk::Key::h).await;
    warte(400).await;
    let felder = eingaben(f.upcast_ref());
    p.pruefe("H fragt beim CT nach Mitte und Breite", felder.len() == 2 && felder[0].text() == "40" && felder[1].text() == "400", &felder.iter().map(|e| e.text()).collect::<Vec<_>>());
    if let [von, bis] = &felder[..] {
        von.set_text("100");
        bis.grab_focus();
        e.mit_strg(gdk::Key::a).await;
        for t in [gdk::Key::_6, gdk::Key::_0, gdk::Key::_0] {
            e.taste(t).await;
        }
        p.pruefe("Ziffern landen im Eingabefeld", bis.text() == "600" && w(z()) == (40.0, 400.0), &(bis.text(), w(z())));
        e.taste(gdk::Key::Return).await;
        warte(400).await;
    }
    p.pruefe("Fenster von Hand: 100 / 600", w(z()) == (100.0, 600.0) && eingaben(f.upcast_ref()).is_empty(), &w(z()));
    e.taste(gdk::Key::_0).await;

    // Zoom und Verschieben
    e.ziehe(RECHTS, m, (0.0, -100.0)).await;
    let gross = z().zoom;
    p.pruefe("Rechts nach oben ziehen: größer", gross > 1.5, &gross);
    let vor = z();
    e.ziehe(MITTE, m, (0.0, 60.0)).await;
    p.pruefe("Mittlere Taste ziehen blättert", z().index > vor.index && z().versatz == vor.versatz, &(vor.index, z().index));
    e.taste_roh(gdk::Key::Control_L, true);
    warte(60).await;
    e.ziehe(MITTE, m, (60.0, 30.0)).await;
    e.taste_roh(gdk::Key::Control_L, false);
    warte(100).await;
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
    use temnora::messen::Ergebnis as E;
    p.pruefe("Gemessene Strecke 100 mm", matches!(l[..], [E::Strecke(l, "mm")] if (l - 100.0).abs() < 1.5), &l);
    foto(&f, bilder.as_ref(), "1-messen.png");
    e.taste(gdk::Key::Delete).await;
    p.pruefe("Entf löscht die Messung", z().messungen.is_empty(), &z().messungen);
    e.mit_strg(gdk::Key::z).await;
    p.pruefe("Strg+Z holt sie zurück", z().messungen == l, &z().messungen);
    e.taste(gdk::Key::Delete).await;
    // Kreis mit 100 mm Durchmesser: 78,5 cm²
    e.taste(gdk::Key::o).await;
    let (s, t) = (auf((192.0, 192.0)), auf((320.0, 320.0)));
    e.ziehe(LINKS, s, (t.0 - s.0, t.1 - s.1)).await;
    let l = z().messungen;
    p.pruefe("Ellipse: Fläche und Werte", matches!(l[..], [E::Flaeche { flaeche, einheit: "mm²", werte: Some(w) }] if (flaeche - 7854.0).abs() < 250.0 && w.zahl > 12000 && w.min <= w.mittel && w.mittel <= w.max), &l);
    e.taste(gdk::Key::q).await;
    let (s, t) = (auf((240.0, 330.0)), auf((272.0, 346.0)));
    e.ziehe(LINKS, s, (t.0 - s.0, t.1 - s.1)).await;
    let l = z().messungen;
    p.pruefe("Rechteck: 25 mal 12,5 mm", matches!(l[1..], [E::Flaeche { flaeche, .. }] if (flaeche - 312.5).abs() < 40.0), &l);
    e.taste_roh(gdk::Key::Shift_L, true);
    e.taste(gdk::Key::w).await;
    e.taste_roh(gdk::Key::Shift_L, false);
    warte(200).await;
    let (s, t, u) = (auf((180.0, 150.0)), auf((120.0, 150.0)), auf((120.0, 110.0)));
    e.ziehe(LINKS, s, (t.0 - s.0, t.1 - s.1)).await;
    p.pruefe("Winkel wartet auf den zweiten Schenkel", z().messungen.len() == 2, &z().messungen);
    e.klick(u.0, u.1).await;
    let l = z().messungen;
    p.pruefe("Rechter Winkel misst 90 Grad", matches!(l[2..], [E::Grad(g)] if (g - 90.0).abs() < 2.0), &l);
    foto(&f, bilder.as_ref(), "53-flaechen.png");
    e.taste(gdk::Key::Delete).await;
    p.pruefe("Entf löscht alle", z().messungen.is_empty(), &z().messungen);
    // Drehen und Spiegeln: Der Messwert unter dem Zeiger wandert mit dem Bild, die Fläche bleibt gleich
    let ort = (180.0, 200.0);
    let (vorn, hinten) = (auf(ort), auf((256.0, 256.0)));
    e.mit_strg(gdk::Key::r).await;
    let q = auf(ort);
    // Nach rechts gedreht: aus (dx, dy) wird (-dy, dx)
    let (dx, dy) = (vorn.0 - hinten.0, vorn.1 - hinten.1);
    p.pruefe("Strg+R dreht nach rechts", (q.0 - hinten.0 + dy).abs() < 1.0 && (q.1 - hinten.1 - dx).abs() < 1.0 && z().drehung.text().as_deref() == Some("Bild um 90° gedreht") && a.hinweise().iter().all(|h| !h.contains("gedreht")), &(vorn, q, z().drehung));
    e.mit_strg(gdk::Key::h).await;
    e.zeige_auf(auf(ort).0, auf(ort).1).await;
    foto(&f, bilder.as_ref(), "55-gedreht.png");
    let hell = farbpunkt(&f, auf((256.0, 340.0)));
    p.pruefe("Gespiegelt und gekennzeichnet, der Knochen liegt, wo die Rechnung ihn zeigt", z().drehung.gespiegelt() && hell.iter().all(|x| *x > 240), &(z().drehung, hell));
    e.taste(gdk::Key::q).await;
    let (s, t) = (auf((240.0, 330.0)), auf((272.0, 346.0)));
    e.ziehe(LINKS, s, (t.0 - s.0, t.1 - s.1)).await;
    let l = z().messungen;
    p.pruefe("Rechteck im gedrehten Bild misst dasselbe", matches!(l[..], [E::Flaeche { flaeche, werte: Some(w), .. }] if (flaeche - 312.5).abs() < 40.0 && w.mittel > 600.0), &l);
    e.taste(gdk::Key::Delete).await;
    e.taste(gdk::Key::q).await;
    e.mit_strg(gdk::Key::_0).await;
    p.pruefe("Strg+0 zeigt das Bild wie aufgenommen", z().drehung == Default::default(), &z().drehung);
    // Film
    let von = z().index;
    e.taste(gdk::Key::x).await;
    p.pruefe("X spielt die Serie ab", z().film && bis(5.0, || z().index != von).await, &(von, z().index));
    e.taste(gdk::Key::x).await;
    let steht = z().index;
    warte(500).await;
    p.pruefe("und hält wieder an", !z().film && z().index == steht, &z().index);
    a.blaettere(von as i64 - steht as i64);
    bis(5.0, || z().gezeigt == Some(von)).await;
    // Alle Felder der Datei
    e.mit_strg(gdk::Key::i).await;
    warte(900).await;
    let d = f.visible_dialog();
    foto(&f, bilder.as_ref(), "54-dicom-felder.png");
    p.pruefe("DICOM-Felder mit Suche", d.as_ref().is_some_and(|d| suche::<gtk::ColumnView>(d.upcast_ref(), &|c| c.model().is_some_and(|m| m.n_items() > 15)).is_some()), &d);
    d.iter().for_each(|d| d.force_close());
    warte(500).await;
    e.klick(m.0, m.1).await;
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
    let ini = std::fs::read_to_string(glib::user_config_dir().join("temnora/pacs.ini")).unwrap_or_default();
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
    p.pruefe("Fenster ziehen in SUV: Die untere Grenze bleibt 0", w(z()).1 > 12.0 && nah(w(z()).0 * 2.0, w(z()).1), &w(z()));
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

    e.taste_roh(gdk::Key::Shift_L, true);
    e.mit_strg(gdk::Key::e).await;
    e.taste_roh(gdk::Key::Shift_L, false);
    warte(1500).await;
    let titel = f.visible_dialog().map(|d| d.title().to_string());
    p.pruefe("Aufnahme der PET-Serie wird gezeigt", titel.as_deref() == Some("Aufnahme der PET-Serie"), &titel);
    foto(&f, bilder.as_ref(), "30-aufnahme.png");
    f.visible_dialog().inspect(|d| { d.close(); });
    warte(500).await;

    // Eigene Angaben: doppeltes Gewicht, also doppelter SUV
    e.mit_strg(gdk::Key::e).await;
    warte(600).await;
    p.pruefe("Strg+E öffnet die Angaben", f.visible_dialog().is_some(), &"kein Dialog");
    foto(&f, bilder.as_ref(), "7-angaben.png");
    f.visible_dialog().inspect(|d| { d.close(); });
    warte(500).await;
    let d = temnora::angaben::zeige(&h).expect("PET-Serie");
    warte(600).await;
    let zeichen = temnora::zahlen::Zeichen::system();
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
    let d = temnora::angaben::zeige(&h).expect("PET-Serie");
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
    p.pruefe("Beim PET bleibt die untere Grenze auf 0", (w(z()).0 - w(z()).1 / 2.0).abs() < 1e-9, &w(z()));
    let vor = y().punkt;
    let l = stelle(0, [vor[0] + 40.0, 70.0, vor[2]]);
    e.taste(gdk::Key::s).await;
    e.ziehe(LINKS, l, (0.0, 60.0)).await;
    bis(5.0, || y().fertig).await;
    let q = y().punkt;
    p.pruefe("Halten und ziehen blättert die MPR in ruhigem Tempo", q[..2] == vor[..2] && (12.0..=18.0).contains(&(vor[2] - q[2])), &(vor, q));
    e.ziehe(LINKS, l, (0.0, -60.0)).await;
    bis(5.0, || y().fertig).await;
    p.pruefe("und zurück an dieselbe Stelle", (y().punkt[2] - vor[2]).abs() < 1e-6, &(vor, y().punkt));
    e.taste(gdk::Key::w).await;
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
    a.setze_eigene(temnora::eigene::Eigene { gewicht: Some(140.0), ..Default::default() });
    let vor = y().punkt;
    p.pruefe("Eigene Angaben gelten auch in der MPR", bis(10.0, || y().fertig && zeigt("SUV 12,00")).await && a.hinweise().iter().any(|h| h == temnora::ansicht::GEAENDERT), &y());
    p.pruefe("Punkt bleibt dabei stehen", y().punkt == vor, &y().punkt);
    a.setze_eigene(Default::default());
    bis(10.0, || y().fertig).await;
    e.taste(gdk::Key::r).await;
    let schicht = ((vor[2] + 90.0) / 3.0).round() as usize;
    p.pruefe("Zurück im Einzelbild: dieselbe Schicht", bis(3.0, geladen).await && z().index == schicht, &(z().index, schicht));
    // Weiterblättern und wieder öffnen: MPR beginnt auf der neuen Schicht. Entf löscht nichts Verdecktes
    a.blaettere(-20);
    bis(3.0, geladen).await;
    a.fuege_messung_hinzu(temnora::messen::Messung { form: temnora::messen::Form::Strecke, punkte: vec![(10.0, 10.0), (20.0, 10.0)] });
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

/// Sichtbare Zeile oder Taste mit diesem Text unter `w`
fn suche<T: IsA<gtk::Widget>>(w: &gtk::Widget, passt: &dyn Fn(&T) -> bool) -> Option<T> {
    if let Some(t) = w.downcast_ref::<T>().filter(|t| passt(t)) {
        return Some(t.clone());
    }
    std::iter::successors(w.first_child(), |k| k.next_sibling()).find_map(|k| suche(&k, passt))
}

/// Eigene Tasten, Mausbelegung und Standardfenster
async fn ablauf_einstellungen(h: Hauptfenster, daten: PathBuf, bilder: Option<PathBuf>, p: Rc<Pruefer>) {
    let f = h.fenster().clone();
    let a = h.ansicht().clone();
    let z = || a.zustand();
    let mut ordner = daten.clone().into_os_string();
    ordner.push("-petct");
    let ordner = PathBuf::from(ordner);
    h.lade(vec![ordner.clone()]);
    p.pruefe("PET und CT laden", bis(20.0, || h.serien().len() == 4 && z().gezeigt == Some(z().index)).await, &h.serien().len());
    let ct = h.serien().iter().position(|s| s.modalitaet == "CT").expect("CT da");
    let liste = suche::<gtk::ListBox>(f.upcast_ref(), &|_| true).expect("Serienliste");
    liste.select_row(liste.row_at_index(ct as i32).as_ref());
    warte(800).await;
    let e = Eingabe::neu();
    e.taste(gdk::Key::Shift_L).await;
    warte(300).await;
    let m = mitte(&a, &f);
    e.klick(m.0, m.1).await;
    let dialog = || f.visible_dialog().map(|d| d.upcast::<gtk::Widget>());
    let zeile = |titel: &str| {
        let t = titel.to_string();
        dialog().and_then(|d| suche::<adw::ActionRow>(&d, &|r| r.title() == t.as_str())).unwrap_or_else(|| panic!("Zeile {titel}"))
    };
    let datei = glib::user_config_dir().join("temnora/belegung.ini");

    e.mit_strg(gdk::Key::comma).await;
    warte(600).await;
    let d = dialog().and_then(|d| d.downcast::<adw::PreferencesDialog>().ok());
    p.pruefe("Strg+Komma öffnet die Einstellungen", d.is_some(), &f.visible_dialog());
    let Some(d) = d else { return };
    foto(&f, bilder.as_ref(), "40-tasten.png");
    for (seite, bild) in [("maus", "41-maus.png"), ("fenster", "42-fenster.png"), ("tasten", "43-tasten.png")] {
        d.set_visible_page_name(seite);
        warte(500).await;
        foto(&f, bilder.as_ref(), bild);
    }

    // F gehört dem Einpassen; Umkehren soll es bekommen
    let vor = z();
    zeile("Umkehren").emit_by_name::<()>("activated", &[]);
    warte(700).await;
    let frage = dialog();
    e.taste(gdk::Key::f).await;
    foto(&f, bilder.as_ref(), "44-neue-taste.png");
    let trotzdem = frage.as_ref().and_then(|d| suche::<gtk::Button>(d, &|b| b.label().as_deref() == Some("Trotzdem nehmen")));
    p.pruefe("Belegte Taste wird gemeldet, nicht still überschrieben", trotzdem.as_ref().is_some_and(|b| b.is_visible()) && !datei.exists(), &datei.exists());
    e.taste(gdk::Key::Tab).await;
    p.pruefe("Feste Tasten werden abgelehnt", trotzdem.as_ref().is_some_and(|b| !b.is_visible()) && !datei.exists(), &datei.exists());
    p.pruefe("Beim Aufnehmen löst keine Taste ihren Befehl aus", z().umkehren == vor.umkehren && z().versatz == vor.versatz, &z());
    e.taste(gdk::Key::f).await;
    trotzdem.iter().for_each(|b| b.emit_clicked());
    warte(700).await;
    let hat = |id: &str| belegung::mit(|b| b.befehle().into_iter().find(|x| x.id == id).map(|x| b.tasten(&x))).unwrap_or_default();
    p.pruefe("Die Taste wechselt den Befehl", hat("umkehren") == ["i", "f"] && hat("einpassen").is_empty(), &(hat("umkehren"), hat("einpassen")));
    p.pruefe("und steht in der Datei", std::fs::read_to_string(&datei).ok().and_then(|t| belegung::Belegung::aus_text(&t)) == Some(belegung::mit(|b| b.clone())), &datei);
    // Eine freie Taste gilt sofort
    zeile("Schichtdicke 5 mm").emit_by_name::<()>("activated", &[]);
    warte(700).await;
    e.taste_roh(gdk::Key::Alt_L, true);
    warte(40).await;
    e.taste(gdk::Key::_5).await;
    e.taste_roh(gdk::Key::Alt_L, false);
    warte(700).await;
    p.pruefe("Freie Taste mit Alt wird übernommen", hat("mpr-dicke::5") == ["<Alt>5"], &hat("mpr-dicke::5"));

    // Suchen darf nichts auslösen
    let vor = z();
    e.mit_strg(gdk::Key::f).await;
    for k in [gdk::Key::f, gdk::Key::i, gdk::Key::_2] {
        e.taste(k).await;
    }
    warte(400).await;
    foto(&f, bilder.as_ref(), "45-suche.png");
    p.pruefe("Tippen im Suchfeld ändert nichts am Bild", z().umkehren == vor.umkehren && z().fenster == vor.fenster, &(z().umkehren, z().fenster));
    d.force_close();
    warte(600).await;

    e.klick(m.0, m.1).await;
    let vor = z().umkehren;
    e.taste(gdk::Key::f).await;
    p.pruefe("F kehrt jetzt um", z().umkehren != vor, &z().umkehren);
    e.taste(gdk::Key::i).await;
    p.pruefe("I ebenfalls", z().umkehren == vor, &z().umkehren);

    // Maus
    belegung::aendere(|b| {
        b.setze_ziehen(1, 0, belegung::Zug::Zoomen);
        b.setze_ziehen(2, 0, belegung::Zug::Fenstern);
        b.setze_rad(0, belegung::Rad::Zehner);
        b.setze_klick("rechts", "umkehren");
        b.setze_klick("doppelt", "blatt::-1000000");
        b.plaetze.insert("vorgabe-8".into(), belegung::Platz { ct: Some("gehirn".into()), pet: None });
        b.ct.iter_mut().filter(|f| f.id == "gehirn").for_each(|f| f.fenster.breite = 90.0);
    })
    .expect("gespeichert");
    let vor = z();
    e.ziehe(MITTE, m, (0.0, -60.0)).await;
    p.pruefe("Mittlere Taste zoomt nach der Änderung", z().zoom > vor.zoom * 1.2 && z().index == vor.index, &(vor.zoom, z().zoom));
    e.ziehe(RECHTS, m, (60.0, 0.0)).await;
    p.pruefe("Rechte Taste fenstert, ohne den Klick auszulösen", z().fenster != vor.fenster && z().umkehren == vor.umkehren, &z());
    e.zeige_auf(m.0, m.1).await;
    e.knopf(RECHTS, true).await;
    e.knopf(RECHTS, false).await;
    p.pruefe("Rechtsklick kehrt um", z().umkehren != vor.umkehren, &z().umkehren);
    let vor = z().index;
    e.rad(1).await;
    p.pruefe("Mausrad blättert in Zehnerschritten", z().index == vor + 10, &(vor, z().index));
    e.doppelklick(m.0, m.1).await;
    p.pruefe("Doppelklick springt zum ersten Bild", z().index == 0, &z().index);
    e.taste(gdk::Key::_8).await;
    p.pruefe("Taste 8 setzt das eigene Fenster", z().fenster_anzeige.is_some_and(|f| f.mitte == 40.0 && f.breite == 90.0), &z().fenster_anzeige);

    belegung::aendere(|b| *b = belegung::Belegung::default()).expect("gespeichert");
    let vor = z().umkehren;
    e.taste(gdk::Key::f).await;
    p.pruefe("Zurückgesetzt: F passt wieder ein", z().umkehren == vor && z().versatz == (0.0, 0.0), &z());

    // Farbe im Einzelbild und in der MPR, mit eigener Startfarbe
    use temnora::farbe::Farbe;
    let pet = h.serien().iter().position(|s| s.modalitaet == "PT").expect("PET da");
    belegung::aendere(|b| b.start.farbe_pet = Farbe::RegenbogenRot).expect("gespeichert");
    liste.select_row(liste.row_at_index(pet as i32).as_ref());
    warte(900).await;
    let punkt = (m.0 - 60.0, m.1 + 40.0);
    let bunt = |[r, g, b]: [i32; 3]| r.max(g).max(b) - r.min(g).min(b) > 40;
    // SUV 1 von 0 bis 5: Stufe 51, also 1,2 Strecken weit: Violett mit 20 % Blau
    let ist = farbpunkt(&f, punkt);
    let nah = |a: [i32; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| (a - b as i32).abs() <= 6);
    p.pruefe("PET beginnt in der eingestellten Farbe, richtig zum Messwert", nah(ist, Farbe::RegenbogenRot.rgb(51)) && z().farbe == Farbe::RegenbogenRot, &ist);
    foto(&f, bilder.as_ref(), "46-pet-farbe.png");
    e.klick(m.0, m.1).await;
    e.taste(gdk::Key::i).await;
    p.pruefe("Umkehren gilt auch für Farbe", nah(farbpunkt(&f, punkt), Farbe::RegenbogenRot.rgb(204)), &farbpunkt(&f, punkt));
    e.taste(gdk::Key::i).await;
    e.taste(gdk::Key::r).await;
    warte(1500).await;
    foto(&f, bilder.as_ref(), "47-mpr-farbe.png");
    p.pruefe("MPR in derselben Farbe", bunt(farbpunkt(&f, (m.0 - 400.0, m.1 + 60.0))), &farbpunkt(&f, (m.0 - 400.0, m.1 + 60.0)));
    // PET-Rauschen mindern auch in den drei Ebenen
    let y = || h.mpr().zustand();
    e.zeige_auf(m.0 - 400.0, m.1 + 60.0).await;
    let vorher = y().zeiger;
    e.taste(gdk::Key::j).await;
    p.pruefe("PET beruhigt in den drei Ebenen, Messwert bleibt", bis(40.0, || y().fertig && y().fassung == 1).await && vorher.as_ref().is_some_and(|z| z.contains("SUV")) && y().zeiger == vorher, &(&vorher, y()));
    e.taste(gdk::Key::e).await;
    p.pruefe("Die CT-Taste ändert am PET nichts", y().fassung == 1, &y());
    WidgetExt::activate_action(&f, "win.ct-fein", None).expect("Aktion");
    warte(300).await;
    p.pruefe("Feinere Übergänge gibt es fürs PET nicht", y().fein == [false; 3] && f.action_state("ct-fein").and_then(|z| z.get::<bool>()) == Some(false), &y());
    e.taste(gdk::Key::e).await;
    e.taste(gdk::Key::j).await;
    p.pruefe("und wieder Original", bis(5.0, || y().fertig && y().fassung == 0).await, &y());
    WidgetExt::activate_action(&f, "win.farbtabelle", Some(&"grau".to_variant())).expect("Aktion");
    warte(500).await;
    p.pruefe("und wieder grau", !bunt(farbpunkt(&f, (m.0 - 400.0, m.1 + 60.0))), &farbpunkt(&f, (m.0 - 400.0, m.1 + 60.0)));
    e.taste(gdk::Key::r).await;
    liste.select_row(liste.row_at_index(ct as i32).as_ref());
    warte(700).await;
    p.pruefe("Das CT bleibt grau", !bunt(farbpunkt(&f, punkt)), &farbpunkt(&f, punkt));

    // CT-Bild verbessern: nur die Ansicht ändert sich
    e.klick(m.0, m.1).await;
    e.taste(gdk::Key::r).await;
    let r = h.mpr().clone();
    let y = || r.zustand();
    p.pruefe("Drei Ebenen beginnen beim CT mit 3 mm Dicke", bis(15.0, || y().fertig).await && y().dicke == 3.0, &y());
    e.zeige_auf(m.0 - 400.0, m.1 + 60.0).await;
    let vorher = y().zeiger;
    p.pruefe("Messwert im CT da", vorher.as_ref().is_some_and(|z| z.contains("HU")), &vorher);
    for (taste, nummer, was) in [(gdk::Key::e, 1, "Rauschen mindern"), (gdk::Key::c, 4, "und Kanten anheben"), (gdk::Key::e, 3, "nur Kanten"), (gdk::Key::c, 0, "wieder Original")] {
        e.taste(taste).await;
        if nummer == 1 {
            p.pruefe("Entrauschen: zuerst die Vorschau", bis(5.0, || y().fassung == 7).await, &y());
        }
        p.pruefe(&format!("{was}: Bild in neuer Fassung, Messwert vom Original"), bis(30.0, || y().fertig && y().fassung == nummer).await && y().zeiger == vorher, &(vorher.clone(), y()));
        if nummer == 4 {
            warte(300).await;
            foto(&f, bilder.as_ref(), "48-ct-verbessert.png");
        }
    }
    // Finer transitions: only planes that lie between slices change, the scanned axial slice and all values stay
    let fein = || f.action_state("ct-fein").and_then(|z| z.get::<bool>());
    let schalte = || WidgetExt::activate_action(&f, "win.ct-fein", None).expect("Aktion");
    e.zeige_auf(m.0 + 200.0, m.1 - 100.0).await;
    let koronar = y().zeiger;
    schalte();
    p.pruefe("Feinere Übergänge: koronar und sagittal, axial wie aufgenommen", bis(10.0, || y().fertig && y().fein == [false, true, true]).await && fein() == Some(true), &y());
    p.pruefe("Messwert koronar unverändert", koronar.is_some() && y().zeiger == koronar, &(&koronar, y()));
    warte(300).await;
    foto(&f, bilder.as_ref(), "48-ct-fein.png");
    schalte();
    p.pruefe("Feinere Übergänge wieder aus", bis(10.0, || y().fertig && y().fein == [false; 3]).await && fein() == Some(false), &y());
    e.zeige_auf(m.0 - 400.0, m.1 + 60.0).await;
    // Aus- und wieder Einschalten rechnet nichts neu
    let t = std::time::Instant::now();
    e.taste(gdk::Key::e).await;
    p.pruefe("Schon Gerechnetes ist gleich wieder da, ohne Vorschau", bis(0.5, || y().fassung == 1).await, &(t.elapsed(), y()));
    e.taste(gdk::Key::e).await;
    bis(5.0, || y().fertig && y().fassung == 0).await;
    belegung::aendere(|b| b.start.mpr_dicke = 5.0).expect("gespeichert");
    p.pruefe("Andere Vorgabe für die Dicke gilt sofort", bis(5.0, || y().fertig && y().dicke == 5.0).await, &y());
    let ort = (m.0 - 400.0, m.1 + 60.0);
    let vor = y().punkt;
    e.doppelklick(ort.0, ort.1).await;
    warte(300).await;
    p.pruefe("Doppelklick zeigt die Ebene allein, der Punkt bleibt", y().gross == Some(0) && y().punkt == vor, &y());
    foto(&f, bilder.as_ref(), "49-ebene-gross.png");
    let zoom = y().zoom[0];
    e.ziehe(RECHTS, ort, (0.0, -60.0)).await;
    p.pruefe("Rechte Taste zoomt gleich nach dem Doppelklick", y().zoom[0] > zoom * 1.2, &(zoom, y().zoom));
    e.zeige_auf(ort.0, ort.1).await;
    e.rad(5).await;
    let fern = y().punkt;
    e.rad(-5).await;
    p.pruefe("Fünfmal vor und fünfmal zurück: derselbe Ort", fern != vor && y().punkt == vor, &(vor, fern, y().punkt));
    e.taste(gdk::Key::Escape).await;
    p.pruefe("Escape zeigt wieder alle drei", y().gross.is_none(), &y());
    e.taste(gdk::Key::r).await;

    // Eigene Anordnung mit eigener Taste, auch als Start
    use temnora::anordnung::{Eigene, Rolle};
    use temnora::mpr::Ebene;
    belegung::aendere(|b| {
        b.eigene.push(Eigene { id: "eigen-1".into(), name: "PET quer und längs".into(), raster: 1, felder: vec![(Rolle::Pet, Ebene::Axial), (Rolle::Pet, Ebene::Koronar)] });
        let x = b.befehle().into_iter().find(|x| x.id == "anordnung::eigen-1").expect("Befehl da");
        b.vergib(&x, "z");
        b.beginn_petct = "eigen-1".into();
    })
    .expect("gespeichert");
    warte(300).await;
    e.taste(gdk::Key::z).await;
    let fe = h.felder().clone();
    p.pruefe("Eigene Anordnung auf eigener Taste", bis(20.0, || fe.fertig() && fe.zustand().len() == 2).await, &fe.zustand());
    let b = fe.zustand();
    p.pruefe("Beide Felder zeigen dasselbe PET, gekoppelt", b.len() == 2 && b[0].serie == b[1].serie && b.iter().all(|f| f.gekoppelt), &b);
    warte(300).await;
    foto(&f, bilder.as_ref(), "50-eigene-anordnung.png");
    // Eine spätere Vorgabe ändert offene Felder nicht: Skala und Bild gehören zusammen
    let vor = fe.zustand()[0].fenster;
    belegung::aendere(|b| b.start.pet = temnora::bild::Fenster::bis(12.0)).expect("gespeichert");
    warte(300).await;
    p.pruefe("Offene Felder behalten ihr Fenster", vor.is_some() && fe.zustand()[0].fenster == vor, &(vor, fe.zustand()));
    e.taste(gdk::Key::z).await;
    let vorher = h.serien();
    h.lade(vec![ordner]);
    bis(20.0, || !std::sync::Arc::ptr_eq(&vorher, &h.serien())).await;
    p.pruefe("PET/CT beginnt in der gewählten Anordnung", bis(20.0, || fe.fertig() && fe.zustand().len() == 2).await, &fe.zustand());
    e.mit_strg(gdk::Key::comma).await;
    warte(600).await;
    if let Some(d) = dialog().and_then(|d| d.downcast::<adw::PreferencesDialog>().ok()) {
        d.set_visible_page_name("anordnungen");
        warte(500).await;
        foto(&f, bilder.as_ref(), "51-anordnungen.png");
        let z = suche::<adw::ActionRow>(d.upcast_ref(), &|r| r.subtitle().as_deref() == Some("PET | PET koronar")).expect("Zeile der Anordnung");
        z.emit_by_name::<()>("activated", &[]);
        warte(700).await;
        foto(&f, bilder.as_ref(), "52-anordnung-aendern.png");
        let frage = f.visible_dialog().and_then(|d| d.downcast::<adw::AlertDialog>().ok());
        let r = frage.as_ref().and_then(|d| suche::<adw::ComboRow>(d.upcast_ref(), &|r| r.title() == "Aufteilung"));
        // Drei nebeneinander: Das neue Feld beginnt als CT Weichteil
        r.iter().for_each(|r| r.set_selected(3));
        if let Some(d) = &frage {
            d.emit_by_name::<()>("response", &[&"ja"]);
            d.force_close();
        }
        warte(500).await;
        let e = belegung::mit(|b| b.eigene.clone());
        p.pruefe("Anordnung im Dialog geändert", e.len() == 1 && e[0].felder == [(Rolle::Pet, Ebene::Axial), (Rolle::Pet, Ebene::Koronar), (Rolle::Weichteil, Ebene::Axial)], &e);
        belegung::aendere(|b| b.loesche_anordnung("eigen-1")).expect("gespeichert");
        warte(500).await;
        p.pruefe("Gelöschte Anordnung verschwindet aus Tasten und Start", belegung::mit(|b| b.beginn_petct.is_empty() && b.inhaber("z", "").is_none()), &());
    }

    // Zwei CT mit gleichem Raster am selben Ort, wie zwei Kerne einer Aufnahme, eines 0 HU und eines 150 HU
    let zwilling = temnora::testdaten::Raster {
        serie: 21,
        modalitaet: "CT",
        masse: [64, 64, 16],
        ort: [-100.0, -80.0, 30.0],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        schritt: [3.0, 3.0, 5.0],
    };
    let mut ziel = daten.clone().into_os_string();
    ziel.push("-zwilling");
    let ziel = PathBuf::from(ziel);
    std::fs::create_dir_all(&ziel).expect("Ordner");
    for (serie, hu) in [(21, 0.0), (22, 150.0)] {
        temnora::testdaten::Raster { serie, ..zwilling.clone() }.schreibe(&ziel, |_| 1.0, |_| hu, |_, _| {}).expect("geschrieben");
    }
    belegung::aendere(|b| {
        b.eigene.push(Eigene { id: "eigen-2".into(), name: "CT quer und längs".into(), raster: 1, felder: vec![(Rolle::Weichteil, Ebene::Axial), (Rolle::Weichteil, Ebene::Sagittal)] });
    })
    .expect("gespeichert");
    if let Some(d) = f.visible_dialog() {
        d.force_close();
        warte(500).await;
    }
    h.lade(vec![ziel]);
    bis(20.0, || h.serien().len() == 2).await;
    WidgetExt::activate_action(&f, "win.anordnung", Some(&"eigen-2".to_variant())).expect("Aktion");
    bis(20.0, || fe.fertig() && fe.zustand().len() == 2).await;
    let b = fe.zustand();
    // Spalten bei -100 + 3 i, die Mitte liegt links: x = -7 oder -4; der Rand -100 wäre falsch
    p.pruefe("Sagittales Feld beginnt in der Mitte, mit richtigem Vorzeichen", b.len() == 2 && b[1].tiefe.is_some_and(|x| (x + 5.5).abs() <= 1.6), &b);
    e.klick(m.0 - 300.0, m.1).await;
    e.taste(gdk::Key::e).await;
    let text = |i: usize| fe.zustand()[i].hinweise.join(" ");
    warte(300).await;
    p.pruefe("Beide Felder geglättet und so gekennzeichnet", bis(20.0, || (0..2).all(|i| text(i).contains("nur zur Ansicht"))).await, &fe.zustand());
    let hier = |i: usize| {
        let q = fe.stelle(i, [-5.0, 10.0, 65.0]).expect("Feld da");
        let o = fe.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32 + 25.0, q.1 as f32 + 25.0)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    let (erst, alt) = (b[0].serie, farbpunkt(&f, hier(0)));
    fe.setze_serie(0, 1 - erst);
    warte(200).await;
    bis(20.0, || fe.fertig() && text(0).contains("nur zur Ansicht")).await;
    warte(300).await;
    let (neu, bleibt) = (farbpunkt(&f, hier(0)), farbpunkt(&f, hier(1)));
    // 150 HU sind im Fenster 40/400 um 96 von 255 Stufen heller als 0 HU
    p.pruefe("Andere Serie im Feld: ihr eigenes geglättetes Bild", ((neu[0] - alt[0]).abs() - 96).abs() <= 3 && bleibt == alt, &(alt, neu, bleibt));
    e.taste(gdk::Key::e).await;
    warte(500).await;
    p.pruefe("Original ohne Kennzeichnung", (0..2).all(|i| !text(i).contains("Ansicht")), &fe.zustand());

    // CT without HU: no comparison, the single image stays and the switch is off again
    {
        use dicom_core::{DataElement, VR};
        let ohne_hu = glib::home_dir().join("ohne-hu");
        std::fs::create_dir(&ohne_hu).expect("eigener Ordner");
        for d in (temnora::testdaten::Raster { serie: 23, ..zwilling.clone() }).schreibe(&ohne_hu, |_| 1.0, |_| 50.0, |_, _| {}).expect("geschrieben") {
            let mut o = dicom_object::open_file(&d).expect("eben geschrieben");
            o.put(DataElement::new(dicom_dictionary_std::tags::RESCALE_TYPE, VR::LO, "US"));
            o.write_to_file(&d).expect("schreibbar");
        }
        belegung::aendere(|b| b.beginn_ct.clear()).expect("gespeichert");
        h.lade(vec![ohne_hu]);
        bis(20.0, || h.serien().len() == 1).await;
        if h.flaeche().as_deref() == Some("felder") {
            WidgetExt::activate_action(&f, "win.anordnung", Some(&"eigen-2".to_variant())).expect("Aktion");
        }
        bis(10.0, || a.zustand().gezeigt.is_some()).await;
        e.taste(gdk::Key::e).await;
        warte(2500).await;
        p.pruefe("CT ohne HU wird nicht verglichen, der Schalter ist wieder aus", h.flaeche().as_deref() == Some("bild") && a.fassung() == Default::default() && f.action_state("ct-glatt").as_ref().and_then(|z| z.str()) == Some("aus"), &(h.flaeche(), a.fassung()));
    }

    // Herzaufnahme: Die zuletzt gewählte Farbe gilt auch für die nächste, andere PET bleiben bei der oben eingestellten Startfarbe
    use dicom_core::{DataElement, VR};
    use dicom_dictionary_std::tags as t;
    let ordner = glib::home_dir().join("herz");
    std::fs::create_dir(&ordner).expect("eigener Ordner");
    for (nr, koerperteil) in [(71, "HEART"), (72, "HEART"), (73, "CHEST")] {
        for d in temnora::testdaten::pet(&ordner, nr).expect("Testdaten") {
            let mut o = dicom_object::open_file(&d).expect("eben geschrieben");
            o.put(DataElement::new(t::BODY_PART_EXAMINED, VR::CS, koerperteil));
            o.put(DataElement::new(t::SERIES_DESCRIPTION, VR::LO, format!("PET {koerperteil} {nr}")));
            o.write_to_file(&d).expect("schreibbar");
        }
    }
    h.lade(vec![ordner]);
    bis(20.0, || h.serien().len() == 3).await;
    warte(900).await;
    let nr = |name: &str| h.serien().iter().position(|s| s.name == name).expect("geladen") as i32;
    let waehle = |name: &str| liste.select_row(liste.row_at_index(nr(name)).as_ref());
    let herz = || belegung::mit(|b| b.start.farbe_herz);
    waehle("PET HEART 71");
    warte(900).await;
    p.pruefe("Herz ohne frühere Wahl: Vorgabe", h.serien().iter().filter(|s| s.herz).count() == 2 && z().farbe == Farbe::RegenbogenRot && herz().is_none(), &z().farbe);
    WidgetExt::activate_action(&f, "win.farbtabelle", Some(&"regenbogen".to_variant())).expect("Aktion");
    waehle("PET HEART 72");
    warte(900).await;
    p.pruefe("Nächste Herzaufnahme in der gewählten Farbe", z().farbe == Farbe::Regenbogen && herz() == Some(Farbe::Regenbogen), &z().farbe);
    waehle("PET CHEST 73");
    warte(900).await;
    p.pruefe("Anderes PET bleibt bei der Vorgabe", z().farbe == Farbe::RegenbogenRot, &z().farbe);
    WidgetExt::activate_action(&f, "win.farbtabelle", Some(&"spektrum".to_variant())).expect("Aktion");
    p.pruefe("und ändert die Farbe am Herzen nicht", z().farbe == Farbe::Spektrum && herz() == Some(Farbe::Regenbogen), &herz());
}

/// Messkugeln in CT, PET, Fusion und MIP. Läsionen im PET: SUV 6 um (-50; 0; 0) mit 12 mm und SUV 10 um (40; 0; 40) mit 15 mm
async fn ablauf_kugeln(h: Hauptfenster, daten: PathBuf, bilder: Option<PathBuf>, p: Rc<Pruefer>) {
    let (f, a, r) = (h.fenster().clone(), h.ansicht().clone(), h.felder().clone());
    let mut ordner = daten.into_os_string();
    ordner.push("-petct");
    h.lade(vec![PathBuf::from(ordner)]);
    p.pruefe("PET und CT laden", bis(20.0, || h.serien().len() == 4 && a.zustand().gezeigt.is_some()).await, &h.serien().len());
    let pet = h.serien().iter().position(|s| s.modalitaet == "PT").expect("PET da");
    warte(500).await;
    let e = Eingabe::neu();
    e.taste(gdk::Key::Shift_L).await;
    let aktion = |name: &str, ziel: &str| WidgetExt::activate_action(&f, name, Some(&ziel.to_variant())).expect("Aktion");
    aktion("win.anordnung", "alles");
    p.pruefe("CT, PET, Fusion und MIP", bis(20.0, || r.fertig() && r.zustand().len() == 4).await, &r.zustand());
    warte(500).await;
    let stelle = |feld: usize, ort: [f64; 3]| {
        let q = r.stelle(feld, ort).expect("Feld da");
        let o = r.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    let nah = |a: f64, b: f64| (a - b).abs() < 0.02 * b.abs().max(1.0);
    let fertig = |n: usize| move |k: &Vec<(usize, temnora::voi::Kugel, Option<Result<temnora::voi::Messung, String>>)>| k.len() == n && k.iter().all(|k| matches!(k.2, Some(Ok(_))));
    let blau = |q: (f64, f64)| {
        // Der Rand ist eineinhalb Punkte breit; auf ganze Punkte genau ist er nicht zu treffen
        (-3..=3).any(|d| {
            let [r, g, b] = farbpunkt(&f, (q.0 + d as f64, q.1));
            b > 180 && b > r + 60 && g > r
        })
    };
    let z = |i: usize| r.zustand()[i].tiefe.unwrap_or(f64::NAN);
    // Zur ersten Läsion
    let o = stelle(1, [-50.0, 0.0, z(1)]);
    e.klick(o.0, o.1).await;
    e.taste(gdk::Key::k).await;
    let (o, rand) = (stelle(1, [-50.0, 0.0, z(1)]), stelle(1, [-28.0, 0.0, z(1)]));
    e.ziehe(LINKS, o, (rand.0 - o.0, rand.1 - o.1)).await;
    p.pruefe("Kugel im PET gesetzt und gemessen", bis(20.0, || fertig(1)(&r.kugeln())).await, &r.kugeln());
    let k = r.kugeln();
    let lage = k.first().is_some_and(|k| k.0 == pet && (k.1.mitte[0] + 50.0).abs() < 1.5 && k.1.mitte[1].abs() < 1.5 && k.1.mitte[2].abs() <= 3.0 && (k.1.radius - 22.0).abs() < 1.5);
    p.pruefe("um die Läsion, mit SUVmax 6", lage && matches!(&k[0].2, Some(Ok(m)) if m.suv && nah(m.max, 6.0)), &k);
    e.bewege(-10000.0, -10000.0).await;
    warte(300).await;
    foto(&f, bilder.as_ref(), "56-kugel-felder.png");
    for (i, name) in [(0, "CT"), (1, "PET"), (2, "Fusion")] {
        // Schräg, denn auf der Achse liegt das Fadenkreuz
        let q = stelle(i, [k[0].1.mitte[0] - k[0].1.radius * 0.7071, k[0].1.mitte[1] + k[0].1.radius * 0.7071, k[0].1.mitte[2]]);
        p.pruefe(&format!("Rand der Kugel im {name} am selben Ort"), blau(q), &(q, farbpunkt(&f, q)));
    }
    // In der Fusion am Rand greifen und verkleinern
    let m = k[0].1.mitte;
    let (o, t) = (stelle(2, [m[0] + k[0].1.radius, m[1], m[2]]), stelle(2, [m[0] + 14.0, m[1], m[2]]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    let klein = || fertig(1)(&r.kugeln()) && (r.kugeln()[0].1.radius - 14.0).abs() < 1.5 && r.kugeln()[0].1.mitte == m;
    p.pruefe("In der Fusion verkleinert, Mitte bleibt", bis(10.0, klein).await, &r.kugeln());
    // Und verschieben, mit den Messwerten von Gewebe
    let (o, t) = (stelle(1, m), stelle(1, [m[0], m[1] + 60.0, m[2]]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    let gewebe = || fertig(1)(&r.kugeln()) && (r.kugeln()[0].1.mitte[1] - m[1] - 60.0).abs() < 1.5 && matches!(&r.kugeln()[0].2, Some(Ok(m)) if nah(m.max, 1.0));
    p.pruefe("Im PET verschoben: Gewebe mit SUV 1", bis(10.0, gewebe).await, &r.kugeln());
    // Im CT misst eine neue Kugel das CT
    let (o, t) = (stelle(0, [-50.0, 0.0, z(0)]), stelle(0, [-44.0, 0.0, z(0)]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    let ct = || r.kugeln().into_iter().find(|k| k.0 != pet).is_some_and(|k| matches!(k.2, Some(Ok(m)) if !m.suv && nah(m.mittel, 300.0)));
    p.pruefe("Kugel im CT: 300 HU", bis(10.0, ct).await && r.kugeln().len() == 2, &r.kugeln());
    // In der MIP liegt die Mitte dort, wo das Maximum herkommt
    let (o, t) = (stelle(3, [40.0, 0.0, 40.0]), stelle(3, [40.0, 0.0, 65.0]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    let mip = || r.kugeln().len() == 3 && r.kugeln().iter().any(|k| k.0 == pet && (k.1.mitte[2] - 40.0).abs() < 4.0 && k.1.mitte[1].abs() <= 16.0 && matches!(&k.2, Some(Ok(m)) if nah(m.max, 10.0)));
    p.pruefe("Kugel in der MIP: SUVmax 10 der zweiten Läsion", bis(10.0, mip).await, &r.kugeln());
    e.bewege(-10000.0, -10000.0).await;
    warte(300).await;
    foto(&f, bilder.as_ref(), "57-kugeln.png");
    // In der MIP verschoben: Die Tiefe folgt dem neuen Herd, und zurück
    let da = |x: f64, zz: f64, suv: f64| r.kugeln().iter().any(|k| k.0 == pet && (k.1.mitte[0] - x).abs() < 5.0 && (k.1.mitte[2] - zz).abs() < 5.0 && k.1.mitte[1].abs() <= 16.0 && matches!(&k.2, Some(Ok(m)) if nah(m.max, suv)));
    let (o, t) = (stelle(3, [40.0, 0.0, 40.0]), stelle(3, [-50.0, 0.0, 0.0]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    p.pruefe("Kugel in der MIP auf den anderen Herd gezogen: SUVmax 6", bis(10.0, || da(-50.0, 0.0, 6.0)).await, &r.kugeln());
    e.ziehe(LINKS, (t.0 + 8.0, t.1), (o.0 - t.0, o.1 - t.1)).await;
    p.pruefe("und zurück: SUVmax 10", bis(10.0, || da(40.0, 40.0, 10.0)).await, &r.kugeln());
    aktion("win.abgrenzung", "41");
    p.pruefe("Andere Abgrenzung wird neu gemessen", bis(10.0, || fertig(3)(&r.kugeln()) && a.abgrenzung(pet) != temnora::voi::Abgrenzung::Alles).await, &r.kugeln());
    // Strecke im CT: 80 mm quer, auch in PET und Fusion zu sehen, nicht in der MIP
    e.taste(gdk::Key::m).await;
    let (o, t) = (stelle(0, [-20.0, 40.0, z(0)]), stelle(0, [60.0, 40.0, z(0)]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    let l = a.strecken();
    p.pruefe("Strecke im CT misst 80 mm", l.len() == 1 && (l[0].mm() - 80.0).abs() < 1.5, &l);
    e.bewege(-10000.0, -10000.0).await;
    warte(300).await;
    foto(&f, bilder.as_ref(), "59-strecke-felder.png");
    let gruen = |q: (f64, f64)| {
        (-3..=3).any(|d| {
            let [r, g, b] = farbpunkt(&f, (q.0, q.1 + d as f64));
            g > 180 && g > r + 60 && g > b + 60
        })
    };
    for (i, da) in [(0, true), (1, true), (2, true), (3, false)] {
        p.pruefe(&format!("Strecke in Feld {i}: {da}"), gruen(stelle(i, [20.0, 40.0, z(0)])) == da, &farbpunkt(&f, stelle(i, [20.0, 40.0, z(0)])));
    }
    // Beim Ziehen geblättert: keine Strecke über zwei Schichten
    let o = stelle(0, [-20.0, -30.0, z(0)]);
    e.zeige_auf(o.0, o.1).await;
    e.knopf(LINKS, true).await;
    e.bewege(30.0, 0.0).await;
    e.rad(1).await;
    e.bewege(30.0, 0.0).await;
    e.knopf(LINKS, false).await;
    e.rad(-1).await;
    p.pruefe("Beim Ziehen geblättert: keine Strecke", a.strecken().len() == 1, &a.strecken());
    // Entf löscht nur, was im Feld unter dem Zeiger zu sehen ist
    let o = stelle(1, [0.0, 0.0, z(1)]);
    e.zeige_auf(o.0, o.1).await;
    e.taste(gdk::Key::Delete).await;
    let n = r.kugeln();
    p.pruefe("Entf löscht die Kugeln dieser Schicht, die andere bleibt", n.len() == 1 && (n[0].1.mitte[2] - 40.0).abs() < 4.0 && a.strecken().is_empty(), &n);
    e.mit_strg(gdk::Key::z).await;
    p.pruefe("Strg+Z holt alles zurück, mit Messwerten", bis(10.0, || fertig(3)(&r.kugeln())).await && a.strecken().len() == 1, &r.kugeln());
    e.mit_strg(gdk::Key::z).await;
    p.pruefe("Ein zweites Mal ändert nichts", r.kugeln().len() == 3 && a.strecken().len() == 1, &r.kugeln());
    e.zeige_auf(o.0, o.1).await;
    e.taste(gdk::Key::Delete).await;
    // Dieselbe Kugel im Einzelbild
    aktion("win.anordnung", "");
    warte(500).await;
    p.pruefe("Die Bildansicht kennt dieselbe Kugel", a.kugeln_von(pet) == [n[0].1], &a.kugeln_von(pet));
    let ct = h.serien().iter().position(|s| s.modalitaet == "CT").expect("CT da");
    a.aendere_kugeln(ct, |k| k.push(temnora::voi::Kugel { mitte: [-50.0, 0.0, 5.0], radius: 6.0 }));
    let liste = suche::<gtk::ListBox>(f.upcast_ref(), &|_| true).expect("Serienliste");
    liste.select_row(liste.row_at_index(ct as i32).as_ref());
    let hu = || a.zustand().kugeln.iter().any(|k| matches!(&k.1, Some(Ok(m)) if nah(m.mittel, 300.0)));
    p.pruefe("Schwelle für das PET stört Kugeln im CT nicht", bis(10.0, hu).await, &a.zustand().kugeln);
    // Drei Ebenen im PET: Die Kugel um (40; 0; 40) ist schon da
    aktion("win.abgrenzung", "alles");
    a.aendere_kugeln(pet, |k| *k = vec![temnora::voi::Kugel { mitte: [-50.0, 0.0, 0.0], radius: 20.0 }]);
    liste.select_row(liste.row_at_index(pet as i32).as_ref());
    warte(500).await;
    e.taste(gdk::Key::r).await;
    let m = h.mpr().clone();
    p.pruefe("Drei Ebenen da", bis(20.0, || m.zustand().fertig).await, &m.zustand());
    let mstelle = |ebene: usize, ort: [f64; 3]| {
        let q = m.stelle(ebene, ort).expect("Ebene da");
        let o = m.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    // Ohne Kugelwerkzeug auf die Läsion klicken, dann koronar am oberen Rand greifen
    e.taste(gdk::Key::w).await;
    let o = mstelle(0, [-50.0, 0.0, 0.0]);
    e.klick(o.0, o.1).await;
    bis(10.0, || m.zustand().fertig).await;
    let sechs = |radius: f64| {
        let k = a.kugel_ergebnisse();
        k.len() == 1 && (k[0].0.radius - radius).abs() < 1.5 && matches!(&k[0].1, Some(Ok(m)) if nah(m.max, 6.0))
    };
    p.pruefe("Kugel in den drei Ebenen gemessen", bis(10.0, || sechs(20.0)).await, &a.kugel_ergebnisse());
    e.taste(gdk::Key::k).await;
    let (o, t) = (mstelle(1, [-50.0, 0.0, 20.0]), mstelle(1, [-50.0, 0.0, 32.0]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    p.pruefe("Koronar am Rand vergrößert", bis(10.0, || sechs(32.0)).await, &a.kugel_ergebnisse());
    e.bewege(-10000.0, -10000.0).await;
    warte(300).await;
    foto(&f, bilder.as_ref(), "58-kugel-mpr.png");
    let (o, t) = (mstelle(0, [60.0, 40.0, 0.0]), mstelle(0, [72.0, 40.0, 0.0]));
    e.ziehe(LINKS, o, (t.0 - o.0, t.1 - o.1)).await;
    let zwei = || {
        let k = a.kugel_ergebnisse();
        k.len() == 2 && (k[1].0.mitte[0] - 60.0).abs() < 1.5 && (k[1].0.mitte[1] - 40.0).abs() < 1.5 && matches!(&k[1].1, Some(Ok(m)) if nah(m.max, 1.0))
    };
    p.pruefe("Neue Kugel in der axialen Ebene: Gewebe", bis(10.0, zwei).await, &a.kugel_ergebnisse());
    // Sagittale Strecke: 60 mm entlang der Längsachse
    e.taste(gdk::Key::m).await;
    let (von, nach) = (mstelle(2, [-50.0, 30.0, -20.0]), mstelle(2, [-50.0, 30.0, 40.0]));
    e.ziehe(LINKS, von, (nach.0 - von.0, nach.1 - von.1)).await;
    let l = a.strecken();
    p.pruefe("Strecke sagittal 60 mm", l.len() == 1 && (l[0].mm() - 60.0).abs() < 1.5 && l[0].enden.iter().all(|e| (e[0] + 50.0).abs() < 2.5), &l);
    e.zeige_auf(o.0, o.1).await;
    e.taste(gdk::Key::Delete).await;
    p.pruefe("Entf löscht, was in der axialen Ebene zu sehen ist", a.kugeln_von(pet).is_empty() && a.strecken().len() == 1, &a.kugeln_von(pet));
    // Dicke Schicht: Die Tiefe ist nicht zu sehen, das steht an der Zahl
    for dicke in ["20", "0"] {
        aktion("win.mpr-dicke", dicke);
        warte(300).await;
        bis(10.0, || m.zustand().fertig).await;
        let (von, nach) = (mstelle(0, [-20.0, 30.0, 0.0]), mstelle(0, [40.0, 30.0, 0.0]));
        e.ziehe(LINKS, von, (nach.0 - von.0, nach.1 - von.1)).await;
        let l = a.strecken();
        let gut = l.len() == 2 && (l[1].mm() - 60.0).abs() < 1.5 && l[1].text().ends_with("in der Projektion") == (dicke == "20");
        p.pruefe(&format!("Strecke in {dicke} mm dicker Schicht"), gut, &l);
        e.taste(gdk::Key::Delete).await;
    }
    // Zweimal gelöscht, zweimal zurück: das Letzte zuerst
    e.mit_strg(gdk::Key::z).await;
    let eins = a.strecken();
    e.mit_strg(gdk::Key::z).await;
    let l = a.strecken();
    p.pruefe("Strg+Z zweimal holt beide", eins.len() == 2 && !eins[1].projektion && l.len() == 3 && l[2].projektion, &l);
}

/// Mehrere Felder im Gleichlauf: PET (3 mm), CT (5 mm), Lungenserie (1,5 mm, umgekehrte Folge) und ein fremdes Bezugssystem
async fn ablauf_felder(h: Hauptfenster, daten: PathBuf, bilder: Option<PathBuf>, p: Rc<Pruefer>) {
    let f = h.fenster().clone();
    let a = h.ansicht().clone();
    let r = h.felder().clone();
    let z = || r.zustand();
    let mut ohne = daten.clone().into_os_string();
    ohne.push("-ohne");
    let ohne = PathBuf::from(ohne);
    let mut ordner = daten.into_os_string();
    ordner.push("-petct");
    let ordner = PathBuf::from(ordner);
    h.lade(vec![ordner.clone()]);
    p.pruefe("PET und drei CT laden", bis(20.0, || h.serien().len() == 4 && a.zustand().gezeigt == Some(a.zustand().index)).await, &h.serien().len());
    warte(500).await;
    let e = Eingabe::neu();
    e.taste(gdk::Key::Shift_L).await;
    warte(300).await;
    let stelle = |feld: usize, ort: [f64; 3]| {
        let q = r.stelle(feld, ort).expect("Feld da");
        let o = r.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    let tief = || z().iter().map(|f| f.tiefe).collect::<Vec<_>>();
    let serie = || z().iter().map(|f| f.serie).collect::<Vec<_>>();
    let fertig = || bis(15.0, || r.fertig());
    let hat = |i: usize, t: &str| z()[i].hinweise.iter().any(|h| h.contains(t));
    let aktion = |name: &str, w: Option<&str>| gtk::prelude::WidgetExt::activate_action(h.fenster(), name, w.map(|w| w.to_variant()).as_ref()).expect("Aktion");

    // CT neben PET
    e.taste(gdk::Key::b).await;
    p.pruefe("B zeigt CT und PET", fertig().await && serie() == [1, 0] && h.flaeche().as_deref() == Some("felder"), &z());
    p.pruefe("Beide beginnen auf der gezeigten Schicht", tief() == [Some(0.0), Some(0.0)], &tief());
    p.pruefe("Gekoppelt, gleiche mm je Bildpunkt", z().iter().all(|f| f.gekoppelt) && z()[0].je_mm == z()[1].je_mm, &z());
    let o = stelle(0, [40.0, 0.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(-8).await;
    p.pruefe("Rad im CT: 8 Schichten zu 5 mm kopfwärts, PET am selben Ort", fertig().await && tief() == [Some(40.0), Some(39.0)], &tief());
    let werte = || z().iter().map(|f| f.wert.clone().unwrap_or_default()).collect::<Vec<_>>();
    p.pruefe("Zeiger im CT: Läsion in beiden Feldern", werte() == ["100 HU", "SUV 10,00"], &werte());
    let o = stelle(1, [40.0, 0.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    p.pruefe("Zeiger im PET: Läsion in beiden Feldern", werte() == ["100 HU", "SUV 10,00"], &werte());
    foto(&f, bilder.as_ref(), "20-ct-pet.png");
    e.rad(1).await;
    p.pruefe("Rad im PET: 1 Schicht zu 3 mm fußwärts, CT folgt", fertig().await && tief() == [Some(35.0), Some(36.0)], &tief());
    e.rad(-1).await;
    p.pruefe("und zurück", fertig().await && tief() == [Some(40.0), Some(39.0)], &tief());
    e.klick(o.0, o.1).await;
    let q = z()[0].blick.punkt;
    p.pruefe("Klick im PET setzt das Kreuz in beiden", z()[0].blick == z()[1].blick && (q[0] - 40.0).abs() < 1.0 && q[1].abs() < 1.0, &z()[0].blick);
    let o = stelle(0, [-50.0, 0.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(8).await;
    p.pruefe("Zweite Läsion rechts im Patienten, links im Bild", fertig().await && werte() == ["300 HU", "SUV 6,00"] && o.0 < stelle(0, [0.0; 3]).0, &(tief(), werte()));

    // Zoom, Verschieben, Fenster
    let vor = z();
    e.mit_strg_rad(-3).await;
    let n = z();
    p.pruefe("Zoom gilt für beide", n[0].je_mm > vor[0].je_mm * 1.3 && n[0].je_mm == n[1].je_mm && n[0].blick == n[1].blick, &n);
    let q = stelle(0, [-50.0, 0.0, 0.0]);
    p.pruefe("Stelle unter dem Zeiger bleibt beim Zoomen", (q.0 - o.0).abs() < 1.5 && (q.1 - o.1).abs() < 1.5, &(o, q));
    let (vor0, vor1) = (stelle(0, [0.0; 3]), stelle(1, [0.0; 3]));
    e.taste_roh(gdk::Key::Control_L, true);
    warte(60).await;
    e.ziehe(MITTE, o, (40.0, 30.0)).await;
    e.taste_roh(gdk::Key::Control_L, false);
    warte(100).await;
    let (n0, n1) = (stelle(0, [0.0; 3]), stelle(1, [0.0; 3]));
    let um = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0 - 40.0).abs() < 2.0 && (b.1 - a.1 - 30.0).abs() < 2.0;
    p.pruefe("Verschieben gilt für beide", um(vor0, n0) && um(vor1, n1), &(vor0, n0, vor1, n1));
    let vor = z();
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    let n = z();
    let breite = |f: &temnora::felder::Feldzustand| f.fenster.map_or(f64::NAN, |x| x.breite);
    p.pruefe("Fenstern nur im CT", breite(&n[0]) > breite(&vor[0]) * 1.1 && n[1].fenster == vor[1].fenster && n[0].blick == vor[0].blick, &n);
    e.taste(gdk::Key::_0).await;
    p.pruefe("Taste 0: Vorgabe der Rolle", breite(&z()[0]) == 400.0, &z()[0].fenster);
    e.taste(gdk::Key::f).await;
    p.pruefe("F passt beide ein", z().iter().all(|f| f.blick.zoom == 1.0 && f.blick.mitte.is_none()), &z());

    // Rand: Das PET endet bei 91,5 mm, das CT bei 132,5 mm
    let o = stelle(0, [0.0; 3]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(-19).await;
    p.pruefe("Oberhalb des PET bleibt sein Feld leer, mit Hinweis", fertig().await && tief() == [Some(95.0), None] && hat(1, "keine Schicht") && !hat(0, "keine Schicht"), &z());
    foto(&f, bilder.as_ref(), "21-rand.png");
    e.rad(-20).await;
    p.pruefe("Am Ende des CT bleibt es stehen", fertig().await && tief() == [Some(130.0), None], &tief());
    e.rad(8).await;
    p.pruefe("Zurück im PET", fertig().await && tief() == [Some(90.0), Some(90.0)], &tief());

    // Kopplung lösen
    e.taste(gdk::Key::g).await;
    e.rad(4).await;
    p.pruefe("G löst: Nur das CT blättert", fertig().await && tief() == [Some(70.0), Some(90.0)] && z().iter().all(|f| !f.gekoppelt), &z());
    e.taste(gdk::Key::g).await;
    p.pruefe("G koppelt: PET springt zum aktiven CT", fertig().await && tief() == [Some(70.0), Some(69.0)] && z()[0].gekoppelt, &tief());

    e.taste(gdk::Key::g).await;
    let haken = |n: &str| h.fenster().action_state(n).and_then(|z| z.get::<bool>());
    p.pruefe("Haken im Menü weg", haken("kopplung") == Some(false), &haken("kopplung"));

    // Weichteil und Lunge aus derselben Serie, dann die eigene Lungenserie
    e.taste(gdk::Key::d).await;
    let fe = || z().iter().map(|f| f.fenster.map(|f| (f.mitte, f.breite))).collect::<Vec<_>>();
    p.pruefe("D zeigt das CT zweimal", fertig().await && serie() == [1, 1] && fe() == [Some((40.0, 400.0)), Some((-450.0, 1600.0))], &z());
    p.pruefe("Neue Anordnung ist gekoppelt, der Haken stimmt", haken("kopplung") == Some(true) && z()[0].gekoppelt, &haken("kopplung"));
    p.pruefe("Volumen nur einmal im Speicher", r.volumen().len() == 1, &r.volumen().len());
    p.pruefe("Lungenserie wird angeboten, nicht getauscht", r.lungenangebot().is_some_and(|l| (l.0, l.1) == (1, 2)), &r.lungenangebot());
    foto(&f, bilder.as_ref(), "22-ct-ct.png");
    aktion("win.feld-serie", Some("1:2"));
    p.pruefe("Lungenserie endet bei 60,75 mm", fertig().await && serie() == [1, 2] && tief() == [Some(70.0), None], &z());
    let o = stelle(0, [40.0, 0.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(6).await;
    p.pruefe("Umgekehrte Schichtfolge: gleicher Ort", fertig().await && tief() == [Some(40.0), Some(40.5)] && werte() == ["100 HU", "100 HU"], &(tief(), werte()));
    let o = stelle(1, [40.0, 0.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(1).await;
    p.pruefe("Rad nach unten ist auch dort fußwärts", fertig().await && tief() == [Some(40.0), Some(39.0)], &tief());

    // Anderes Bezugssystem über die Liste ins aktive Feld
    let zeile = mitte(&h.liste().row_at_index(3).expect("vierte Serie"), &f);
    // Der Weg vom rechten Feld zur Liste führt über das linke
    e.fahre(o, zeile).await;
    e.knopf(LINKS, true).await;
    e.knopf(LINKS, false).await;
    warte(250).await;
    p.pruefe("Klick in die Liste belegt das aktive Feld", fertig().await && serie() == [1, 3], &serie());
    p.pruefe("Fremdes Bezugssystem läuft nicht mit und sagt es", hat(1, "Kein gemeinsames Bezugssystem") && z().iter().all(|f| !f.gekoppelt), &z());
    let vor = tief();
    let o = stelle(0, [0.0; 3]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(2).await;
    p.pruefe("Nur das CT blättert", fertig().await && tief() == [Some(30.0), vor[1]], &(vor, tief()));
    p.pruefe("Kein Wert aus dem fremden Feld", z()[1].wert.is_none(), &z()[1].wert);
    foto(&f, bilder.as_ref(), "23-fremd.png");
    aktion("win.kopplung-erzwingen", None);
    p.pruefe("Von Hand gekoppelt, gekennzeichnet", fertig().await && tief() == [Some(30.0), Some(30.0)] && hat(0, "Von Hand") && hat(1, "Von Hand"), &z());

    p.pruefe("Haken für erzwungen", haken("kopplung-erzwingen") == Some(true), &haken("kopplung-erzwingen"));

    // Drei Felder, eigene Angaben, zurück
    aktion("win.anordnung", Some("ct-ct-pet"));
    p.pruefe("Danach nicht mehr erzwungen", haken("kopplung-erzwingen") == Some(false), &haken("kopplung-erzwingen"));
    p.pruefe("Drei Felder, Ort bleibt", fertig().await && serie() == [1, 1, 0] && tief() == [Some(30.0), Some(30.0), Some(30.0)] && !hat(0, "Von Hand"), &z());
    let o = stelle(0, [40.0, 0.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(-2).await;
    fertig().await;
    println!("        drei Felder zusammen gerechnet in {:.1} ms", r.dauer().as_secs_f64() * 1000.0);
    p.pruefe("Drei Felder zeigen die Läsion", werte() == ["100 HU", "100 HU", "SUV 10,00"], &werte());
    foto(&f, bilder.as_ref(), "24-drei.png");
    a.zeige_serie(0);
    a.setze_eigene(temnora::eigene::Eigene { gewicht: Some(140.0), ..Default::default() });
    p.pruefe("Eigene Angaben gelten im PET-Feld", bis(10.0, || r.fertig() && werte()[2] == "SUV 20,00").await && hat(2, temnora::ansicht::GEAENDERT) && !hat(0, temnora::ansicht::GEAENDERT), &z());
    a.setze_eigene(Default::default());
    fertig().await;
    aktion("win.anordnung", Some("ct-ct-pet"));
    let e1 = || a.zustand();
    p.pruefe("Zurück: Einzelbild mit Serie und Ort des aktiven Feldes", bis(5.0, || e1().gezeigt == Some(e1().index)).await && h.flaeche().as_deref() == Some("bild") && e1().serie == Some(1) && a.ort_des_bildes().is_some_and(|o| (o[2] - 40.0).abs() < 1e-6), &(e1(), a.ort_des_bildes()));
    p.pruefe("Felder geben ihre Bilder frei", r.ist_leer() && r.volumen().is_empty(), &r.volumen().len());

    // Verbessern im Einzelbild teilt es: links verbessert, rechts das Original
    let fassung = || z().iter().map(|f| f.fassung).collect::<Vec<_>>();
    a.setze_fenster(Some(temnora::bild::Fenster { mitte: 50.0, breite: 300.0 }));
    let t0 = std::time::Instant::now();
    e.taste(gdk::Key::e).await;
    p.pruefe("E im Einzelbild: links geglättet, rechts Original, dieselbe Serie", bis(40.0, || r.fertig() && fassung() == [1, 0]).await && serie() == [1, 1] && h.flaeche().as_deref() == Some("felder"), &z());
    println!("        compared after {:.1} s", t0.elapsed().as_secs_f64());
    p.pruefe("Gleiche Schicht und gleiches Fenster wie im Einzelbild, gekoppelt", tief() == [Some(40.0); 2] && fe() == [Some((50.0, 300.0)); 2] && z()[0].gekoppelt, &z());
    p.pruefe("Nur links steht, dass das Bild verändert ist", hat(0, "nur zur Ansicht") && !hat(1, "nur zur Ansicht"), &z());
    let o = stelle(0, [40.0, 0.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    p.pruefe("Messwert auf beiden Seiten vom Original", werte() == ["100 HU", "100 HU"], &werte());
    foto(&f, bilder.as_ref(), "25-vergleich.png");
    let o = stelle(1, [40.0, 0.0, 40.0]);
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    p.pruefe("Fenstern rechts gilt auch links", z()[0].fenster == z()[1].fenster && breite(&z()[0]) > 330.0, &fe());
    let neu = z()[0].fenster;
    e.rad(2).await;
    p.pruefe("Beide blättern zusammen", fertig().await && tief() == [Some(30.0); 2], &tief());
    e.taste(gdk::Key::c).await;
    p.pruefe("C dazu: links auch Kanten, rechts weiter Original", bis(20.0, || r.fertig() && fassung() == [4, 0]).await, &fassung());
    e.taste(gdk::Key::e).await;
    p.pruefe("Ohne E bleibt der Vergleich mit Kanten", bis(20.0, || r.fertig() && fassung() == [3, 0]).await, &fassung());
    e.taste(gdk::Key::c).await;
    p.pruefe("Alles aus: Einzelbild mit derselben Schicht und dem neuen Fenster", bis(5.0, || e1().gezeigt == Some(e1().index)).await && h.flaeche().as_deref() == Some("bild") && r.ist_leer() && a.ort_des_bildes().is_some_and(|o| (o[2] - 30.0).abs() < 1e-6) && e1().fenster == neu, &(e1(), neu));
    e.taste(gdk::Key::j).await;
    p.pruefe("Die PET-Taste teilt das CT nicht", h.flaeche().as_deref() == Some("bild"), &h.flaeche());
    e.taste(gdk::Key::j).await;
    // Nach dem Umweg über die drei Ebenen ist E schon an und öffnet trotzdem den Vergleich
    e.taste(gdk::Key::r).await;
    e.taste(gdk::Key::e).await;
    e.taste(gdk::Key::r).await;
    p.pruefe("Einzelbild trotz E aus den drei Ebenen", h.flaeche().as_deref() == Some("bild"), &h.flaeche());
    let t0 = std::time::Instant::now();
    e.taste(gdk::Key::e).await;
    p.pruefe("E öffnet den Vergleich", bis(60.0, || r.fertig() && fassung() == [1, 0]).await, &fassung());
    println!("        compared after {:.1} s", t0.elapsed().as_secs_f64());
    // Andere Serie aus der Liste: PET ohne eingeschalteten Filter steht allein
    h.liste().select_row(h.liste().row_at_index(0).as_ref());
    p.pruefe("Andere Serie beendet den Vergleich", bis(5.0, || h.flaeche().as_deref() == Some("bild") && e1().serie == Some(0) && e1().gezeigt == Some(e1().index)).await && r.ist_leer(), &e1());
    let dunkel = a.dunkelt();
    a.setze_fenster(Some(temnora::bild::Fenster { mitte: 5.0, breite: 6.0 }));
    e.taste(gdk::Key::j).await;
    p.pruefe("J teilt das PET", bis(40.0, || r.fertig() && fassung() == [1, 0]).await && serie() == [0, 0] && fe()[0] == fe()[1] && hat(0, "PET nur zur Ansicht"), &z());
    warte(300).await;
    foto(&f, bilder.as_ref(), "26-vergleich-pet.png");
    let o = stelle(0, [0.0; 3]);
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    let w = z()[0].fenster.expect("window");
    p.pruefe("Untere Grenze aus dem Einzelbild bleibt beim Ziehen", (w.unten() - 2.0).abs() < 1e-6 && w.oben() > 8.5, &w);
    // E ist noch an: Ein CT aus der Liste wird gleich wieder verglichen
    h.liste().select_row(h.liste().row_at_index(1).as_ref());
    p.pruefe("CT aus der Liste: gleich wieder im Vergleich", bis(20.0, || r.fertig() && serie() == [1, 1] && fassung() == [1, 0]).await, &z());
    // Seen from the file, not from a preset: the comparison waits until the single image knows its window
    p.pruefe("Fenster wie im Einzelbild, obwohl gerade erst geladen", z()[0].fenster.is_some() && z()[0].fenster == e1().fenster_anzeige && z()[1].fenster == e1().fenster_anzeige, &(fe(), e1().fenster_anzeige));
    h.liste().select_row(h.liste().row_at_index(0).as_ref());
    bis(20.0, || r.fertig() && serie() == [0, 0]).await;
    e.klick(stelle(0, [0.0; 3]).0, stelle(0, [0.0; 3]).1).await;
    e.taste(gdk::Key::j).await;
    p.pruefe("J aus: PET allein, Schwarz und Weiß wie vorher", h.flaeche().as_deref() == Some("bild") && a.dunkelt() == dunkel && e1().serie == Some(0), &(a.dunkelt(), dunkel, e1()));
    h.liste().select_row(h.liste().row_at_index(1).as_ref());
    warte(300).await;
    WidgetExt::activate_action(&f, "win.ct-glatt", Some(&"aus".to_variant())).expect("Aktion");
    p.pruefe("Danach alles wie aufgenommen", a.fassung() == Default::default() && h.flaeche().as_deref() == Some("bild"), &a.fassung());
    a.zeige_serie_bei(1, [0.0, 0.0, 40.0]);
    a.setze_fenster(None);
    warte(300).await;
    h.ansicht().grab_focus();
    e.taste(gdk::Key::b).await;
    fertig().await;
    e.taste(gdk::Key::r).await;
    p.pruefe("R wechselt zur MPR", h.flaeche().as_deref() == Some("mpr") && r.ist_leer(), &h.flaeche());
    let mp = h.mpr().clone();
    bis(10.0, || mp.zustand().fertig).await;
    let tiefe = mp.zustand().punkt[2];
    e.taste(gdk::Key::b).await;
    p.pruefe("und B mit demselben Ort zurück", fertig().await && h.flaeche().as_deref() == Some("felder") && z()[0].tiefe.is_some_and(|t| (t - tiefe).abs() <= 2.5), &(tiefe, z()));

    // Fusion
    e.taste(gdk::Key::u).await;
    p.pruefe("U zeigt CT, PET und Fusion", fertig().await && serie() == [1, 0, 1] && z()[2].auflage.is_some_and(|a| a.0 == 0 && a.1.is_some_and(|f| (f.mitte, f.breite) == (2.5, 5.0))) && r.volumen().len() == 2, &z());
    let vor = tief()[2].expect("Schicht");
    let o = stelle(2, [40.0, 0.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(((vor - 40.0) / 5.0).round() as i32).await;
    fertig().await;
    p.pruefe("Überlagert wird genau in der Ebene des CT", z()[2].auflage.is_some_and(|a| a.2 == Some(40.0)) && tief() == [Some(40.0), Some(39.0), Some(40.0)], &z());
    p.pruefe("Fusion zeigt beide Werte", werte()[2] == "100 HU\nSUV 10,00\n(interpoliert)", &werte());
    // Zeiger weg, damit nichts über den Prüfstellen liegt
    e.zeige_auf(100.0, 700.0).await;
    let punkte = || [[40.0, 0.0], [-100.0, 20.0], [0.0, 150.0]].map(|[x, y]| farbpunkt(&f, stelle(2, [x, y, 40.0])));
    let etwa = |a: [[i32; 3]; 3], b: [[i32; 3]; 3]| (0..3).all(|i| (0..3).all(|k| (a[i][k] - b[i][k]).abs() <= 2));
    // CT 100 HU: 166, 0 HU: 102, Luft: 0. PET SUV 10: weiß, SUV 1: 102/0/0, SUV 0: durchsichtig
    p.pruefe("Farben bei 50 %", etwa(punkte(), [[210, 210, 210], [102, 51, 51], [0, 0, 0]]), &punkte());
    foto(&f, bilder.as_ref(), "25-fusion.png");

    // PET-Rauschen mindern: gilt für PET und Überlagerung, nicht fürs CT, und Messwerte bleiben
    e.zeige_auf(o.0, o.1).await;
    let (vorher, ansicht) = (werte(), "PET nur zur Ansicht");
    p.pruefe("Zeiger auf der Läsion", vorher[2].contains("SUV 10,00"), &vorher);
    p.pruefe("PET ab Werk wie aufgenommen", !(0..3).any(|k| hat(k, "zur Ansicht")), &z());
    for (taste, wort) in [(gdk::Key::j, "Ansicht rauschgemindert"), (gdk::Key::J, "Ansicht stark rauschgemindert")] {
        e.taste(taste).await;
        if taste == gdk::Key::j {
            // Mitten in der Rechnung: Die CT-Taste darf das PET nicht aufhalten
            e.taste(gdk::Key::c).await;
            e.taste(gdk::Key::c).await;
        }
        p.pruefe(&format!("PET {wort}, auch in der Fusion"), bis(40.0, || r.fertig() && hat(1, wort) && hat(2, wort)).await && !hat(0, "zur Ansicht"), &z());
        p.pruefe("Werte unter dem Zeiger vom Original", werte() == vorher, &(&vorher, werte()));
    }
    warte(300).await;
    foto(&f, bilder.as_ref(), "26-pet-beruhigt.png");
    e.taste(gdk::Key::c).await;
    p.pruefe("CT-Kanten lassen das PET, wie es ist", bis(20.0, || r.fertig() && hat(0, "CT nur zur Ansicht Kanten") && hat(2, "CT nur zur Ansicht Kanten")).await && hat(1, ansicht) && hat(2, ansicht), &z());
    e.taste(gdk::Key::c).await;
    e.taste(gdk::Key::J).await;
    p.pruefe("Dieselbe Taste noch einmal: wieder alles Original", bis(5.0, || r.fertig() && !(0..3).any(|k| hat(k, "zur Ansicht"))).await && werte() == vorher, &z());
    e.zeige_auf(100.0, 700.0).await;
    aktion("win.deckkraft", Some("100"));
    warte(200).await;
    p.pruefe("Farben bei 100 %", etwa(punkte(), [[255, 255, 255], [102, 0, 0], [0, 0, 0]]), &punkte());
    e.taste(gdk::Key::minus).await;
    p.pruefe("Minus nimmt 10 % weg", (r.deckkraft() - 0.9).abs() < 1e-9, &r.deckkraft());
    aktion("win.deckkraft", Some("50"));
    let vor = z();
    let o = stelle(2, [-100.0, 20.0, 40.0]);
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    let n = z();
    let pet = |z: &temnora::felder::Feldzustand| z.auflage.and_then(|a| a.1).map_or(f64::NAN, |f| f.breite);
    p.pruefe("Fenstern in der Fusion gilt dem PET", pet(&n[2]) > pet(&vor[2]) * 1.1 && n[2].fenster == vor[2].fenster && n[1].fenster == vor[1].fenster, &n[2]);
    e.taste_roh(gdk::Key::Shift_L, true);
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    e.taste_roh(gdk::Key::Shift_L, false);
    warte(200).await;
    let m = z();
    p.pruefe("mit Umschalt dem CT", breite(&m[2]) > breite(&n[2]) * 1.1 && pet(&m[2]) == pet(&n[2]) && m[0].fenster == vor[0].fenster, &m[2]);
    e.taste(gdk::Key::_2).await;
    let k = z();
    p.pruefe("Ziffer gilt in der Fusion dem PET", pet(&k[2]) == 7.0 && k[2].fenster == m[2].fenster, &k[2]);
    e.taste(gdk::Key::_0).await;
    p.pruefe("Taste 0 setzt beide zurück", breite(&z()[2]) == 400.0 && pet(&z()[2]) == 5.0, &z()[2]);
    let o = stelle(1, [0.0, 0.0, 40.0]);
    e.klick(o.0, o.1).await;
    aktion("win.farbtabelle", Some("glut"));
    e.zeige_auf(100.0, 700.0).await;
    let farbe = farbpunkt(&f, stelle(1, [-100.0, 20.0, 40.0]));
    p.pruefe("Farbtabelle im PET-Feld: SUV 1 ist dunkelrot", farbe.iter().zip([102, 0, 0]).all(|(a, b)| (a - b).abs() <= 2), &farbe);
    foto(&f, bilder.as_ref(), "26-farbtabelle.png");
    let o = stelle(2, [0.0, 0.0, 40.0]);
    e.zeige_auf(o.0, o.1).await;
    e.rad(-11).await;
    p.pruefe("Ohne PET-Schicht nur das CT, mit Hinweis", fertig().await && tief()[2] == Some(95.0) && z()[2].auflage.is_some_and(|a| a.2.is_none()) && hat(2, "PET hat hier keine Schicht"), &z()[2]);
    e.rad(11).await;
    fertig().await;
    r.setze_serie(2, 2);
    p.pruefe("Beim CT-Wechsel verschwindet das PET sofort mit", !r.fertig() && tief()[2].is_none() && z()[2].auflage.is_some_and(|a| a.2.is_none()), &z()[2]);
    fertig().await;
    r.setze_serie(2, 3);
    p.pruefe("Fremdes Bezugssystem wird nie überlagert", fertig().await && z()[2].serie == 3 && z()[2].auflage.is_some_and(|a| a.2.is_none()) && hat(2, "Keine Überlagerung"), &z()[2]);
    aktion("win.kopplung-erzwingen", None);
    p.pruefe("auch nicht nach Koppeln von Hand", fertig().await && z()[2].auflage.is_some_and(|a| a.2.is_none()) && hat(2, "Keine Überlagerung"), &z()[2]);
    r.setze_serie(2, 1);
    fertig().await;
    aktion("win.anordnung", Some("fusion-gross"));
    fertig().await;
    warte(300).await;
    foto(&f, bilder.as_ref(), "27-fusion-gross.png");
    let g = z();
    p.pruefe("Große Fusion mit CT und PET", g.len() == 3 && g[0].auflage.is_some_and(|a| a.2.is_some()) && g[1].je_mm == g[2].je_mm && g[0].je_mm > g[1].je_mm * 1.7, &g);
    // Klick im kleinen PET trifft im großen Feld dieselbe Stelle
    let o = stelle(2, [-50.0, 0.0, 0.0]);
    e.klick(o.0, o.1).await;
    let q = z()[0].blick.punkt;
    p.pruefe("Klick im kleinen Feld gilt im großen", (q[0] + 50.0).abs() < 1.0 && q[1].abs() < 1.0, &q);
    aktion("win.anordnung", Some("ct-pet"));
    fertig().await;

    // Fenster aus CT und PET gelten sofort in der Fusion, umgekehrt nicht
    e.taste(gdk::Key::u).await;
    aktion("win.anordnung", Some("fusion"));
    if r.zustand().len() != 3 || z()[2].auflage.is_none() {
        aktion("win.anordnung", Some("fusion"));
    }
    fertig().await;
    let o = stelle(0, [-100.0, 20.0, 0.0]);
    e.ziehe(LINKS, o, (60.0, 20.0)).await;
    p.pruefe("CT-Fenster gilt auch in der Fusion", breite(&z()[0]) > 440.0 && z()[2].fenster == z()[0].fenster && pet(&z()[2]) == 5.0, &z());
    let o = stelle(1, [-100.0, 20.0, 0.0]);
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    p.pruefe("PET-Fenster gilt auch in der Fusion", breite(&z()[1]) > 5.5 && z()[1].fenster.is_some_and(|f| f.unten().abs() < 1e-9) && z()[2].auflage.and_then(|a| a.1) == z()[1].fenster, &z());
    let o = stelle(2, [-100.0, 20.0, 0.0]);
    let vor = z();
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    p.pruefe("Fenstern in der Fusion lässt das PET-Feld stehen", pet(&z()[2]) > pet(&vor[2]) * 1.1 && z()[1].fenster == vor[1].fenster, &z());

    // Klick auf Beschriftung und Skala öffnet die Auswahl
    let fleck = |feld: usize, auflage: bool, letzter: bool| {
        let alle: Vec<_> = r.flecken().into_iter().filter(|k| k.0 == feld && k.1 == auflage).map(|k| k.2).collect();
        let q = if letzter { *alle.last().expect("Fleck") } else { alle[0] };
        let o = r.compute_point(&f, &gtk::graphene::Point::new(q.0 as f32, q.1 as f32)).expect("im Fenster");
        (o.x() as f64, o.y() as f64)
    };
    // Erster Knopf im offenen Menü, dessen Text so beginnt
    let waehle = |text: &str| {
        fn suche(w: &gtk::Widget, text: &str) -> Option<gtk::Button> {
            if let Some(b) = w.downcast_ref::<gtk::Button>()
                && hat_text(w, text)
            {
                return Some(b.clone());
            }
            std::iter::successors(w.first_child(), |k| k.next_sibling()).find_map(|k| suche(&k, text))
        }
        fn hat_text(w: &gtk::Widget, text: &str) -> bool {
            w.downcast_ref::<gtk::Label>().is_some_and(|l| l.text().starts_with(text)) || std::iter::successors(w.first_child(), |k| k.next_sibling()).any(|k| hat_text(&k, text))
        }
        suche(r.upcast_ref(), text).inspect(|b| b.emit_clicked()).is_some()
    };
    let punkt = z()[0].blick;
    for (text, soll) in [("Knochen", (400.0, 1800.0)), ("Lunge", (-450.0, 1600.0)), ("Gefäße", (200.0, 600.0)), ("Leber", (30.0, 150.0)), ("Weichteil", (40.0, 400.0))] {
        let o = fleck(0, false, true);
        e.klick(o.0, o.1).await;
        if text == "Knochen" {
            menuefoto(r.upcast_ref(), bilder.as_ref(), "31-ct-auswahl.png");
        }
        let da = waehle(text);
        warte(300).await;
        p.pruefe(&format!("Klick aufs CT-Fenster: {text}, auch in der Fusion"), da && [0, 2].iter().all(|k| z()[*k].fenster.map(|f| (f.mitte, f.breite)) == Some(soll)), &z());
    }
    let o = fleck(1, false, true);
    e.klick(o.0, o.1).await;
    let da = waehle("SUV 0 bis 10");
    warte(300).await;
    p.pruefe("Klick auf die SUV-Skala: 0 bis 10, auch in der Fusion", da && breite(&z()[1]) == 10.0 && pet(&z()[2]) == 10.0, &z());
    for (t, bis) in [(gdk::Key::F5, 3.0), (gdk::Key::F6, 5.0), (gdk::Key::F7, 10.0), (gdk::Key::F8, 15.0)] {
        e.taste(t).await;
        p.pruefe("F5 bis F8 im PET", z()[1].fenster == Some(temnora::bild::Fenster::bis(bis)) && pet(&z()[2]) == bis, &(t.name(), z()));
    }
    // Untere Grenze von Hand; beim Ziehen bleibt sie dann stehen
    e.taste(gdk::Key::h).await;
    warte(400).await;
    if let [von, _] = &eingaben(r.upcast_ref())[..] {
        von.grab_focus();
        e.mit_strg(gdk::Key::a).await;
        e.taste(gdk::Key::_2).await;
        e.taste(gdk::Key::Return).await;
        warte(400).await;
    }
    let grenzen = |k: usize| z()[k].fenster.map(|f| (f.unten(), f.oben()));
    p.pruefe("Untere Grenze von Hand: SUV 2 bis 15", grenzen(1) == Some((2.0, 15.0)) && z()[2].auflage.and_then(|a| a.1) == z()[1].fenster, &z());
    let o = stelle(1, [-100.0, 20.0, 0.0]);
    e.ziehe(LINKS, o, (40.0, 0.0)).await;
    p.pruefe("Ziehen verschiebt nur die obere", grenzen(1).is_some_and(|(u, o)| (u - 2.0).abs() < 1e-9 && o > 16.0), &grenzen(1));
    e.taste(gdk::Key::F7).await;
    let o = fleck(2, true, false);
    e.klick(o.0, o.1).await;
    menuefoto(r.upcast_ref(), bilder.as_ref(), "32-farben.png");
    let da = waehle("Hot Metal Blue");
    warte(300).await;
    p.pruefe("Klick auf die Skala der Fusion: Farbtabelle", da && z()[2].farbe == temnora::farbe::Farbe::Stahl && z()[1].farbe == temnora::farbe::Farbe::Grau, &z());
    p.pruefe("Die Auswahl versetzt das Kreuz nicht", z()[0].blick == punkt, &z()[0].blick);
    e.zeige_auf(100.0, 700.0).await;
    foto(&f, bilder.as_ref(), "33-hot-metal-blue.png");

    // Doppelklick: ein Feld ganz groß und wieder zurück
    let vor = z();
    let o = stelle(1, [-60.0, 30.0, 0.0]);
    e.doppelklick(o.0, o.1).await;
    let n = z();
    p.pruefe("Doppelklick zeigt das PET allein auf dem ganzen Monitor", r.gross() == Some(1) && r.width() == 1400 && r.height() == 900 && f.is_fullscreen() && n[1].je_mm > vor[1].je_mm * 1.5, &(r.gross(), r.width(), r.height()));
    p.pruefe("und versetzt das Kreuz nicht", n[1].blick == vor[1].blick && fertig().await && n.iter().zip(&vor).all(|(a, b)| a.fenster == b.fenster && a.auflage == b.auflage), &n[1].blick);
    foto(&f, bilder.as_ref(), "34-gross.png");
    // Über den Rand des Körpers: weich gibt es Zwischenstufen, mit N nur die beiden gemessenen
    e.taste(gdk::Key::F5).await;
    let stufen = || {
        let (a, b) = (stelle(1, [130.0, 0.0, 0.0]), stelle(1, [190.0, 0.0, 0.0]));
        let mut v: Vec<i32> = (0..60).map(|k| farbpunkt(&f, (a.0 + (b.0 - a.0) * k as f64 / 60.0, a.1))[0]).collect();
        v.sort();
        v.dedup();
        v.len()
    };
    let weich = stufen();
    foto(&f, bilder.as_ref(), "35-weich.png");
    e.taste(gdk::Key::n).await;
    let hart = stufen();
    e.taste(gdk::Key::n).await;
    p.pruefe("PET im Vollbild weich, mit N in einzelnen Bildpunkten", weich >= 6 && hart <= 3, &(weich, hart));
    if let Some(alt) = vor[1].fenster {
        r.setze_fenster("PT", alt);
    }
    let o = stelle(1, [-60.0, 30.0, 0.0]);
    e.doppelklick(o.0, o.1).await;
    p.pruefe("Zweiter Doppelklick: alles wie zuvor", r.gross().is_none() && r.width() < 1400 && z().iter().zip(&vor).all(|(a, b)| a.je_mm == b.je_mm && a.blick == b.blick && a.fenster == b.fenster && a.auflage == b.auflage), &(r.gross(), r.width(), z()));
    let o = stelle(0, [-60.0, 30.0, 0.0]);
    e.doppelklick(o.0, o.1).await;
    let gross = r.gross();
    e.taste(gdk::Key::Escape).await;
    warte(400).await;
    p.pruefe("Escape beendet die große Ansicht", gross == Some(0) && r.gross().is_none(), &(gross, r.gross()));

    // Das CT bleibt bei starker Vergrößerung ebenfalls weich
    let o = stelle(0, [-20.0, 108.0, 0.0]);
    e.zeige_auf(o.0, o.1).await;
    e.taste(gdk::Key::F6).await;
    e.mit_strg_rad(-18).await;
    warte(300).await;
    let stufen = || {
        let o = stelle(0, [-20.0, 108.0, 0.0]);
        let mut v: Vec<i32> = (-60..60).map(|k| farbpunkt(&f, (o.0 + 30.0, o.1 + k as f64))[0]).collect();
        v.sort();
        v.dedup();
        v.len()
    };
    let weich = stufen();
    foto(&f, bilder.as_ref(), "36-ct-weich.png");
    e.taste(gdk::Key::n).await;
    let hart = stufen();
    e.taste(gdk::Key::n).await;
    p.pruefe("CT stark vergrößert weich, mit N in einzelnen Bildpunkten", weich >= 2 * hart && hart >= 2, &(weich, hart, z()[0].blick.zoom));
    e.taste(gdk::Key::F5).await;
    e.taste(gdk::Key::f).await;
    fertig().await;

    // Klicken, halten und ziehen
    let vor = tief()[0].expect("Schicht");
    let o = stelle(0, [-100.0, 20.0, 0.0]);
    e.taste(gdk::Key::s).await;
    e.ziehe(LINKS, o, (0.0, 60.0)).await;
    fertig().await;
    let n = tief()[0].expect("Schicht");
    p.pruefe("Blättern mit gehaltener Taste: nach unten fußwärts, 60 Punkte sind mehrere Schichten", n <= vor - 25.0 && z()[2].tiefe == Some(n), &(vor, n));
    e.ziehe(LINKS, o, (0.0, -60.0)).await;
    fertig().await;
    e.taste(gdk::Key::s).await;
    p.pruefe("S noch einmal: zurück zum Fenstern", a.werkzeug() == temnora::ansicht::Werkzeug::Fenstern, &a.werkzeug());
    p.pruefe("und zurück", (tief()[0].unwrap() - vor).abs() <= 5.0, &(vor, tief()));
    e.taste(gdk::Key::w).await;
    let ct_fenster = z()[0].fenster;
    e.taste_roh(gdk::Key::Control_L, true);
    warte(60).await;
    e.ziehe(LINKS, o, (0.0, 60.0)).await;
    e.taste_roh(gdk::Key::Control_L, false);
    warte(200).await;
    fertig().await;
    p.pruefe("Strg und ziehen blättert auch beim Fenstern", tief()[0].unwrap() <= vor - 20.0 && z()[0].fenster == ct_fenster, &(vor, tief(), z()[0].fenster));

    // Mittlere Taste blättert, noch einmal F zeigt die ganze Aufnahme
    let o = stelle(0, [-100.0, 20.0, 0.0]);
    let vor = tief()[0].unwrap();
    e.ziehe(MITTE, o, (0.0, 60.0)).await;
    fertig().await;
    p.pruefe("Mittlere Taste blättert in den Feldern", tief()[0].unwrap() < vor - 20.0, &(vor, tief()));
    e.taste(gdk::Key::f).await;
    if z()[0].blick.mitte.is_some() {
        e.taste(gdk::Key::f).await;
    }
    let nah = z();
    foto(&f, bilder.as_ref(), "37-eingepasst.png");
    e.taste(gdk::Key::f).await;
    let ganz = z();
    p.pruefe("F zeigt den Körper, noch einmal die ganze Aufnahme", nah[0].blick.mitte.is_none() && ganz[0].je_mm < nah[0].je_mm * 0.95 && ganz[1].je_mm == ganz[0].je_mm, &(nah[0].je_mm, ganz[0].je_mm));
    e.taste(gdk::Key::f).await;
    p.pruefe("und wieder den Körper", z()[0].je_mm == nah[0].je_mm, &z()[0].je_mm);

    // Serie aus der Liste auf ein Feld ziehen: Zeile 3 ist das CT der Lunge, Zeile 1 das PET
    let ablage = |von: f64, nach: (f64, f64)| {
        let e = &e;
        async move {
            e.zeige_auf(150.0, von).await;
            e.knopf(LINKS, true).await;
            for _ in 0..20 {
                e.bewege((nach.0 - 150.0) / 20.0, (nach.1 - von) / 20.0).await;
            }
            warte(200).await;
            e.knopf(LINKS, false).await;
            warte(400).await;
        }
    };
    let vor = serie();
    ablage(296.0, stelle(1, [0.0; 3])).await;
    fertig().await;
    p.pruefe("Serie aus der Liste ins zweite Feld gezogen", serie() == [vor[0], 2, vor[2]], &serie());
    ablage(140.0, stelle(1, [0.0; 3])).await;
    fertig().await;
    p.pruefe("und das PET wieder zurück", serie() == [vor[0], 0, vor[2]], &serie());

    // Drehbare MIP: Läsionen mit SUV 10 bei (40; 0; 40) und SUV 6 bei (-50; 0; 0)
    e.taste(gdk::Key::a).await;
    p.pruefe("A zeigt CT, PET, Fusion und MIP", fertig().await && serie() == [1, 0, 1, 0] && r.volumen().len() == 2 && r.winkel() == Some(0.0), &z());
    let rot = [40.0, 0.0, 40.0];
    let o = stelle(3, rot);
    p.pruefe("Von vorn: links im Patienten ist rechts, Kopf oben", o.0 > stelle(3, [0.0; 3]).0 && o.1 < stelle(3, [40.0, 0.0, 0.0]).1, &o);
    e.zeige_auf(o.0, o.1).await;
    p.pruefe("Zeiger in der MIP: SUV 10, die Schichten nennen keinen Wert", werte() == ["", "", "", "SUV 10,00"], &werte());
    let vor = z();
    e.knopf(LINKS, true).await;
    e.knopf(LINKS, false).await;
    fertig().await;
    let q = z()[0].blick.punkt;
    let weit = (0..3).map(|k| (q[k] - rot[k]).powi(2)).sum::<f64>().sqrt();
    p.pruefe("Klick in der MIP springt überall in die Läsion", weit <= 15.0 && z().iter().all(|f| f.blick.punkt == q) && tief()[0].is_some_and(|t| (t - q[2]).abs() <= 2.5), &(q, tief()));
    p.pruefe("Ausschnitt der anderen Felder bleibt", (0..4).all(|k| z()[k].je_mm == vor[k].je_mm), &z());
    foto(&f, bilder.as_ref(), "28-alles.png");
    // Solange das neue Bild rechnet, gehören Winkel, Lage und Wert noch zum alten
    e.zeige_auf(o.0, o.1).await;
    r.blaettere(3, 10.0);
    p.pruefe("Beim Drehen passt die Beschriftung immer zum gezeigten Bild", !r.fertig() && r.winkel() == Some(0.0) && stelle(3, rot) == o && werte()[3] == "SUV 10,00", &(r.winkel(), stelle(3, rot), o, werte()));
    fertig().await;
    p.pruefe("Danach gilt der neue Winkel", r.winkel() == Some(60.0) && stelle(3, rot) != o, &r.winkel());
    r.blaettere(3, -10.0);
    fertig().await;
    for (grad, quer) in [(90.0, 0.0), (180.0, -1.0), (270.0, 0.0)] {
        e.rad(15).await;
        fertig().await;
        let o = stelle(3, rot);
        let x = o.0 - stelle(3, [0.0; 3]).0;
        e.zeige_auf(o.0, o.1).await;
        p.pruefe(&format!("MIP bei {grad}°: Läsion an der richtigen Stelle"), r.winkel() == Some(grad) && werte()[3] == "SUV 10,00" && (if quer == 0.0 { x.abs() < 1.0 } else { x < -10.0 }), &(r.winkel(), x, werte()));
        if grad == 180.0 {
            foto(&f, bilder.as_ref(), "29-mip-hinten.png");
        }
    }
    e.rad(15).await;
    p.pruefe("Voller Umlauf", fertig().await && r.winkel() == Some(0.0), &r.winkel());
    let vor = z();
    e.mit_strg_rad(-2).await;
    p.pruefe("Zoom nur in der MIP", z()[3].je_mm > vor[3].je_mm * 1.2 && z()[0].je_mm == vor[0].je_mm, &z());
    e.taste(gdk::Key::f).await;
    e.taste_roh(gdk::Key::Shift_L, true);
    warte(60).await;
    e.ziehe(LINKS, o, (40.0, 0.0)).await;
    e.taste_roh(gdk::Key::Shift_L, false);
    warte(200).await;
    p.pruefe("Umschalt und nach rechts ziehen dreht die Vorderseite nach rechts", r.winkel() == Some(340.0), &r.winkel());
    let vor = z();
    e.ziehe(LINKS, o, (60.0, 0.0)).await;
    let w0 = r.winkel();
    let o = stelle(3, [0.0; 3]);
    e.taste_roh(gdk::Key::Control_L, true);
    warte(60).await;
    e.ziehe(LINKS, o, (0.0, 60.0)).await;
    e.taste_roh(gdk::Key::Control_L, false);
    warte(200).await;
    p.pruefe("Strg und senkrecht ziehen dreht die MIP nicht", r.winkel() == w0, &(w0, r.winkel()));
    p.pruefe("Fenstern dreht nicht und gilt nur der MIP", r.winkel() == Some(340.0) && breite(&z()[3]) > breite(&vor[3]) * 1.1 && z()[1].fenster == vor[1].fenster, &z()[3]);
    e.taste(gdk::Key::x).await;
    warte(1000).await;
    let w1 = r.winkel();
    e.taste(gdk::Key::x).await;
    fertig().await;
    let w2 = r.winkel();
    warte(500).await;
    p.pruefe("X dreht von selbst und hält wieder an", w1 != Some(340.0) && r.winkel() == w2, &(w1, w2, r.winkel()));
    e.rad(1).await;
    fertig().await;
    p.pruefe("Das Rad rastet auf 6° ein", r.winkel().is_some_and(|w| w % 6.0 == 0.0), &r.winkel());
    e.taste(gdk::Key::f).await;
    fertig().await;
    p.pruefe("F zeigt die MIP wieder von vorn", r.winkel() == Some(0.0), &r.winkel());
    // Entkoppeln, CT anders zoomen, mit dem Zeiger auf der MIP wieder koppeln
    r.kopple();
    let c = stelle(0, [0.0; 3]);
    e.zeige_auf(c.0, c.1).await;
    e.mit_strg_rad(-2).await;
    let getrennt = z();
    let c = stelle(3, [0.0; 3]);
    e.zeige_auf(c.0, c.1).await;
    r.kopple();
    fertig().await;
    let k = z();
    p.pruefe("Koppeln von der MIP aus gleicht die Schichten an", getrennt[0].je_mm > getrennt[1].je_mm * 1.2 && (k[0].je_mm - k[1].je_mm).abs() < 1e-9 && k[3].je_mm == getrennt[3].je_mm, &k);
    r.setze_serie(1, 1);
    r.setze_serie(1, 0);
    fertig().await;
    p.pruefe("Neue Serie übernimmt den Ausschnitt der Schichten, nicht der MIP", (z()[1].je_mm - k[0].je_mm).abs() < 1e-9 && z()[3].je_mm == k[3].je_mm, &z());
    e.taste(gdk::Key::x).await;
    // Anordnung bei gehaltener Maustaste wechseln: Das Ziehen gilt nicht mehr
    let o = stelle(3, [0.0; 3]);
    e.zeige_auf(o.0, o.1).await;
    e.knopf(LINKS, true).await;
    e.bewege(20.0, 0.0).await;
    aktion("win.anordnung", Some("ct-pet"));
    fertig().await;
    let vor = z();
    e.bewege(-40.0, 0.0).await;
    e.knopf(LINKS, false).await;
    warte(200).await;
    p.pruefe("Ziehen endet mit der alten Anordnung", z().len() == 2 && z()[0].fenster == vor[0].fenster && z()[1].fenster == vor[1].fenster && z()[0].blick == vor[0].blick, &z());
    p.pruefe("Ohne MIP kein Film", !r.film(), &r.winkel());

    // Neue Bilder in derselben Anordnung: Das PET hat kein Gewicht, und die Bildfelder haben verschiedene Mitten
    let vorher = h.serien();
    h.lade(vec![ohne]);
    bis(20.0, || !std::sync::Arc::ptr_eq(&vorher, &h.serien())).await;
    fertig().await;
    let q = z()[0].blick.punkt;
    p.pruefe("Neue Bilder: ein Kreuz in der Bildmitte für beide", serie() == [1, 0] && z()[0].blick == z()[1].blick && (q[0].hypot(q[1]) < 0.1 || (q[0] - 10.0).hypot(q[1] + 6.0) < 0.1), &z());
    p.pruefe("Ohne Gewicht kein SUV", hat(1, "Kein SUV"), &z()[1]);
    a.zeige_serie(0);
    let o = stelle(1, [0.0; 3]);
    e.ziehe(LINKS, o, (100.0, 0.0)).await;
    let ohne_suv = z()[1].fenster;
    a.setze_eigene(temnora::eigene::Eigene { gewicht: Some(70.0), ..Default::default() });
    p.pruefe("Mit Gewicht: SUV und sein Fenster, nicht das alte in Bq/ml", bis(10.0, || r.fertig() && werte()[1] == "SUV 1,00").await && fe()[1] == Some((2.5, 5.0)), &(ohne_suv, z()));
    aktion("win.fenster-pet", Some("0 7"));
    let mit = fe()[1];
    a.setze_eigene(Default::default());
    p.pruefe("Zurück: SUV-Fenster gilt nicht für Bq/ml", bis(10.0, || r.fertig() && werte()[1].contains("Bq/ml")).await && mit != Some((2.5, 5.0)) && fe()[1].is_some_and(|f| f.1 > 1000.0), &(mit, z()));

    // Ziehen aus der Liste ins Einzelbild
    aktion("win.anordnung", Some(""));
    warte(500).await;
    let vor = a.serie();
    if r.zustand().is_empty() {
        ablage(296.0, (900.0, 500.0)).await;
    }
    p.pruefe("Serie ins Einzelbild gezogen", vor != Some(2) && a.serie() == Some(2), &(vor, a.serie(), r.zustand().len()));

    // Freigabe beim Schließen
    let zweites = Hauptfenster::neu(&f.application().and_downcast::<adw::Application>().expect("Anwendung"));
    zweites.fenster().present();
    zweites.lade(vec![ordner]);
    bis(10.0, || !zweites.serien().is_empty()).await;
    gtk::prelude::WidgetExt::activate_action(zweites.fenster(), "win.anordnung", Some(&"ct-pet".to_variant())).expect("Aktion");
    p.pruefe("Zweites Fenster mit eigenen Feldern", bis(10.0, || zweites.felder().fertig()).await, &zweites.felder().zustand());
    // Das erste Fenster hält dieselben Bilder nicht: Es hat den Ordner selbst eingelesen
    let (serien, volumen) = (std::sync::Arc::downgrade(&zweites.serien()), zweites.felder().volumen());
    zweites.fenster().close();
    drop(zweites);
    p.pruefe("Geschlossen: Bilder und Volumen frei", bis(5.0, || serien.upgrade().is_none() && volumen.len() == 2 && volumen.iter().all(|v| v.upgrade().is_none())).await, &serien.strong_count());
}

fn main() -> glib::ExitCode {
    let a: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // Schutz: nie in der echten Sitzung den Mauszeiger übernehmen
    assert!(std::env::var("TEMNORA_ISOLIERT").is_ok_and(|v| v == "ja"), "Nur in einer isolierten Sitzung starten (TEMNORA_ISOLIERT=ja)");
    assert!(a.first().is_some_and(|p| Path::new(p).is_dir()), "Ordner mit Testbildern angeben");
    let app = adw::Application::builder().application_id("io.github.Styx85.TemnoraTest").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let p = Rc::new(Pruefer { gut: Cell::new(0), schlecht: Cell::new(0) });
    let q = p.clone();
    app.connect_activate(move |app| {
        let h = Hauptfenster::neu(app);
        h.fenster().fullscreen();
        h.fenster().present();
        let (app, a, q) = (app.clone(), a.clone(), q.clone());
        glib::spawn_future_local(async move {
            match std::env::var("TEMNORA_ABLAUF").as_deref() {
                Ok("felder") => ablauf_felder(h, a[0].clone(), a.get(1).cloned(), q).await,
                Ok("kugeln") => ablauf_kugeln(h, a[0].clone(), a.get(1).cloned(), q).await,
                Ok("einstellungen") => ablauf_einstellungen(h, a[0].clone(), a.get(1).cloned(), q).await,
                _ => ablauf(h, a[0].clone(), a.get(1).cloned(), q).await,
            }
            app.quit();
        });
    });
    app.run_with_args::<&str>(&[]);
    println!("{} gut, {} schlecht", p.gut.get(), p.schlecht.get());
    if p.schlecht.get() == 0 && p.gut.get() > 0 { glib::ExitCode::SUCCESS } else { glib::ExitCode::FAILURE }
}
