//! Die Bildfläche: zeigt ein Schnittbild, blättert, fenstert, zoomt und misst.
use crate::belegung::{self, Rad, Zug};
use crate::ctbild::Wunsch;
use crate::farbe::Farbe;
use crate::bild::{Bild, Fenster, Kennlinie, helligkeit};
use crate::eigene::Eigene;
use crate::lader::{Lader, Schluessel};
use crate::drehung::{Abbildung, Drehung};
use crate::messen::{Ergebnis, Form, Messung};
use crate::modell::Serie;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk, pango};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) mod kugeln;

type Punkt = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Werkzeug {
    #[default]
    Fenstern,
    Verschieben,
    /// Klicken, halten und senkrecht ziehen
    Blaettern,
    Messen,
    Ellipse,
    Rechteck,
    /// Erst einen Schenkel ziehen, dann das Ende des zweiten anklicken
    Winkel,
    Kugel,
}

impl Werkzeug {
    /// Geht noch nur im Einzelbild
    pub fn misst(self) -> bool {
        matches!(self, Werkzeug::Messen | Werkzeug::Ellipse | Werkzeug::Rechteck | Werkzeug::Winkel | Werkzeug::Kugel)
    }

    fn form(self) -> Form {
        match self {
            Werkzeug::Ellipse => Form::Ellipse,
            Werkzeug::Rechteck => Form::Rechteck,
            Werkzeug::Winkel => Form::Winkel,
            _ => Form::Strecke,
        }
    }
}

/// Ein Radschritt fenstert wie so viele Bildpunkte Ziehen
pub(crate) const RADWEG: f64 = 12.0;

/// Bildpunkte je Bild beim Blättern mit gehaltener Taste: Knapp drei Viertel der Höhe reichen für die ganze Serie
pub(crate) fn ziehweg(bilder: f64, hoehe: f64) -> f64 {
    (hoehe * 0.7 / bilder.max(1.0)).clamp(0.5, 12.0)
}

/// Obergrenze für entpackte Bilder im Speicher
const SPEICHER: usize = 1500 << 20;
/// Steht an jedem SUV, solange eigene Angaben gelten
pub const GEAENDERT: &str = "SUV mit geänderten Angaben";
/// Anfangsfenster für PET in SUV
pub(crate) fn pet_fenster() -> Fenster {
    belegung::mit(|b| b.start.pet)
}

#[derive(Default)]
struct Geloescht {
    kugeln: Vec<(usize, crate::voi::Kugel)>,
    strecken: Vec<crate::strecken::Strecke>,
    messungen: Vec<(Schluessel, Messung)>,
}

pub struct Innen {
    lader: OnceCell<Lader>,
    serien: RefCell<Arc<Vec<Serie>>>,
    serie: Cell<Option<usize>>,
    index: Cell<usize>,
    bild: RefCell<Option<Arc<Bild>>>,
    /// Bild, zu dem `bild` und `textur` gehören
    gezeigt: Cell<Option<Schluessel>>,
    fehler: RefCell<Option<String>>,
    /// Gilt für alles Geladene, z. B. fehlende Bilder; steht immer im Bild
    warnung: RefCell<Option<String>>,
    textur: RefCell<Option<gdk::Texture>>,
    /// Um so viel feiner ist `textur` gerechnet
    feinheit: Cell<usize>,
    /// Weich vergrößern statt einzelne Bildpunkte zu zeigen
    weich: Cell<bool>,
    /// Vom Benutzer eingestelltes Fenster, gilt für die ganze Serie; in SUV, wenn es einen gibt, sonst in Messwerten
    eigenes: Cell<Option<Fenster>>,
    /// Aus dem Bildinhalt berechnet, falls die Datei keins vorgibt; bei Schichten für die ganze Serie gleich
    berechnet: Cell<Option<Fenster>>,
    umkehren: Cell<bool>,
    farbe: Cell<Farbe>,
    fassung: Cell<Wunsch>,
    /// Umgekehrte Farbtabelle; `umkehren` gilt nur für Grau
    farbe_umgekehrt: Cell<bool>,
    zoom: Cell<f64>,
    versatz: Cell<Punkt>,
    /// Gedrehte und gespiegelte Serien
    drehungen: RefCell<HashMap<usize, Drehung>>,
    maus: Cell<Option<Punkt>>,
    werkzeug: Cell<Werkzeug>,
    messungen: RefCell<HashMap<Schluessel, Vec<Messung>>>,
    laufend: RefCell<Option<Messung>>,
    /// Fertige Beschriftungen: Große Flächen sollen nicht bei jeder Mausbewegung neu gerechnet werden
    texte: RefCell<Vec<(Schluessel, Option<f64>, Messung, Option<String>)>>,
    film: RefCell<Option<glib::SourceId>>,
    beschriftung: Cell<bool>,
    patient_zeigen: Cell<bool>,
    vorschau_offen: RefCell<HashSet<usize>>,
    bei_vorschau: RefCell<Option<Box<dyn Fn(usize, gdk::Texture)>>>,
    rad: Cell<f64>,
    /// Nur bei PET: Faktor zu SUVbw je Bild der Serie oder warum es keinen gibt
    suv: RefCell<Option<Result<Vec<f64>, String>>>,
    kugeln: kugeln::Stand,
    /// In Feldern und drei Ebenen gemessen, dort auch zu sehen
    strecken: RefCell<Vec<crate::strecken::Strecke>>,
    /// Zuletzt gelöschte Messungen, für Rückgängig
    geloescht: RefCell<Vec<Geloescht>>,
    /// Eigene Angaben je Serie; Patientendaten, nur im Speicher
    eigene: RefCell<HashMap<usize, Eigene>>,
    /// Für MPR und Felder, die Volumen, Fenster und Hinweise mitbenutzen
    bei_aenderung: RefCell<Vec<Box<dyn Fn()>>>,
}

/// Stand des Volumens zur gezeigten Serie
pub enum Volumenstand {
    Laedt,
    Da(Arc<crate::volumen::Volumen>),
    Fehler(String),
}

impl Default for Innen {
    fn default() -> Self {
        Innen {
            lader: OnceCell::new(),
            serien: RefCell::default(),
            serie: Cell::default(),
            index: Cell::default(),
            bild: RefCell::default(),
            gezeigt: Cell::default(),
            fehler: RefCell::default(),
            warnung: RefCell::default(),
            textur: RefCell::default(),
            feinheit: Cell::new(1),
            weich: Cell::new(true),
            eigenes: Cell::default(),
            berechnet: Cell::default(),
            umkehren: Cell::default(),
            farbe: Cell::default(),
            fassung: Cell::default(),
            farbe_umgekehrt: Cell::default(),
            zoom: Cell::new(1.0),
            versatz: Cell::default(),
            drehungen: RefCell::default(),
            maus: Cell::default(),
            werkzeug: Cell::default(),
            messungen: RefCell::default(),
            laufend: RefCell::default(),
            texte: RefCell::default(),
            film: RefCell::default(),
            beschriftung: Cell::new(true),
            patient_zeigen: Cell::new(true),
            vorschau_offen: RefCell::default(),
            bei_vorschau: RefCell::default(),
            rad: Cell::default(),
            suv: RefCell::default(),
            kugeln: Default::default(),
            strecken: RefCell::default(),
            geloescht: RefCell::default(),
            eigene: RefCell::default(),
            bei_aenderung: RefCell::default(),
        }
    }
}

#[glib::object_subclass]
impl ObjectSubclass for Innen {
    const NAME: &'static str = "TemnoraAnsicht";
    type Type = Ansicht;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for Innen {
    fn constructed(&self) {
        self.parent_constructed();
        let o = self.obj();
        o.set_focusable(true);
        o.set_hexpand(true);
        o.set_vexpand(true);
        o.set_overflow(gtk::Overflow::Hidden);
        let (s, r) = async_channel::unbounded::<Schluessel>();
        let faeden = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).clamp(1, 3));
        let _ = self.lader.set(Lader::neu(faeden, SPEICHER, move |k| {
            let _ = s.send_blocking(k);
        }));
        let schwach = o.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(k) = r.recv().await {
                let Some(a) = schwach.upgrade() else { break };
                a.imp().angekommen(k);
            }
        });
        o.baue_bedienung();
    }
}

impl WidgetImpl for Innen {
    fn snapshot(&self, s: &gtk::Snapshot) {
        self.zeichne(s);
    }
}

glib::wrapper! {
    pub struct Ansicht(ObjectSubclass<Innen>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Ansicht {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// Ohne Fenster gilt die Vorgabe der Datei
pub fn textur(b: &Bild, f: Option<Fenster>, umkehren: bool) -> gdk::Texture {
    textur_fein(b, f, umkehren, 1, (Farbe::Grau, false))
}

/// `k`: um so viel feiner, nur bei Graustufen
fn textur_fein(b: &Bild, f: Option<Fenster>, umkehren: bool, k: usize, (farbe, umgekehrt): (Farbe, bool)) -> gdk::Texture {
    let k = if matches!(b.pixel, crate::bild::Pixel::Rgb(_)) { 1 } else { k };
    let (daten, format, je) = match (b.grau(f, umkehren), &b.pixel) {
        (Some(g), _) if farbe != Farbe::Grau => {
            let g = crate::farbe::verfeinere_grau(g, [b.breite, b.hoehe], k);
            (crate::farbe::faerbe_grau(&g, b.dunkelt(umkehren), umgekehrt, farbe), gdk::MemoryFormat::R8g8b8, 3)
        }
        (Some(g), _) => (crate::farbe::verfeinere_grau(g, [b.breite, b.hoehe], k), gdk::MemoryFormat::G8, 1),
        (None, crate::bild::Pixel::Rgb(v)) => (v.clone(), gdk::MemoryFormat::R8g8b8, 3),
        (None, _) => unreachable!("nur Farbbilder haben keine Graustufen"),
    };
    gdk::MemoryTexture::new((b.breite * k) as i32, (b.hoehe * k) as i32, format, &glib::Bytes::from_owned(daten), b.breite * k * je)
        .upcast()
}

impl Innen {
    fn lader(&self) -> &Lader {
        self.lader.get().expect("wird in constructed gesetzt")
    }

    fn dunkelt(&self, b: &Bild) -> bool {
        if self.farbe.get() == Farbe::Grau { b.dunkelt(self.umkehren.get()) } else { self.farbe_umgekehrt.get() }
    }

    fn setze_farbe(&self, f: Farbe) {
        self.farbe.set(f);
        self.farbe_umgekehrt.set(false);
        self.textur.replace(None);
    }

    fn nuklear(&self) -> bool {
        self.serie.get().and_then(|k| self.serien.borrow().get(k).map(|s| crate::bild::nuklear(&s.modalitaet))).unwrap_or(false)
    }

    fn anzahl(&self) -> usize {
        self.serie.get().and_then(|s| self.serien.borrow().get(s).map(|s| s.bilder.len())).unwrap_or(0)
    }

    fn schluessel(&self) -> Option<Schluessel> {
        self.serie.get().map(|s| (s, self.index.get()))
    }

    fn vorschau_bild(&self, serie: usize) -> usize {
        self.serien.borrow().get(serie).map_or(0, |s| s.bilder.len() / 2)
    }

    /// Sichtbares Bild zuerst, dann Nachbarn, Vorschaubilder und der Rest der Serie
    fn wuensche(&self) {
        let mut w = Vec::new();
        let n = self.anzahl();
        let mut nah = Vec::new();
        if let Some((s, i)) = self.schluessel() {
            w.push((s, i));
            for d in 1..n {
                if i + d < n {
                    nah.push((s, i + d));
                }
                if d <= i {
                    nah.push((s, i - d));
                }
            }
        }
        let rest = nah.split_off(nah.len().min(12));
        w.append(&mut nah);
        let mut offen: Vec<usize> = self.vorschau_offen.borrow().iter().copied().collect();
        offen.sort_unstable();
        w.extend(offen.into_iter().map(|s| (s, self.vorschau_bild(s))));
        w.extend(rest);
        self.lader().wuensche(w);
    }

    fn angekommen(&self, k: Schluessel) {
        if self.schluessel() == Some(k) {
            self.uebernehme();
        }
        if k.1 == self.vorschau_bild(k.0) && self.vorschau_offen.borrow().contains(&k.0) {
            let Some(r) = self.lader().hole(k) else { return };
            self.vorschau_offen.borrow_mut().remove(&k.0);
            if let (Ok(b), Some(f)) = (r, &*self.bei_vorschau.borrow()) {
                f(k.0, textur(&b, None, false));
            }
        }
    }

    /// Holt das gewählte Bild aus dem Speicher; ist es noch nicht da, bleibt das alte stehen.
    fn uebernehme(&self) {
        let Some(k) = self.schluessel() else { return };
        match self.lader().hole(k) {
            Some(Ok(b)) => {
                let grau = !matches!(b.pixel, crate::bild::Pixel::Rgb(_));
                if grau && b.fenster.is_none() && b.voi.is_none() && (b.lage.is_none() || self.berechnet.get().is_none()) {
                    // Aufnahmen ohne Lage (Röntgen) sind voneinander unabhängig: je Bild neu rechnen
                    self.berechnet.set(Some(b.fenster_aus_inhalt()));
                }
                self.bild.replace(Some(b));
                self.fehler.replace(None);
            }
            Some(Err(e)) => {
                self.bild.replace(None);
                self.fehler.replace(Some(e));
            }
            None => return,
        }
        if self.gezeigt.replace(Some(k)) != Some(k) {
            // Eine angefangene Messung gehört zum vorigen Bild
            self.laufend.replace(None);
        }
        self.textur.replace(None);
        self.obj().queue_draw();
        self.melde();
    }

    fn serie_mit_eigenen(&self, serie: usize) -> Option<Serie> {
        let mut s = self.serien.borrow().get(serie)?.clone();
        s.eigene = self.eigene.borrow().get(&serie).copied().unwrap_or_default();
        Some(s)
    }

    fn angaben_geaendert(&self) -> bool {
        self.serie.get().is_some_and(|s| self.eigene.borrow().get(&s).is_some_and(|e| e.aendert_suv()))
    }

    /// Faktor von Messwert zu SUV für das gezeigte Bild
    fn suv_faktor(&self) -> Option<f64> {
        let (_, i) = self.gezeigt.get()?;
        self.suv.borrow().as_ref()?.as_ref().ok()?.get(i).copied()
    }

    /// Fenster in der angezeigten Größe: SUV, wenn es einen gibt
    fn fenster_anzeige(&self) -> Option<Fenster> {
        self.fenster().map(|f| skaliere(f, self.suv_faktor().unwrap_or(1.0)))
    }

    /// Fenster in Messwerten. None: Farbbild, oder es gilt die Kontrasttabelle der Datei
    fn fenster(&self) -> Option<Fenster> {
        let b = self.bild.borrow();
        let b = b.as_ref()?;
        if matches!(b.pixel, crate::bild::Pixel::Rgb(_)) {
            return None;
        }
        let berechnet = if b.voi.is_some() { None } else { self.berechnet.get() };
        let eigenes = self.eigenes.get().map(|f| skaliere(f, 1.0 / self.suv_faktor().unwrap_or(1.0)));
        eigenes.or(b.fenster).or(berechnet)
    }

    fn drehung(&self) -> Drehung {
        self.serie.get().and_then(|s| self.drehungen.borrow().get(&s).copied()).unwrap_or_default()
    }

    /// Umrechnung Bild → Fläche
    fn abbildung(&self) -> Option<Abbildung> {
        let b = self.bild.borrow();
        let b = b.as_ref()?;
        let (w, h) = (self.obj().width() as f64, self.obj().height() as f64);
        let v = b.seitenverhaeltnis();
        let drehung = self.drehung();
        let (bw, bh) = drehung.masse((b.breite as f64, b.hoehe as f64 * v));
        let s = (w / bw).min(h / bh) * self.zoom.get();
        let (dx, dy) = self.versatz.get();
        Some(Abbildung { drehung, skala: (s, s * v), mitte: (w / 2.0 + dx, h / 2.0 + dy), bildmitte: (b.breite as f64 / 2.0, b.hoehe as f64 / 2.0) })
    }

    fn ins_bild(&self, p: Punkt) -> Option<Punkt> {
        Some(self.abbildung()?.zurueck(p))
    }

    fn zeichne(&self, s: &gtk::Snapshot) {
        let o = self.obj();
        let (w, h) = (o.width() as f32, o.height() as f32);
        s.append_color(&gdk::RGBA::BLACK, &graphene::Rect::new(0.0, 0.0, w, h));
        if let (Some(b), Some(ab)) = (self.bild.borrow().as_ref(), self.abbildung()) {
            let (sx, sy) = ab.skala;
            let f = self.fenster();
            let weich = self.weich.get();
            let k = if weich { crate::farbe::feinheit(sx.max(sy), [b.breite, b.hoehe]) } else { 1 };
            if self.feinheit.replace(k) != k {
                self.textur.replace(None);
            }
            let t = self.textur.borrow_mut().get_or_insert_with(|| textur_fein(b, f, self.umkehren.get(), k, (self.farbe.get(), self.farbe_umgekehrt.get()))).clone();
            let r = graphene::Rect::new(
                (-ab.bildmitte.0 * sx) as f32,
                (-ab.bildmitte.1 * sy) as f32,
                (b.breite as f64 * sx) as f32,
                (b.hoehe as f64 * sy) as f32,
            );
            // Ohne weiche Darstellung stark vergrößert die einzelnen Bildpunkte zeigen statt sie zu verwischen
            let filter = if sx > 8.0 && !weich { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
            s.save();
            s.translate(&graphene::Point::new(ab.mitte.0 as f32, ab.mitte.1 as f32));
            // Erst spiegeln, dann drehen
            s.rotate(ab.drehung.grad() as f32);
            if ab.drehung.gespiegelt() {
                s.scale(-1.0, 1.0);
            }
            s.append_scaled_texture(&t, filter, &r);
            s.restore();
            self.zeichne_messungen(s, b, &ab);
            self.zeichne_kugeln(s, b, &ab);
        }
        if let Some(e) = &*self.fehler.borrow() {
            self.text(s, e, 0.5, 0.5, &gdk::RGBA::new(1.0, 0.6, 0.5, 1.0));
        }
        // Auch ohne Beschriftung
        let mut zeilen = self.hinweise();
        zeilen.extend(self.kugel_hinweis());
        // Nur hier: Die drei Ebenen und die Felder drehen und spiegeln nicht mit
        zeilen.extend(self.drehung().text());
        if !zeilen.is_empty() {
            self.text(s, &zeilen.join("\n"), 0.5, 0.93, &gdk::RGBA::new(1.0, 0.7, 0.3, 1.0));
        }
        if self.beschriftung.get() && self.serie.get().is_some() {
            self.zeichne_texte(s);
        }
    }

    /// Text an einer relativen Stelle (0 = links/oben, 1 = rechts/unten)
    fn text(&self, s: &gtk::Snapshot, t: &str, x: f32, y: f32, farbe: &gdk::RGBA) {
        let o = self.obj();
        schrift(&*o, s, (0.0, 0.0, o.width() as f64, o.height() as f64), t, x, y, farbe);
    }

    fn melde(&self) {
        self.bei_aenderung.borrow().iter().for_each(|f| f());
    }

    /// Einschränkungen, die immer im Bild stehen
    fn hinweise(&self) -> Vec<String> {
        let mut zeilen: Vec<String> = self.warnung.borrow().iter().cloned().collect();
        zeilen.extend(self.bild.borrow().iter().flat_map(|b| b.hinweise.iter().map(|h| h.to_string())));
        if let Some(Err(e)) = &*self.suv.borrow() {
            zeilen.push(format!("Kein SUV: {e}"));
        }
        if self.angaben_geaendert() {
            zeilen.push(GEAENDERT.into());
        }
        zeilen
    }

    /// Stelle und Messwert unter dem Mauszeiger
    fn zeigertext(&self, b: &Bild) -> Option<String> {
        let (x, y) = self.maus.get().and_then(|m| self.ins_bild(m))?;
        let v = b.messwert(x, y)?;
        let suv = self.suv_faktor().map(|f| format!("SUV {} · ", komma(v * f, 2))).unwrap_or_default();
        Some(format!("x {} · y {} · {suv}{} {}", x as i64, y as i64, zahl(v), b.einheit))
    }

    fn zeichne_texte(&self, s: &gtk::Snapshot) {
        let weiss = gdk::RGBA::new(0.95, 0.95, 0.95, 1.0);
        let gelb = gdk::RGBA::new(1.0, 0.85, 0.4, 1.0);
        let serien = self.serien.borrow();
        let Some(se) = self.serie.get().and_then(|i| serien.get(i)) else { return };
        let zeilen = |v: &[&str]| v.iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join("\n");
        if self.patient_zeigen.get() {
            self.text(s, &zeilen(&[&se.patient, &se.patient_id, &se.datum]), 0.0, 0.0, &weiss);
        }
        self.text(s, &zeilen(&[&se.studie, &se.name, &se.modalitaet]), 1.0, 0.0, &weiss);

        let i = self.index.get();
        // Die Nummer gehört immer zum sichtbaren Bild
        let nr = match self.gezeigt.get() {
            Some((_, g)) if g == i => format!("Bild {} von {}", i + 1, se.bilder.len()),
            Some((_, g)) => format!("Bild {} von {} · lädt {} …", g + 1, se.bilder.len(), i + 1),
            None => format!("lädt Bild {} von {} …", i + 1, se.bilder.len()),
        };
        let prozent = self.abbildung().map(|a| format!("Zoom {:.0} %", a.skala.0 * 100.0)).unwrap_or_default();
        self.text(s, &zeilen(&[&nr, &prozent]), 1.0, 1.0, &weiss);

        let bild = self.bild.borrow();
        let Some(b) = bild.as_ref() else { return };
        let mut links = Vec::new();
        links.extend(self.zeigertext(b));
        match self.fenster_anzeige() {
            _ if matches!(b.pixel, crate::bild::Pixel::Rgb(_)) => {}
            Some(f) => {
                let zusatz = if self.eigenes.get().is_none() && b.fenster.is_none() { " (berechnet)" } else { "" };
                links.push(match self.suv_faktor() {
                    Some(_) => format!("SUV {} bis {}{zusatz}", zahl(f.mitte - f.breite / 2.0), zahl(f.mitte + f.breite / 2.0)),
                    None => format!("Fenster {} / {}{zusatz}", zahl(f.mitte), zahl(f.breite)),
                });
            }
            None => links.push("Kontrast nach Datei".into()),
        }

        self.text(s, &links.join("\n"), 0.0, 1.0, &weiss);
        if let Some(f) = self.fenster_anzeige().filter(|_| !matches!(b.pixel, crate::bild::Pixel::Rgb(_))) {
            let o = self.obj();
            let einheit = if self.suv_faktor().is_some() { "SUV" } else { &b.einheit };
            farbskala(&*o, s, (0.0, 0.0, o.width() as f64, o.height() as f64), 64.0, f, self.farbe.get(), self.dunkelt(b), einheit, b.kennlinie);
        }
        if let Some([li, re, ob, un]) = b.raender().map(|r| self.drehung().raender(r)) {
            self.text(s, &li, 0.0, 0.5, &gelb);
            self.text(s, &re, 1.0, 0.5, &gelb);
            self.text(s, &ob, 0.5, 0.0, &gelb);
            self.text(s, &un, 0.5, 1.0, &gelb);
        }
    }

    fn zeichne_messungen(&self, s: &gtk::Snapshot, b: &Bild, ab: &Abbildung) {
        let Some(k) = self.gezeigt.get() else { return };
        let gruen = gdk::RGBA::new(0.3, 1.0, 0.5, 1.0);
        let alle = self.messungen.borrow();
        let laufend = self.laufend.borrow();
        for m in alle.get(&k).into_iter().flatten().chain(laufend.as_ref()) {
            let f = |p: &Punkt| {
                let (x, y) = ab.hin(*p);
                (x as f32, y as f32)
            };
            let (Some((x1, y1)), Some((x2, y2))) = (m.punkte.first().map(f), m.punkte.get(1).map(f)) else { continue };
            let pfad = gsk::PathBuilder::new();
            let mut hier = (x2 + 8.0, y2 + 4.0);
            match m.form {
                Form::Strecke | Form::Winkel => {
                    pfad.move_to(x1, y1);
                    pfad.line_to(x2, y2);
                    if let Some((x3, y3)) = m.punkte.get(2).map(f) {
                        pfad.line_to(x3, y3);
                        // Gegenüber den Schenkeln stört die Zahl am wenigsten
                        hier = (x2 + 10.0, if y1.min(y3) < y2 { y2 + 6.0 } else { y2 - 26.0 });
                    }
                    for (x, y) in m.punkte.iter().map(f) {
                        pfad.add_circle(&graphene::Point::new(x, y), 3.0);
                    }
                }
                Form::Rechteck | Form::Ellipse => {
                    let (li, ob, re, un) = (x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2));
                    let (rx, ry, my) = ((re - li) / 2.0, (un - ob) / 2.0, (ob + un) / 2.0);
                    if m.form == Form::Rechteck || rx < 0.5 || ry < 0.5 {
                        pfad.add_rect(&graphene::Rect::new(li, ob, re - li, un - ob));
                    } else {
                        pfad.move_to(li, my);
                        pfad.svg_arc_to(rx, ry, 0.0, false, true, re, my);
                        pfad.svg_arc_to(rx, ry, 0.0, false, true, li, my);
                        pfad.close();
                    }
                    hier = (re + 8.0, ob);
                }
            }
            let pfad = pfad.to_path();
            s.append_stroke(&pfad, &gsk::Stroke::new(3.5), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.6));
            s.append_stroke(&pfad, &gsk::Stroke::new(1.5), &gruen);
            if let Some(mut t) = self.messtext(k, m, b) {
                if t.starts_with("SUV") && self.angaben_geaendert() {
                    t += &format!("\n{GEAENDERT}");
                }
                let p = self.obj().create_pango_layout(Some(&t));
                // Nie aus der Fläche hinaus
                let (tw, th) = p.pixel_size();
                let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
                schriftzug(s, &p, hier.0.min(w - tw as f32 - 4.0).max(4.0), hier.1.min(h - th as f32 - 4.0).max(4.0), &gruen);
            }
        }
    }

    fn messtext(&self, k: Schluessel, m: &Messung, b: &Bild) -> Option<String> {
        let suv = self.suv_faktor();
        let mut texte = self.texte.borrow_mut();
        if let Some(t) = texte.iter().find(|t| (t.0, t.1) == (k, suv) && t.2 == *m) {
            return t.3.clone();
        }
        // Beim Ziehen entsteht je Bewegung eine neue Form
        if texte.len() >= 64 {
            texte.clear();
        }
        let t = m.text(b, suv);
        texte.push((k, suv, m.clone(), t.clone()));
        t
    }

    /// Flächen enden am Bildrand: Sonst zählte die Fläche mehr als die Werte darin
    fn begrenzt(&self, form: Form, p: Punkt) -> Punkt {
        match &*self.bild.borrow() {
            Some(b) if matches!(form, Form::Ellipse | Form::Rechteck) => (p.0.clamp(0.0, b.breite as f64), p.1.clamp(0.0, b.hoehe as f64)),
            _ => p,
        }
    }

    fn messung_beginnt(&self, p: Punkt, mit_werkzeug: bool) {
        // Der nächste Bildwechsel verwürfe die angefangene Messung
        self.obj().halte_film_an();
        let Some(p) = self.ins_bild(p) else { return };
        // Ein halber Winkel wartet auf seinen zweiten Schenkel
        if self.laufend.borrow().as_ref().is_some_and(|m| m.punkte.len() == 3) {
            return;
        }
        let form = if mit_werkzeug { self.werkzeug.get().form() } else { Form::Strecke };
        let p = self.begrenzt(form, p);
        self.laufend.replace(Some(Messung { form, punkte: vec![p, p] }));
    }

    fn messung_folgt(&self, p: Punkt) {
        if let (Some(p), Some(m)) = (self.ins_bild(p), &mut *self.laufend.borrow_mut()) {
            let p = self.begrenzt(m.form, p);
            if let Some(letzter) = m.punkte.last_mut() {
                *letzter = p;
            }
            self.obj().queue_draw();
        }
    }

    /// `gezogen`: mehr als ein Klick
    fn messung_endet(&self, gezogen: bool) {
        let Some(mut m) = self.laufend.take() else { return };
        self.obj().queue_draw();
        match (m.form, m.punkte.len()) {
            (Form::Winkel, 2) if gezogen => {
                m.punkte.push(m.punkte[1]);
                self.laufend.replace(Some(m));
            }
            (Form::Winkel, 3) => {
                let fertig = self.bild.borrow().as_ref().is_some_and(|b| m.ergebnis(b).is_some());
                if fertig {
                    self.obj().fuege_messung_hinzu(m);
                } else {
                    self.laufend.replace(Some(m));
                }
            }
            _ if gezogen && m.form != Form::Winkel => self.obj().fuege_messung_hinzu(m),
            _ => {}
        }
    }

    fn setze_index(&self, i: usize) {
        if i == self.index.get() || i >= self.anzahl() {
            return;
        }
        self.index.set(i);
        self.laufend.replace(None);
        self.wuensche();
        self.uebernehme();
        self.obj().queue_draw();
    }

    /// Zoomt so, dass die Stelle unter dem Zeiger stehen bleibt.
    fn zoome(&self, faktor: f64, um: Punkt) {
        let alt = self.zoom.get();
        let neu = (alt * faktor).clamp(0.1, 60.0);
        let q = neu / alt;
        let (w, h) = (self.obj().width() as f64 / 2.0, self.obj().height() as f64 / 2.0);
        let (dx, dy) = self.versatz.get();
        self.zoom.set(neu);
        self.versatz.set(((dx + w - um.0) * q + um.0 - w, (dy + h - um.1) * q + um.1 - h));
        self.obj().queue_draw();
    }
}

/// Text an einer relativen Stelle eines Rechtecks (links, oben, Breite, Höhe)
pub(crate) fn schrift(o: &impl IsA<gtk::Widget>, s: &gtk::Snapshot, r: (f64, f64, f64, f64), t: &str, x: f32, y: f32, farbe: &gdk::RGBA) {
    let p = o.create_pango_layout(Some(t));
    p.set_alignment(if x > 0.9 { pango::Alignment::Right } else if x > 0.1 { pango::Alignment::Center } else { pango::Alignment::Left });
    let (tw, th) = p.pixel_size();
    let rand = 10.0;
    let px = r.0 as f32 + rand + (r.2 as f32 - 2.0 * rand - tw as f32) * x;
    let py = r.1 as f32 + rand + (r.3 as f32 - 2.0 * rand - th as f32) * y;
    schriftzug(s, &p, px, py, farbe);
}

/// Schrift mit Schatten auf dunklem Grund, damit sie auch auf hellem PET lesbar ist; auf Schwarz unsichtbar
pub(crate) fn schriftzug(s: &gtk::Snapshot, p: &pango::Layout, x: f32, y: f32, farbe: &gdk::RGBA) {
    let (tw, th) = p.pixel_size();
    if tw > 0 {
        let grund = graphene::Rect::new(x.round() - 4.0, y.round() - 2.0, tw as f32 + 8.0, th as f32 + 4.0);
        s.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.6), &grund);
    }
    for (d, f) in [(1.0, &gdk::RGBA::BLACK), (0.0, farbe)] {
        s.save();
        s.translate(&graphene::Point::new((x + d).round(), (y + d).round()));
        s.append_layout(p, f);
        s.restore();
    }
}

/// Farbskala rechts unten in dieser Fläche, `ab` Punkte über ihrem Rand. Liefert, wo sie samt Beschriftung liegt.
#[allow(clippy::too_many_arguments)]
pub(crate) fn farbskala(o: &impl IsA<gtk::Widget>, s: &gtk::Snapshot, (x, y, w, h): (f64, f64, f64, f64), ab: f64, fe: Fenster, farbe: Farbe, dunkelt: bool, einheit: &str, k: Kennlinie) -> Option<(f64, f64, f64, f64)> {
    let (hoehe, breite) = ((h * 0.38).min(300.0).round(), 20.0);
    if hoehe < 60.0 || w < 160.0 {
        return None;
    }
    // Folgt das Bild einer S-Kurve, tut es auch die Skala
    let stufe = |i: i32| if k == Kennlinie::Sigmoid { helligkeit(i as f64 / 255.0, Fenster { mitte: 0.5, breite: 1.0 }, k) * 255.0 } else { i as f64 };
    let stufen: Vec<f32> = (0..256).rev().map(|i| stufe(i) as f32).collect();
    let g = glib::Bytes::from_owned(crate::farbe::faerbe(&stufen, Fenster { mitte: 127.5, breite: 255.0 }, dunkelt, farbe, false));
    let t = gdk::MemoryTexture::new(1, 256, gdk::MemoryFormat::R8g8b8a8, &g, 4);
    let (l, ob) = ((x + w - breite - 12.0).round(), (y + h - hoehe - ab).round());
    let hell = gdk::RGBA::new(0.95, 0.95, 0.95, 1.0);
    // Der Rahmen hält eine weiße Skala vor weißem PET sichtbar
    s.append_color(&gdk::RGBA::new(0.4, 0.4, 0.4, 1.0), &graphene::Rect::new(l as f32 - 1.0, ob as f32 - 1.0, breite as f32 + 2.0, hoehe as f32 + 2.0));
    s.append_texture(&t, &graphene::Rect::new(l as f32, ob as f32, breite as f32, hoehe as f32));
    let teile = if hoehe >= 150.0 { 4 } else { 2 };
    let mut weit = 0.0f64;
    for i in 0..=teile {
        let anteil = i as f64 / teile as f64;
        let p = o.create_pango_layout(Some(&skalenwert(fe.oben() - fe.breite * anteil)));
        let (tw, th) = p.pixel_size();
        let hier = ob + hoehe * anteil;
        s.append_color(&hell, &graphene::Rect::new(l as f32 - 6.0, hier as f32 - 0.5, 5.0, 1.0));
        schriftzug(s, &p, (l - 12.0 - tw as f64) as f32, (hier - th as f64 / 2.0) as f32, &hell);
        weit = weit.max(tw as f64);
    }
    let p = o.create_pango_layout(Some(einheit));
    let (tw, th) = p.pixel_size();
    schriftzug(s, &p, (l + breite - tw as f64) as f32, (ob - 14.0 - th as f64) as f32, &hell);
    let links = l - 16.0 - weit.max(tw as f64 - breite);
    Some((links, ob - 16.0 - th as f64, l + breite + 6.0 - links, hoehe + 26.0 + th as f64))
}

/// So viele Stellen wie nötig, damit Zwischenwerte wie 1,25 stimmen
fn skalenwert(v: f64) -> String {
    let v = if v.abs() < 1e-9 { 0.0 } else { v };
    (0..=2).find(|d| (v * 10f64.powi(*d) - (v * 10f64.powi(*d)).round()).abs() < 1e-6).map_or_else(|| zahl(v), |d| komma(v, d as usize))
}

fn skaliere(f: Fenster, q: f64) -> Fenster {
    Fenster { mitte: f.mitte * q, breite: f.breite * q }
}

/// Zahl mit deutschem Komma
pub(crate) fn komma(v: f64, stellen: usize) -> String {
    format!("{v:.stellen$}").replace('.', ",")
}

pub(crate) fn zahl(v: f64) -> String {
    let b = v.abs();
    if b < 1e-6 && b > 0.0 {
        return format!("{v:.2e}").replace('.', ",");
    }
    // Unter 1 drei gültige Stellen, damit kleine Messwerte nicht als 0 erscheinen
    komma(v, if b >= 100.0 || v == v.round() { 0 } else if b >= 1.0 { 1 } else { (2.0 - b.log10().floor()) as usize })
}

/// Momentaufnahme für Oberflächentests
#[derive(Debug, Clone, PartialEq)]
pub struct Zustand {
    pub serie: Option<usize>,
    pub index: usize,
    /// Nummer des sichtbaren Bildes; weicht beim Laden kurz von `index` ab
    pub gezeigt: Option<usize>,
    pub fenster: Option<Fenster>,
    pub zoom: f64,
    pub versatz: Punkt,
    pub drehung: Drehung,
    pub umkehren: bool,
    pub farbe: Farbe,
    /// Jede Messung im sichtbaren Bild
    pub messungen: Vec<Ergebnis>,
    pub film: bool,
    pub fehler: Option<String>,
    pub warnung: Option<String>,
    /// Fenster, wie es im Bild steht: in SUV, wenn es einen gibt
    pub fenster_anzeige: Option<Fenster>,
    pub zeiger: Option<String>,
    pub geaendert: bool,
    pub kugeln: Vec<(crate::voi::Kugel, Option<kugeln::Ergebnis>)>,
}

impl Ansicht {
    pub fn zustand(&self) -> Zustand {
        let i = self.imp();
        let bild = i.bild.borrow();
        let m = i.messungen.borrow();
        let m = i.gezeigt.get().and_then(|k| m.get(&k));
        Zustand {
            serie: i.serie.get(),
            index: i.index.get(),
            gezeigt: i.gezeigt.get().map(|k| k.1),
            fenster: i.fenster(),
            zoom: i.zoom.get(),
            versatz: i.versatz.get(),
            drehung: i.drehung(),
            umkehren: if i.farbe.get() == Farbe::Grau { i.umkehren.get() } else { i.farbe_umgekehrt.get() },
            farbe: i.farbe.get(),
            messungen: bild.as_ref().map(|b| m.into_iter().flatten().filter_map(|m| m.ergebnis(b)).collect()).unwrap_or_default(),
            fehler: i.fehler.borrow().clone(),
            warnung: i.warnung.borrow().clone(),
            fenster_anzeige: i.fenster_anzeige(),
            zeiger: bild.as_ref().and_then(|b| i.zeigertext(b)),
            kugeln: i.kugel_ergebnisse(),
            geaendert: i.angaben_geaendert(),
            film: i.film.borrow().is_some(),
        }
    }

    /// Bildkoordinate → Stelle auf der Bildfläche
    pub fn auf_flaeche(&self, p: Punkt) -> Option<Punkt> {
        Some(self.imp().abbildung()?.hin(p))
    }

    /// Vor `setze_serien` aufrufen, damit eine alte Warnung nie über neuen Bildern steht
    pub fn setze_warnung(&self, w: Option<String>) {
        self.imp().warnung.replace(w);
        self.queue_draw();
        self.imp().melde();
    }

    pub fn setze_serien(&self, serien: Arc<Vec<Serie>>) {
        let i = self.imp();
        i.vorschau_offen.replace((0..serien.len()).collect());
        i.messungen.borrow_mut().clear();
        i.texte.borrow_mut().clear();
        i.drehungen.borrow_mut().clear();
        self.halte_film_an();
        i.lader().setze_serien(serien.clone());
        i.serien.replace(serien);
        i.serie.set(None);
        i.bild.replace(None);
        i.fehler.replace(None);
        i.gezeigt.set(None);
        i.suv.replace(None);
        i.eigene.borrow_mut().clear();
        i.kugeln_vergessen();
        i.strecken.borrow_mut().clear();
        i.geloescht.borrow_mut().clear();
        i.wuensche();
        self.queue_draw();
    }

    pub fn bei_vorschau(&self, f: impl Fn(usize, gdk::Texture) + 'static) {
        self.imp().bei_vorschau.replace(Some(Box::new(f)));
    }

    pub fn zeige_serie(&self, serie: usize) {
        let i = self.imp();
        if i.serie.get() == Some(serie) {
            return;
        }
        i.serie.set(Some(serie));
        i.index.set(i.vorschau_bild(serie));
        let suv = i.serie_mit_eigenen(serie).and_then(|s| s.suv());
        // PET mit SUV beginnt einheitlich und wie in der Nuklearmedizin üblich: viel Aktivität dunkel
        let pet = matches!(suv, Some(Ok(_)));
        i.suv.replace(suv);
        i.eigenes.set(pet.then(pet_fenster));
        self.halte_film_an();
        i.berechnet.set(None);
        i.umkehren.set(pet);
        i.setze_farbe(i.serien.borrow().get(serie).map_or(Farbe::Grau, |s| belegung::mit(|b| b.start.farbe(s))));
        i.laufend.replace(None);
        // Altes Bild nicht unter der neuen Beschriftung stehen lassen
        i.bild.replace(None);
        i.fehler.replace(None);
        i.gezeigt.set(None);
        self.einpassen();
        i.kugeln_serie_gewechselt();
        i.wuensche();
        i.uebernehme();
        i.melde();
    }

    pub fn hat_suv(&self) -> bool {
        matches!(&*self.imp().suv.borrow(), Some(Ok(_)))
    }

    pub fn zeigt_aus(&self, serien: &Arc<Vec<Serie>>) -> bool {
        Arc::ptr_eq(&self.imp().serien.borrow(), serien)
    }

    /// Eigene Angaben der gezeigten Serie
    pub fn eigene(&self) -> Eigene {
        let i = self.imp();
        i.serie.get().and_then(|s| i.eigene.borrow().get(&s).copied()).unwrap_or_default()
    }

    pub fn eigene_von(&self, serie: usize) -> Eigene {
        self.imp().eigene.borrow().get(&serie).copied().unwrap_or_default()
    }

    pub fn warnung(&self) -> Option<String> {
        self.imp().warnung.borrow().clone()
    }

    pub fn patient_zeigen(&self) -> bool {
        self.imp().patient_zeigen.get()
    }

    /// Mitte des gezeigten Bildes im Patienten
    pub fn ort_des_bildes(&self) -> Option<crate::geometrie::V3> {
        let b = self.imp().bild.borrow();
        let b = b.as_ref()?;
        let ((zeilen, spalten), l) = (b.abstand?, b.lage?);
        let (x, y) = ((b.breite as f64 - 1.0) / 2.0 * spalten, (b.hoehe as f64 - 1.0) / 2.0 * zeilen);
        Some(std::array::from_fn(|k| l.ort[k] + l.rechts[k] * x + l.unten[k] * y))
    }

    /// Zeigt die Schicht einer Serie, die diesem Ort am nächsten liegt; ohne Volumen, nur nach der Lage der Bilder
    pub fn zeige_serie_bei(&self, serie: usize, p: crate::geometrie::V3) {
        self.zeige_serie(serie);
        let i = self.imp();
        let abstand = |b: &crate::modell::BildRef| b.lage.map(|l| crate::geometrie::skalar(std::array::from_fn(|k| p[k] - l.ort[k]), l.normale()).abs());
        let naechstes = i.serien.borrow().get(serie).and_then(|s| {
            let weg: Vec<f64> = s.bilder.iter().map(abstand).collect::<Option<_>>()?;
            (0..weg.len()).min_by(|a, b| weg[*a].total_cmp(&weg[*b]))
        });
        if let Some(n) = naechstes {
            i.setze_index(n);
        }
    }

    /// Gilt sofort für Anzeige, Fenster und alle Messkugeln der gezeigten Serie
    pub fn setze_eigene(&self, e: Eigene) {
        let i = self.imp();
        let Some(serie) = i.serie.get() else { return };
        i.eigene.borrow_mut().insert(serie, e);
        let suv = i.serie_mit_eigenen(serie).and_then(|s| s.suv());
        let (vorher, nachher) = (matches!(&*i.suv.borrow(), Some(Ok(_))), matches!(suv, Some(Ok(_))));
        i.suv.replace(suv);
        // Ein Fenster in SUV gilt nicht für Bq/ml und umgekehrt
        if vorher != nachher {
            i.eigenes.set(nachher.then(pet_fenster));
            i.umkehren.set(nachher);
        }
        i.textur.replace(None);
        i.kugeln_serie_gewechselt();
        self.queue_draw();
        self.imp().melde();
    }

    pub fn serie(&self) -> Option<usize> {
        self.imp().serie.get()
    }

    pub fn blaettere(&self, um: i64) {
        let i = self.imp();
        if um != 0 {
            self.halte_film_an();
        }
        let n = i.anzahl() as i64;
        if n > 0 {
            i.setze_index((i.index.get() as i64).saturating_add(um).clamp(0, n - 1) as usize);
        }
    }

    pub fn setze_werkzeug(&self, w: Werkzeug) {
        self.imp().werkzeug.set(w);
        self.set_cursor_from_name(Some(match w {
            Werkzeug::Fenstern => "default",
            Werkzeug::Verschieben => "grab",
            Werkzeug::Blaettern => "ns-resize",
            _ => "crosshair",
        }));
        self.imp().laufend.replace(None);
        self.queue_draw();
        self.imp().melde();
    }

    /// Gilt für alle Messkugeln
    pub fn setze_abgrenzung(&self, a: crate::voi::Abgrenzung) {
        self.imp().setze_abgrenzung(a);
    }

    /// In SUV, wenn es einen gibt. None stellt das Fenster aus der Datei wieder her
    pub fn setze_fenster(&self, f: Option<Fenster>) {
        let i = self.imp();
        i.eigenes.set(f);
        i.textur.replace(None);
        self.queue_draw();
        self.imp().melde();
    }

    pub fn fenstere(&self, dx: f64, dy: f64) {
        if let Some(f) = self.fenster_oder_tabelle() {
            let i = self.imp();
            let nuklear = i.nuklear();
            // Eine von Hand gesetzte untere Grenze bleibt
            let unten = nuklear.then(|| if i.eigenes.get().is_some() { f.unten() } else { 0.0 });
            self.setze_fenster(Some(f.gezogen(dx, dy, self.dunkelt(), unten)));
        }
    }

    /// In SUV, wenn es einen gibt; bei einer Kontrasttabelle das Fenster, das ihr ungefähr entspricht
    pub fn fenster_oder_tabelle(&self) -> Option<Fenster> {
        let i = self.imp();
        i.fenster_anzeige().or_else(|| {
            let f = i.bild.borrow().as_ref()?.fenster_aus_tabelle()?;
            Some(skaliere(f, i.suv_faktor().unwrap_or(1.0)))
        })
    }

    /// Erscheinen größere Messwerte dunkler?
    pub fn dunkelt(&self) -> bool {
        let i = self.imp();
        i.bild.borrow().as_ref().is_some_and(|b| i.dunkelt(b))
    }

    /// Zusatz zum Fenster in der MPR, die immer linear rechnet: woher es kommt und ob das Einzelbild anders aussieht
    pub fn fenster_zusatz(&self) -> &'static str {
        let i = self.imp();
        match i.bild.borrow().as_ref() {
            Some(b) if i.eigenes.get().is_none() => match b.voi.is_some() || b.kennlinie == Kennlinie::Sigmoid {
                true => " (ungefähr nach Datei)",
                false if b.fenster.is_none() => " (berechnet)",
                false => "",
            },
            Some(b) if b.kennlinie == Kennlinie::Sigmoid => " (linear, nicht nach Datei)",
            _ => "",
        }
    }

    /// Kennung der gezeigten Serie; andere Bilder ergeben nie dieselbe
    pub fn gezeigte_serie(&self) -> Option<(std::sync::Weak<Vec<Serie>>, usize)> {
        let i = self.imp();
        i.serie.get().map(|s| (Arc::downgrade(&i.serien.borrow()), s))
    }

    /// Strecken aus Feldern und drei Ebenen
    pub fn strecken(&self) -> Vec<crate::strecken::Strecke> {
        self.imp().strecken.borrow().clone()
    }

    pub fn aendere_strecken<R>(&self, f: impl FnOnce(&mut Vec<crate::strecken::Strecke>) -> R) -> R {
        f(&mut self.imp().strecken.borrow_mut())
    }

    /// Messkugeln einer Serie; die Felder zeigen und ändern dieselben
    pub fn kugeln_von(&self, serie: usize) -> Vec<crate::voi::Kugel> {
        self.imp().kugeln_von(serie)
    }

    pub fn aendere_kugeln<R>(&self, serie: usize, f: impl FnOnce(&mut Vec<crate::voi::Kugel>) -> R) -> R {
        self.imp().aendere_kugeln(serie, f)
    }

    /// Ende des Ziehens in den drei Ebenen; ein Klick ohne Ziehen ist keine Kugel
    pub fn kugeln_fertig(&self) {
        self.imp().kugel_loslassen();
        if let Some(s) = self.imp().serie.get() {
            self.aendere_kugeln(s, |k| k.retain(|k| k.radius >= 1.0));
        }
        self.imp().miss_kugeln();
    }

    pub fn kugel_ergebnisse(&self) -> Vec<(crate::voi::Kugel, Option<kugeln::Ergebnis>)> {
        self.imp().kugel_ergebnisse()
    }

    pub fn abgrenzung(&self, serie: usize) -> crate::voi::Abgrenzung {
        self.imp().abgrenzung(serie)
    }

    pub fn beschriftung(&self) -> bool {
        self.imp().beschriftung.get()
    }

    pub fn werkzeug(&self) -> Werkzeug {
        self.imp().werkzeug.get()
    }

    pub fn hinweise(&self) -> Vec<String> {
        self.imp().hinweise()
    }

    /// Patient (falls erwünscht) und Serie
    pub fn kopfzeilen(&self) -> Vec<String> {
        let i = self.imp();
        let serien = i.serien.borrow();
        let Some(s) = i.serie.get().and_then(|n| serien.get(n)) else { return Vec::new() };
        let patient = [&s.patient, &s.patient_id, &s.datum].into_iter().filter(|_| i.patient_zeigen.get());
        patient.chain([&s.studie, &s.name, &s.modalitaet]).filter(|x| !x.is_empty()).cloned().collect()
    }

    /// Wird nach jeder Änderung gerufen, die auch MPR und Felder betrifft
    pub fn bei_aenderung(&self, f: impl Fn() + 'static) {
        self.imp().bei_aenderung.borrow_mut().push(Box::new(f));
    }

    pub fn verlange_volumen(&self, an: bool) {
        self.imp().verlange_volumen(an);
    }

    pub fn volumen(&self) -> Volumenstand {
        self.imp().volumenstand()
    }

    /// Mitte des Volumens in der gerade gezeigten Schicht
    pub fn ort_der_mitte(&self, v: &crate::volumen::Volumen) -> crate::geometrie::V3 {
        let schicht = v.bilder.iter().position(|b| *b == self.imp().index.get()).unwrap_or(v.masse[2] / 2);
        v.gitter.ort([(v.masse[0] / 2) as f64, (v.masse[1] / 2) as f64, schicht as f64])
    }

    /// Blättert zur Schicht, die diesem Ort am nächsten liegt
    pub fn zeige_ort(&self, p: crate::geometrie::V3) {
        if let Volumenstand::Da(v) = self.volumen() {
            let z = v.gitter.index(p)[2].round().clamp(0.0, v.masse[2] as f64 - 1.0);
            self.imp().setze_index(v.bilder[z as usize]);
        }
    }

    /// Farbtabelle, nur für PET und Szintigrafie
    pub fn setze_farbe(&self, f: Farbe) {
        let i = self.imp();
        if i.nuklear() {
            i.setze_farbe(f);
            if let Some(s) = i.serie.get().and_then(|s| i.serien.borrow().get(s).cloned()) {
                belegung::merke_farbe(&s, f);
            }
            self.queue_draw();
            i.melde();
        }
    }

    /// Tabelle und ob sie umgekehrt gilt; für Grau zählt `dunkelt`
    pub fn farbe(&self) -> Farbe {
        self.imp().farbe.get()
    }

    pub fn umkehren(&self) {
        let i = self.imp();
        let u = if i.farbe.get() == Farbe::Grau { &i.umkehren } else { &i.farbe_umgekehrt };
        u.set(!u.get());
        i.textur.replace(None);
        self.queue_draw();
        self.imp().melde();
    }

    pub fn einpassen(&self) {
        self.imp().zoom.set(1.0);
        self.imp().versatz.set((0.0, 0.0));
        self.queue_draw();
    }

    /// Dreht oder spiegelt die gezeigte Serie, so wie sie zu sehen ist. None: wieder wie aufgenommen
    pub fn drehe(&self, d: Option<Drehung>) {
        let i = self.imp();
        let Some(s) = i.serie.get() else { return };
        let alt = i.drehung();
        let skala = || i.abbildung().map(|a| a.skala.0);
        let vorher = skala();
        i.drehungen.borrow_mut().insert(s, d.map_or(Drehung::default(), |d| alt.danach(d)));
        // Hochformat passt quer anders in die Fläche
        let q = vorher.zip(skala()).map_or(1.0, |(a, b)| b / a);
        // Die Stelle in der Mitte bleibt dort
        let v = i.versatz.get();
        let v = (v.0 * q, v.1 * q);
        i.versatz.set(d.map_or_else(|| alt.zurueck(v), |d| d.an(v)));
        self.queue_draw();
    }

    /// Merkt sich, was `loesche` entfernt; liefert die Zahl der gelöschten Messungen
    pub fn loesche_mit_rueckweg(&self, loesche: impl FnOnce()) -> usize {
        let i = self.imp();
        let (kugeln, strecken, messungen) = (i.alle_kugeln(), self.strecken(), i.messungen.borrow().clone());
        loesche();
        let (k, s, m) = (i.alle_kugeln(), self.strecken(), i.messungen.borrow());
        let weg = Geloescht {
            kugeln: kugeln.into_iter().flat_map(|(n, v)| v.into_iter().map(move |x| (n, x))).filter(|(n, x)| !k.get(n).is_some_and(|k| k.contains(x))).collect(),
            strecken: strecken.into_iter().filter(|x| !s.contains(x)).collect(),
            messungen: messungen.into_iter().flat_map(|(n, v)| v.into_iter().map(move |x| (n, x))).filter(|(n, x)| !m.get(n).is_some_and(|m| m.contains(x))).collect(),
        };
        let n = weg.kugeln.len() + weg.strecken.len() + weg.messungen.len();
        if n > 0 {
            i.geloescht.borrow_mut().push(weg);
        }
        n
    }

    /// Holt die zuletzt gelöschten Messungen zurück, beim nächsten Mal die davor; inzwischen neue bleiben. Wie viele
    pub fn hole_geloeschte(&self) -> usize {
        let i = self.imp();
        let Some(g) = i.geloescht.borrow_mut().pop() else { return 0 };
        let n = g.kugeln.len() + g.strecken.len() + g.messungen.len();
        g.kugeln.into_iter().for_each(|(s, k)| self.aendere_kugeln(s, |alle| alle.push(k)));
        i.strecken.borrow_mut().extend(g.strecken);
        for (k, m) in g.messungen {
            i.messungen.borrow_mut().entry(k).or_default().push(m);
        }
        i.miss_kugeln();
        self.queue_draw();
        i.melde();
        n
    }

    pub fn loesche_messungen(&self) {
        let i = self.imp();
        if let Some(k) = i.gezeigt.get() {
            i.messungen.borrow_mut().remove(&k);
            i.loesche_kugeln();
        }
        self.queue_draw();
    }

    pub fn setze_beschriftung(&self, an: bool) {
        self.imp().beschriftung.set(an);
        self.queue_draw();
        self.imp().melde();
    }

    /// Fassung von CT und PET für MPR und Felder; das Einzelbild zeigt immer das Original, verglichen wird in zwei Feldern
    pub fn setze_fassung(&self, f: Wunsch) {
        self.imp().fassung.set(f);
        self.imp().melde();
    }

    pub fn fassung(&self) -> Wunsch {
        self.imp().fassung.get()
    }

    pub fn setze_weich(&self, an: bool) {
        self.imp().weich.set(an);
        self.queue_draw();
        self.imp().melde();
    }

    pub fn weich(&self) -> bool {
        self.imp().weich.get()
    }

    pub fn setze_patient(&self, an: bool) {
        self.imp().patient_zeigen.set(an);
        self.queue_draw();
        self.imp().melde();
    }

    /// Auf dem gezeigten Bild ablegen
    pub fn fuege_messung_hinzu(&self, m: Messung) {
        if let Some(k) = self.imp().gezeigt.get() {
            self.imp().messungen.borrow_mut().entry(k).or_default().push(m);
            self.queue_draw();
        }
    }

    /// Spielt die Serie ab oder hält an, im Tempo der Einstellungen. false: nur ein Bild
    pub fn film(&self) -> bool {
        if self.halte_film_an() {
            return true;
        }
        if self.imp().anzahl() < 2 {
            return false;
        }
        let a = self.downgrade();
        let takt = std::time::Duration::from_secs_f64(1.0 / belegung::mit(|b| b.start.film));
        let uhr = glib::timeout_add_local(takt, move || {
            let Some(a) = a.upgrade() else { return glib::ControlFlow::Break };
            let i = a.imp();
            let zu_sehen = a.is_mapped() && !a.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_suspended());
            // Erst weiter, wenn das Bild da ist: Lieber langsamer als Bilder auslassen
            if zu_sehen && (i.gezeigt.get() == i.schluessel()) {
                i.setze_index((i.index.get() + 1) % i.anzahl().max(1));
            }
            glib::ControlFlow::Continue
        });
        self.imp().film.replace(Some(uhr));
        true
    }

    pub fn halte_film_an(&self) -> bool {
        self.imp().film.take().map(glib::SourceId::remove).is_some()
    }

    /// Neues Tempo gilt auch für den laufenden Film
    pub fn film_neu_takten(&self) {
        if self.halte_film_an() {
            self.film();
        }
    }

    fn baue_bedienung(&self) {
        // Nur wenn die Bildfläche den Fokus hat, damit Liste und Menüs ihre Tasten behalten
        let tasten = gtk::EventControllerKey::new();
        let a = self.downgrade();
        tasten.connect_key_pressed(move |t, _, _, _| {
            let um = t.current_event().and_then(|e| e.downcast::<gdk::KeyEvent>().ok()).and_then(|e| belegung::blatt(&e));
            match a.upgrade().zip(um) {
                Some((a, um)) => {
                    a.blaettere(um);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        self.add_controller(tasten);

        let rad = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let a = self.downgrade();
        rad.connect_scroll(move |r, _, dy| {
            let Some(a) = a.upgrade() else { return glib::Propagation::Proceed };
            let i = a.imp();
            // Touchpads liefern Bruchteile in Bildpunkten, Mausräder ganze Schritte
            let dy = if r.unit() == gdk::ScrollUnit::Surface { dy / 25.0 } else { dy };
            match belegung::radzug(r.current_event_state()) {
                Rad::Zoomen => i.zoome(1.15f64.powf(-dy), i.maus.get().unwrap_or_default()),
                Rad::Breite => a.fenstere(-dy * RADWEG, 0.0),
                Rad::Mitte => a.fenstere(0.0, dy * RADWEG),
                Rad::Nichts => {}
                art => {
                    let sum = i.rad.get() + dy;
                    let ganz = sum.trunc();
                    i.rad.set(sum - ganz);
                    a.blaettere(ganz as i64 * if art == Rad::Zehner { 10 } else { 1 });
                }
            }
            glib::Propagation::Stop
        });
        self.add_controller(rad);

        // Inzwischen können in den Feldern Kugeln dazugekommen sein
        self.connect_map(|a| a.imp().miss_kugeln());
        let maus = gtk::EventControllerMotion::new();
        let a = self.downgrade();
        maus.connect_motion(move |_, x, y| {
            if let Some(a) = a.upgrade() {
                a.imp().maus.set(Some((x, y)));
                // Der zweite Schenkel eines Winkels folgt dem Zeiger ohne gehaltene Taste
                if a.imp().laufend.borrow().as_ref().is_some_and(|m| m.punkte.len() == 3) {
                    a.imp().messung_folgt((x, y));
                }
                a.queue_draw();
            }
        });
        let a = self.downgrade();
        maus.connect_leave(move |_| {
            if let Some(a) = a.upgrade() {
                a.imp().maus.set(None);
                a.queue_draw();
            }
        });
        self.add_controller(maus);

        let doppelt = gtk::GestureClick::new();
        let a = self.downgrade();
        doppelt.connect_pressed(move |_, n, _, _| {
            let Some(a) = a.upgrade() else { return };
            a.grab_focus();
            if n == 2 && !a.imp().werkzeug.get().misst() {
                if belegung::doppelt_ist_feld() {
                    a.einpassen();
                } else {
                    belegung::fuehre_aus(&a, &belegung::mit(|b| b.klick("doppelt")), |um| a.blaettere(um));
                }
            }
        });
        self.add_controller(doppelt);

        // Was jede Taste tut, steht in der Belegung
        for (_, _, taste) in belegung::MAUSTASTEN {
            let z = gtk::GestureDrag::new();
            z.set_button(taste);
            let letzte = std::rc::Rc::new(Cell::new((0.0, 0.0)));
            // Gilt für den ganzen Zug, auch wenn Strg vor der Maustaste losgelassen wird
            let zug = std::rc::Rc::new(Cell::new(Zug::Nichts));
            let weit = std::rc::Rc::new(Cell::new(false));
            let (a, l, wz, we) = (self.downgrade(), letzte.clone(), zug.clone(), weit.clone());
            z.connect_drag_begin(move |g, x, y| {
                l.set((0.0, 0.0));
                we.set(false);
                let Some(a) = a.upgrade() else { return };
                let i = a.imp();
                i.rad.set(0.0);
                wz.set(match belegung::zug(taste, g.current_event_state()) {
                    Zug::Werkzeug => match i.werkzeug.get() {
                        Werkzeug::Fenstern => Zug::Fenstern,
                        Werkzeug::Blaettern => Zug::Blaettern,
                        Werkzeug::Verschieben => Zug::Verschieben,
                        Werkzeug::Messen | Werkzeug::Ellipse | Werkzeug::Rechteck | Werkzeug::Winkel => Zug::Messen,
                        Werkzeug::Kugel => Zug::Kugel,
                    },
                    Zug::Grundbild => Zug::Fenstern,
                    z => z,
                });
                match wz.get() {
                    Zug::Messen => i.messung_beginnt((x, y), taste == gdk::BUTTON_PRIMARY),
                    Zug::Kugel => i.kugel_beginnt((x, y)),
                    _ => {}
                }
            });
            let (a, l, wz, we) = (self.downgrade(), letzte, zug.clone(), weit.clone());
            z.connect_drag_update(move |g, x, y| {
                let Some(a) = a.upgrade() else { return };
                let i = a.imp();
                we.set(we.get() || x.hypot(y) > 3.0);
                let (vx, vy) = l.replace((x, y));
                let (dx, dy) = (x - vx, y - vy);
                let start = g.start_point().unwrap_or_default();
                match wz.get() {
                    Zug::Blaettern => {
                        let summe = i.rad.get() + dy / ziehweg(i.anzahl() as f64, a.height() as f64);
                        i.rad.set(summe - summe.trunc());
                        a.blaettere(summe.trunc() as i64);
                    }
                    Zug::Zoomen => i.zoome((-dy / 150.0).exp(), start),
                    Zug::Verschieben => {
                        let v = i.versatz.get();
                        i.versatz.set((v.0 + dx, v.1 + dy));
                        a.queue_draw();
                    }
                    Zug::Messen => {
                        i.messung_folgt((start.0 + x, start.1 + y));
                    }
                    Zug::Kugel => i.kugel_gezogen((start.0 + x, start.1 + y)),
                    Zug::Fenstern => a.fenstere(dx, dy),
                    Zug::Werkzeug | Zug::Grundbild | Zug::Nichts => {}
                }
            });
            let a = self.downgrade();
            z.connect_drag_end(move |_, dx, dy| {
                let Some(a) = a.upgrade() else { return };
                if zug.get() == Zug::Kugel {
                    a.imp().kugel_fertig();
                }
                if zug.get() == Zug::Messen {
                    a.imp().messung_endet(dx.hypot(dy) > 3.0);
                }
                if !weit.get() {
                    belegung::klick(&a, taste, |um| a.blaettere(um));
                }
            });
            self.add_controller(z);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skala_zeigt_genaue_zwischenwerte() {
        assert_eq!([0.0, 1.25, 2.5, 3.75, -160.0, 0.75, 1.0 / 3.0].map(skalenwert), ["0", "1,25", "2,5", "3,75", "-160", "0,75", "0,333"]);
    }

    #[test]
    fn zahlen_mit_gueltigen_stellen() {
        assert_eq!([0.00085, 0.0004, 0.5, 1.25, 7.0, 0.0, -1000.0, 123.4].map(zahl), ["0,000850", "0,000400", "0,500", "1,2", "7", "0", "-1000", "123"]);
        assert_eq!(zahl(1.5e-9), "1,50e-9");
    }
}
