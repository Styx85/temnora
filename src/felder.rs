//! Mehrere Felder im Gleichlauf: verschiedene Serien oder dieselbe in verschiedenen Fenstern. Gekoppelt wird nach dem Ort
//! im Patienten in mm, nie nach der Bildnummer.
mod kugeln;

use crate::anordnung::{Feldplan, Rolle, Seite, auflage, lungenserie};
use crate::ansicht::{Ansicht, GEAENDERT, Werkzeug, komma, schrift, zahl, ziehweg};
use crate::ansicht::RADWEG;
use crate::belegung::{self, Rad, Zug};
use crate::ctbild::Fassung;
use crate::bild::{Fenster, nuklear};
use crate::grenzen::Grenzen;
use crate::eigene::Eigene;
use crate::farbe::{Farbe, faerbe, feinheit, verfeinere};
use crate::geometrie::{Lage, V3, kreuz, skalar};
use crate::mip;
use crate::modell::Serie;
use crate::mpr::{Ebene, messwert, Schnitt, achse, echt, gerade, raster, schneide, spanne};
use crate::mpransicht::name;
use crate::volumen::Volumen;
use adw::subclass::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

type Punkt = (f64, f64);

/// Was ein Feld zeigt. Gekoppelte Felder haben denselben Blick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blick {
    /// Gewählter Ort im Patienten; seine Schicht wird gezeigt
    pub punkt: V3,
    /// Ort in der Mitte des Feldes; None: eingepasst
    pub mitte: Option<V3>,
    pub zoom: f64,
}

/// Ort, mit dem Felder beginnen
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    pub punkt: V3,
    /// Nur die Schicht ist bekannt, die Stelle darin nicht
    pub mittig: bool,
}

#[derive(Default)]
enum Laden {
    #[default]
    Laeuft,
    Da(Arc<Volumen>),
    Fehler(String),
}

/// Eine Serie in einem Feld, als Grundbild oder als Auflage darüber
struct Inhalt {
    ueberlagert: bool,
    serie: Cell<usize>,
    /// Eigene PET-Angaben, mit denen das Volumen geladen ist
    eigene: Cell<Eigene>,
    laden: RefCell<Laden>,
    wartet: RefCell<Option<glib::JoinHandle<()>>>,
    /// Vom Benutzer eingestellt; None: Vorgabe der Rolle
    fenster: Cell<Option<Fenster>>,
    /// Fenster beim Öffnen; spätere Einstellungen ändern es nicht, sonst passten Skala und Bild nicht zusammen
    anfang: Cell<Option<Fenster>>,
    /// Aus dem Inhalt, wenn es keine Vorgabe gibt
    berechnet: Cell<Option<Fenster>>,
    farbe: Cell<Farbe>,
    umkehren: Cell<Option<bool>>,
    /// Hatte das zuletzt geladene Volumen dieser Serie einen SUV?
    hat_suv: Cell<Option<bool>>,
    bild: RefCell<Option<(Schnitt, Vec<f32>)>>,
    /// Verbesserte Fassung des CT oder PET
    besser: RefCell<Option<(Fassung, Arc<Volumen>)>>,
    rechnet_fassung: RefCell<Option<glib::JoinHandle<()>>>,
    fassung_fehlt: Cell<bool>,
    /// Fassung, die zuletzt verlangt wurde
    gewuenscht: Cell<Fassung>,
    /// Nur bei der MIP: woher jeder Bildpunkt stammt
    stellen: RefCell<Vec<u32>>,
    textur: RefCell<Option<gdk::Texture>>,
    /// Um so viel feiner ist `textur` gerechnet
    feinheit: Cell<usize>,
}

/// Koordinate quer zur Ebene im Patienten: z, y oder x wie in der Beschriftung
fn lage(e: Ebene, ort: V3) -> f64 {
    match e {
        Ebene::Axial => ort[2],
        Ebene::Koronar => ort[1],
        Ebene::Sagittal => ort[0],
    }
}

fn startfarbe(serien: &[Serie], serie: usize, ueberlagert: bool) -> Farbe {
    belegung::mit(|b| if ueberlagert { b.start.farbe_fusion } else { serien.get(serie).map_or(Farbe::Grau, |s| b.start.farbe(s)) })
}

impl Inhalt {
    fn neu(serien: &[Serie], serie: usize, ueberlagert: bool) -> Self {
        Inhalt {
            ueberlagert,
            serie: Cell::new(serie),
            eigene: Cell::default(),
            laden: RefCell::default(),
            wartet: RefCell::default(),
            fenster: Cell::default(),
            anfang: Cell::default(),
            berechnet: Cell::default(),
            farbe: Cell::new(startfarbe(serien, serie, ueberlagert)),
            umkehren: Cell::default(),
            hat_suv: Cell::default(),
            bild: RefCell::default(),
            besser: RefCell::default(),
            rechnet_fassung: RefCell::default(),
            fassung_fehlt: Cell::default(),
            gewuenscht: Cell::default(),
            stellen: RefCell::default(),
            textur: RefCell::default(),
            feinheit: Cell::new(1),
        }
    }

    fn volumen(&self) -> Option<Arc<Volumen>> {
        match &*self.laden.borrow() {
            Laden::Da(v) => Some(v.clone()),
            _ => None,
        }
    }

    /// Volumen und Schnitt in der gewünschten Fassung, sobald sie da ist
    fn in_fassung(&self, v: Arc<Volumen>, s: Schnitt) -> (Arc<Volumen>, Schnitt) {
        match &*self.besser.borrow() {
            Some((fassung, besser)) => (besser.clone(), Schnitt { fassung: fassung.nummer(), ..s }),
            None => (v, s),
        }
    }

    fn wechsle(&self, serien: &[Serie], serie: usize) {
        self.farbe.set(startfarbe(serien, serie, self.ueberlagert));
        self.serie.set(serie);
        self.fenster.set(None);
        self.anfang.set(None);
        self.umkehren.set(None);
        self.hat_suv.set(None);
        self.berechnet.set(None);
    }

    /// Dunkel für viel ist beim PET in Grau üblich
    fn dunkelt(&self) -> bool {
        let ueblich = || !self.ueberlagert && self.farbe.get() == Farbe::Grau && self.volumen().is_some_and(|v| suv(&v).is_some());
        self.umkehren.get().unwrap_or_else(ueblich)
    }

    /// Bildpunkt an einem Ort, wenn dort ein Messwert steht
    fn bildpunkt(&self, ort: V3) -> Option<usize> {
        let bild = self.bild.borrow();
        let (s, werte) = bild.as_ref()?;
        let [x, y] = s.punkt_von(ort).0.map(f64::round);
        let innen = x >= 0.0 && y >= 0.0 && x < s.masse[0] as f64 && y < s.masse[1] as f64;
        innen.then(|| y as usize * s.masse[0] + x as usize).filter(|n| werte[*n].is_finite())
    }

    /// Messwert an einem Ort des gezeigten Schnitts
    fn wert(&self, ort: V3) -> Option<String> {
        let (v, bild) = (self.volumen()?, self.bild.borrow());
        let (s, werte) = bild.as_ref()?;
        let (mut p, _) = s.punkt_von(ort);
        // Entlang der Aufnahme den nächsten echten Bildpunkt nennen
        let echt = echt(&v, s);
        if echt {
            p = s.punkt_von(v.gitter.ort(v.gitter.index(s.ort_von(p[0], p[1])).map(f64::round))).0;
        }
        let n = self.bildpunkt(s.ort_von(p[0], p[1]))?;
        let w = messwert(&v, suv(&v), s, werte, n % s.masse[0], n / s.masse[0])?;
        let t = self.beschrifte(&v, w);
        Some(if echt { t } else { t + "\n(interpoliert)" })
    }

    fn beschrifte(&self, v: &Volumen, w: f32) -> String {
        if suv(v).is_some() { format!("SUV {}", komma(w as f64, 2)) } else { format!("{} {}", zahl(w as f64), v.einheit) }
    }

    fn fenstertext(&self, f: Fenster) -> Option<String> {
        let (v, von, bis) = (self.volumen()?, f.mitte - f.breite / 2.0, f.mitte + f.breite / 2.0);
        Some(match suv(&v) {
            Some(_) => format!("SUV {} bis {}", zahl(von), zahl(bis)),
            None => format!("Fenster {} / {} {}", zahl(f.mitte), zahl(f.breite), v.einheit),
        })
    }
}

fn modalitaet(serien: &[Serie], x: &Inhalt) -> String {
    serien.get(x.serie.get()).map(|s| s.modalitaet.clone()).unwrap_or_default()
}

impl Drop for Inhalt {
    fn drop(&mut self) {
        for w in [self.wartet.take(), self.rechnet_fassung.take()].into_iter().flatten() {
            w.abort();
        }
    }
}

struct Feld {
    plan: Feldplan,
    blick: Cell<Blick>,
    /// Nur die Schicht ist bekannt; das Kreuz kommt in die Bildmitte, sobald das Volumen da ist
    mittig: Cell<bool>,
    grund: Inhalt,
    /// Bei der Fusion das PET
    auflage: Option<Inhalt>,
    /// Gewünschter Blickwinkel der MIP in Grad
    winkel: Cell<f64>,
    /// Winkel des gezeigten Bilds. Beschriftung, Zeiger und Klick richten sich danach, bis das neue Bild da ist
    gezeigt: Cell<f64>,
}

/// Ohne Zusatz ist immer das Grundbild gemeint
impl std::ops::Deref for Feld {
    type Target = Inhalt;
    fn deref(&self) -> &Inhalt {
        &self.grund
    }
}

impl Feld {
    fn ist_mip(&self) -> bool {
        self.plan.rolle == Rolle::Mip
    }

    /// Richtung des Bilds nach rechts und unten im Patienten
    fn achsen(&self) -> [V3; 2] {
        if self.ist_mip() { mip::achsen(self.gezeigt.get()) } else { self.plan.ebene.achsen() }
    }

    /// Gewünschter Winkel in ganzen Grad
    fn soll_winkel(&self) -> f64 {
        self.winkel.get().round().rem_euclid(360.0)
    }

    /// Das Bild unter diesem Winkel ist da. Der Ausschnitt bleibt auf dem Schirm stehen, der Patient dreht sich um die Mitte
    fn zeige_winkel(&self, winkel: f64) {
        let alt = self.achsen();
        self.gezeigt.set(winkel);
        if let (Some(v), Some(m)) = (self.volumen(), self.blick.get().mitte) {
            let (neu, vm) = (self.achsen(), v.gitter.ort(v.masse.map(|n| (n as f64 - 1.0) / 2.0)));
            let d = std::array::from_fn(|k| m[k] - vm[k]);
            let (a, b) = (skalar(d, alt[0]), skalar(d, alt[1]));
            self.blick.set(Blick { mitte: Some(std::array::from_fn(|k| vm[k] + neu[0][k] * a + neu[1][k] * b)), ..self.blick.get() });
        }
    }

    fn inhalte(&self) -> impl Iterator<Item = &Inhalt> {
        std::iter::once(&self.grund).chain(&self.auflage)
    }

    /// Worum es im Feld geht: bei der Fusion das PET
    fn oberster(&self) -> &Inhalt {
        self.auflage.as_ref().unwrap_or(&self.grund)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ziehen {
    Nichts,
    /// Bei der Fusion das PET, mit `true` das CT
    Fenstern(bool),
    Verschieben,
    Zoomen,
    Drehen,
    Blaettern,
    Kugel,
    Strecke,
}

/// Anklickbare Beschriftung: öffnet die Auswahl für Fenster und Farben
#[derive(Clone, Copy)]
struct Fleck {
    feld: usize,
    ueberlagert: bool,
    platz: (f64, f64, f64, f64),
}

impl Fleck {
    fn trifft(&self, p: Punkt) -> bool {
        let (x, y, w, h) = self.platz;
        p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h
    }
}

#[derive(Default)]
pub struct Innen {
    kugeln: kugeln::Stand,
    quelle: glib::WeakRef<Ansicht>,
    felder: RefCell<Vec<Feld>>,
    serien: RefCell<Arc<Vec<Serie>>>,
    /// Zählt jede Änderung der Belegung; Ergebnisse von davor gelten nicht mehr
    stand: Cell<u64>,
    /// Zuletzt benutztes Feld (Klick, Ziehen, Rad)
    aktiv: Cell<usize>,
    maus: Cell<Option<Punkt>>,
    rad: Cell<f64>,
    getrennt: Cell<bool>,
    /// Dreht die MIP von selbst
    film: RefCell<Option<glib::SourceId>>,
    /// Auch ohne gemeinsames Bezugssystem koppeln
    erzwungen: Cell<bool>,
    /// Der Überlagerungen, 0 bis 1
    deckkraft: Cell<f64>,
    /// Zählt neue Anordnungen; ein begonnenes Ziehen gilt nur für die alte
    belegung: Cell<u64>,
    rechnet: Cell<bool>,
    dauer: Cell<Duration>,
    /// Dieses Feld füllt allein die ganze Fläche
    gross: Cell<Option<usize>>,
    bei_gross: RefCell<Option<Box<dyn Fn(bool)>>>,
    flecken: RefCell<Vec<Fleck>>,
    /// Blick aller Felder vor dem ersten Klick; ein Doppelklick soll das Kreuz nicht versetzen
    vorher: RefCell<Vec<(Blick, bool)>>,
    doppelt: Cell<bool>,
    /// Über diesem Feld schwebt eine Serie aus der Liste
    ablage: Cell<Option<usize>>,
    bei_ablage: RefCell<Option<Box<dyn Fn(usize, u64)>>>,
}

#[glib::object_subclass]
impl ObjectSubclass for Innen {
    const NAME: &'static str = "TemnoraFelder";
    type Type = Felder;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for Innen {
    fn constructed(&self) {
        self.parent_constructed();
        self.deckkraft.set(belegung::mit(|b| b.start.deckkraft));
        let o = self.obj();
        o.set_focusable(true);
        o.set_hexpand(true);
        o.set_vexpand(true);
        o.set_overflow(gtk::Overflow::Hidden);
        o.baue_bedienung();
    }

    fn dispose(&self) {
        while let Some(k) = self.obj().first_child() {
            k.unparent();
        }
    }
}

impl WidgetImpl for Innen {
    fn snapshot(&self, s: &gtk::Snapshot) {
        self.zeichne(s);
    }
}

glib::wrapper! {
    pub struct Felder(ObjectSubclass<Innen>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kopplung {
    Ja,
    /// Nur weil der Benutzer es so will
    Erzwungen,
    Nein,
    /// Kein gemeinsames Bezugssystem
    Fremd,
}

/// Momentaufnahme eines Feldes für Oberflächentests
#[derive(Debug, Clone, PartialEq)]
pub struct Feldzustand {
    pub serie: usize,
    pub blick: Blick,
    /// Mitte der gezeigten Schicht quer zum Bild in mm; None: hier gibt es keine Schicht
    pub tiefe: Option<f64>,
    pub wert: Option<String>,
    /// Nummer der gezeigten Fassung des Grundbilds, 0 ist das Original
    pub fassung: u8,
    pub fenster: Option<Fenster>,
    pub je_mm: f64,
    pub hinweise: Vec<String>,
    pub gekoppelt: bool,
    pub farbe: Farbe,
    /// Serie, Fenster und Tiefe der Auflage; Tiefe None: nichts überlagert
    pub auflage: Option<(usize, Option<Fenster>, Option<f64>)>,
}

/// Drehung der MIP je Raste des Mausrads und je Bild des Films, in Grad
const SCHRITT: f64 = 6.0;

fn gleicher_patient(serien: &[Serie], a: usize, b: usize) -> bool {
    let person = |i: usize| serien.get(i).map(|s| (&s.patient_id, &s.patient));
    person(a) == person(b)
}

/// Haben beide Serien dasselbe, bekannte Bezugssystem? Zwei Patienten nie, auch nicht bei gleicher Kennung.
fn gleicher_bezug(serien: &[Serie], a: usize, b: usize) -> bool {
    let bezug = |i: usize| serien.get(i).map(|s| s.bezug.as_str()).filter(|b| !b.is_empty());
    a == b || (gleicher_patient(serien, a, b) && bezug(a).is_some_and(|x| bezug(b) == Some(x)))
}

/// Eine Stelle der mittleren Schicht
fn mittlere_schicht(s: &Serie) -> Option<V3> {
    Some(s.bilder.get(s.bilder.len() / 2)?.lage?.ort)
}

/// Fenster für Messwerte ohne übliche Vorgabe, aus gleichmäßig verteilten Stichproben
fn fenster_aus(v: &Volumen) -> Option<Fenster> {
    let schritt = (v.werte.len() / 50_000).max(1) | 1;
    let mut w: Vec<f32> = v.werte.iter().step_by(schritt).copied().filter(|x| x.is_finite()).collect();
    w.sort_by(f32::total_cmp);
    let bei = |a: f64| w.get(((w.len().max(1) - 1) as f64 * a) as usize).map(|x| *x as f64);
    let (von, bis) = (bei(0.01)?.min(0.0), bei(0.995)?);
    Some(Fenster { mitte: (von + bis) / 2.0, breite: (bis - von).max(1e-6) })
}

/// Der Schnitt einer Serie an einem Ort. None: Dort hat sie keine Schicht. Bei gerader Aufnahme ist es die echte Schicht,
/// zu deren Dicke der Ort gehört.
fn schnitt_bei(v: &Volumen, achsen: [V3; 2], punkt: V3) -> Option<Schnitt> {
    let n = kreuz(achsen[0], achsen[1]);
    let ort = match achse(v, n).filter(|_| gerade(v, achsen)) {
        Some(a) => {
            let mut i = v.gitter.index(punkt);
            let letzte = v.masse[a] as f64 - 1.0;
            if !(i[a] >= -0.5 - 1e-6 && i[a] <= letzte + 0.5 + 1e-6) {
                return None;
            }
            i[a] = i[a].round().clamp(0.0, letzte);
            v.gitter.ort(i)
        }
        None => return schnitt_durch(v, achsen, punkt),
    };
    Some(Schnitt::durch(v, achsen, ort, raster(v, achsen)))
}

/// Schnitt genau durch diesen Ort, zwischen den Schichten interpoliert. None: außerhalb der Aufnahme
fn schnitt_durch(v: &Volumen, achsen: [V3; 2], ort: V3) -> Option<Schnitt> {
    let n = kreuz(achsen[0], achsen[1]);
    let (s, d) = (spanne(v, n), skalar(ort, n));
    (d >= s.0 && d <= s.1).then(|| Schnitt::durch(v, achsen, ort, raster(v, achsen)))
}

/// Abstand der Schichten quer zum Bild
fn schichtabstand(v: &Volumen, n: V3) -> f64 {
    let a = (0..3).max_by(|a, b| skalar(v.gitter.achsen[*a], n).abs().total_cmp(&skalar(v.gitter.achsen[*b], n).abs())).unwrap_or(2);
    v.gitter.schritt[a]
}

fn suv(v: &Volumen) -> Option<&[f64]> {
    v.suv.as_ref()?.as_ref().ok().map(Vec::as_slice)
}

impl Innen {
    /// (links, oben, Breite, Höhe) eines Feldes mit schmalem Rand zum Nachbarn
    fn flaeche(&self, i: usize) -> (f64, f64, f64, f64) {
        let (x, y, b, t) = self.flaeche_mit_rand(i);
        let rand = |ende: f64, ganz: i32| if ende < ganz as f64 - 0.5 { 3.0 } else { 0.0 };
        (x, y, (b - rand(x + b, self.obj().width())).max(1.0), (t - rand(y + t, self.obj().height())).max(1.0))
    }

    fn flaeche_mit_rand(&self, i: usize) -> (f64, f64, f64, f64) {
        let (w, h) = (self.obj().width() as f64, self.obj().height() as f64);
        let f = self.felder.borrow();
        if self.gross.get() == Some(i) {
            return (0.0, 0.0, w, h);
        }
        let Some([x, y, b, t]) = f.get(i).map(|f| f.plan.platz) else { return (0.0, 0.0, 1.0, 1.0) };
        if w >= h { (x * w, y * h, b * w, t * h) } else { (y * w, x * h, t * w, b * h) }
    }

    fn zu_sehen(&self, i: usize) -> bool {
        self.gross.get().is_none_or(|g| g == i)
    }

    fn feld_bei(&self, p: Punkt) -> Option<usize> {
        (0..self.felder.borrow().len()).filter(|i| self.zu_sehen(*i)).find(|i| {
            let (x, y, w, h) = self.flaeche(*i);
            p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h
        })
    }

    /// Für Tasten das Feld unter dem Zeiger. Steht er woanders, etwa auf dem Weg zu Liste oder Menü, das zuletzt benutzte.
    fn ziel(&self) -> usize {
        self.maus.get().and_then(|m| self.feld_bei(m)).unwrap_or(self.aktiv.get())
    }

    fn kopplung(&self, i: usize, j: usize) -> Kopplung {
        let f = self.felder.borrow();
        let (Some(a), Some(b)) = (f.get(i), f.get(j)) else { return Kopplung::Nein };
        if i == j {
            return Kopplung::Ja;
        }
        if self.getrennt.get() || a.plan.gruppe != b.plan.gruppe {
            return Kopplung::Nein;
        }
        if gleicher_bezug(&self.serien.borrow(), a.serie.get(), b.serie.get()) {
            Kopplung::Ja
        } else if self.erzwungen.get() && gleicher_patient(&self.serien.borrow(), a.serie.get(), b.serie.get()) {
            Kopplung::Erzwungen
        } else {
            Kopplung::Fremd
        }
    }

    /// Alle Felder, die mit diesem laufen, es selbst eingeschlossen
    fn gruppe(&self, i: usize) -> Vec<usize> {
        let n = self.felder.borrow().len();
        (0..n).filter(|j| matches!(self.kopplung(i, *j), Kopplung::Ja | Kopplung::Erzwungen)).collect()
    }

    fn blick(&self, i: usize) -> Option<Blick> {
        self.felder.borrow().get(i).map(|f| f.blick.get())
    }

    /// Ändert den Blick eines Feldes und aller, die mitlaufen
    fn schaue(&self, i: usize, b: Blick) {
        let felder = self.felder.borrow();
        for j in self.gruppe(i) {
            // Ausschnitt und Maßstab einer MIP sind andere als die der Schichten; gemeinsam ist der Ort
            let gleich = felder[i].ist_mip() == felder[j].ist_mip();
            felder[j].blick.set(if gleich { b } else { Blick { punkt: b.punkt, ..felder[j].blick.get() } });
            felder[j].mittig.set(felder[i].mittig.get());
        }
        drop(felder);
        self.rechne();
        self.obj().queue_draw();
    }

    /// Mitte des Bildausschnitts und Bildschirmpunkte je mm. Eingepasst wird so, dass jede Serie der Gruppe in dieses Feld
    /// passt: Gleich große Felder haben dann denselben Maßstab, ein größeres zeigt dasselbe größer.
    fn ausschnitt(&self, i: usize) -> Option<(V3, f64)> {
        let b = self.blick(i)?;
        let (mitte, passt) = self.einpassung(i, true)?;
        Some((b.mitte.unwrap_or(mitte), passt * b.zoom))
    }

    /// Mitte und Maßstab, bei denen der Körper (oder die ganze Aufnahme) gerade in das Feld passt
    fn einpassung(&self, i: usize, koerper: bool) -> Option<(V3, f64)> {
        let gruppe = self.gruppe(i);
        let felder = self.felder.borrow();
        let mip = felder.get(i)?.ist_mip();
        // Die MIP füllt ihr Feld nach dem eigenen Volumen und bleibt beim Drehen gleich groß
        let volumen: Vec<Arc<Volumen>> = gruppe.iter().filter(|j| !mip || **j == i).filter(|j| mip || !felder[**j].ist_mip()).filter_map(|j| felder[*j].volumen()).collect();
        let mut mitte = volumen.first()?.kastenmitte(koerper);
        let [r, u] = felder[i].achsen();
        // Der Rand zum Nachbarn fehlt beim letzten Feld; hier zählt er überall, damit der Maßstab gleich ist
        let (_, _, w, h) = self.flaeche_mit_rand(i);
        let (w, h) = ((w - 3.0).max(1.0), (h - 3.0).max(1.0));
        let spanne = |a: V3| volumen.iter().map(|v| v.umfang(a, koerper)).fold((f64::INFINITY, f64::NEG_INFINITY), |s, t| (s.0.min(t.0), s.1.max(t.1)));
        if !mip {
            for a in [r, u] {
                let (s, m) = (spanne(a), skalar(mitte, a));
                mitte = std::array::from_fn(|k| mitte[k] + a[k] * ((s.0 + s.1) / 2.0 - m));
            }
        }
        let halb = |a: V3| {
            let (s, m) = (spanne(a), skalar(mitte, a));
            (s.1 - m).max(m - s.0).max(1e-3)
        };
        let quer = if mip { (0..12).map(|k| halb(mip::achsen(k as f64 * 15.0)[0])).fold(0.0, f64::max) } else { halb(r) };
        Some((mitte, (w / 2.0 / quer).min(h / 2.0 / halb(u))))
    }

    fn auf_flaeche(&self, i: usize, ort: V3) -> Option<Punkt> {
        let (mitte, je) = self.ausschnitt(i)?;
        let [r, u] = self.felder.borrow().get(i)?.achsen();
        let (x, y, w, h) = self.flaeche(i);
        let d: V3 = std::array::from_fn(|k| ort[k] - mitte[k]);
        Some((x + w / 2.0 + skalar(d, r) * je, y + h / 2.0 + skalar(d, u) * je))
    }

    /// Ort unter einer Stelle der Fläche, in der Tiefe des gewählten Punkts
    fn ort_bei(&self, i: usize, p: Punkt) -> Option<V3> {
        let (mitte, je) = self.ausschnitt(i)?;
        let [r, u] = self.felder.borrow().get(i)?.achsen();
        let n = kreuz(r, u);
        let (x, y, w, h) = self.flaeche(i);
        let (a, b) = ((p.0 - x - w / 2.0) / je, (p.1 - y - h / 2.0) / je);
        let punkt = self.blick(i)?.punkt;
        let tief = skalar(punkt, n) - skalar(mitte, n);
        Some(std::array::from_fn(|k| mitte[k] + r[k] * a + u[k] * b + n[k] * tief))
    }

    /// Ort im Patienten, um den es an dieser Stelle geht: in der MIP der des Maximums, sonst der in der Schicht
    fn treffer(&self, i: usize, p: Punkt) -> Option<V3> {
        let ort = self.ort_bei(i, p)?;
        let felder = self.felder.borrow();
        let f = felder.get(i)?;
        if !f.ist_mip() {
            return Some(ort);
        }
        mip::ort(&*f.volumen()?, f.stellen.borrow().get(f.bildpunkt(ort)?).copied()?)
    }

    /// Dreht die MIP; ohne Bild gibt es nichts zu drehen
    fn drehe(&self, i: usize, grad: f64) {
        let felder = self.felder.borrow();
        let Some(f) = felder.get(i).filter(|f| f.ist_mip() && f.bild.borrow().is_some()) else { return };
        f.winkel.set((f.winkel.get() + grad).rem_euclid(360.0));
        drop(felder);
        self.rechne();
    }

    /// Dreht um ganze Schritte und rastet auf ihnen ein, damit „von vorn“ immer wieder erreichbar ist
    fn drehe_schritte(&self, i: usize, um: f64) {
        let Some(w) = self.felder.borrow().get(i).map(|f| f.winkel.get()) else { return };
        self.drehe(i, ((w / SCHRITT + um).round() * SCHRITT) - w);
    }

    /// Was die Inhalte eines Feldes zeigen sollen, Grundbild zuerst
    fn soll(&self, i: usize) -> Vec<Option<(Arc<Volumen>, Schnitt)>> {
        let felder = self.felder.borrow();
        let Some(f) = felder.get(i) else { return Vec::new() };
        if f.ist_mip() {
            return vec![f.volumen().and_then(|v| Some((mip::bild(&v, f.soll_winkel())?, v))).map(|(s, v)| (v, s))];
        }
        let achsen = f.achsen();
        let grund = f.volumen().and_then(|v| Some((schnitt_bei(&v, achsen, f.blick.get().punkt)?, v))).map(|(s, v)| f.grund.in_fassung(v, s));
        let mut z = vec![grund];
        if let Some(a) = &f.auflage {
            // Genau in der Ebene des Grundbilds: Die nächste PET-Schicht läge bis zu einem halben Abstand daneben
            let darf = gleicher_bezug(&self.serien.borrow(), f.serie.get(), a.serie.get());
            let ebene = z[0].as_ref().map(|(_, s)| s.ort).filter(|_| darf);
            z.push(a.volumen().zip(ebene).and_then(|(v, ort)| Some((schnitt_durch(&v, achsen, ort)?, v))).map(|(s, v)| a.in_fassung(v, s)));
        }
        z
    }

    /// Rechnet alle geänderten Bilder und zeigt sie erst zusammen: Keines läuft den anderen nach
    fn rechne(&self) {
        if self.rechnet.get() {
            return;
        }
        let felder = self.felder.borrow();
        let soll: Vec<_> = (0..felder.len()).flat_map(|i| self.soll(i)).collect();
        let ist: Vec<_> = felder.iter().flat_map(Feld::inhalte).map(|f| f.bild.borrow().as_ref().map(|b| b.0)).collect();
        let mips: Vec<bool> = felder.iter().flat_map(|f| f.inhalte().map(|_| f.ist_mip())).collect();
        let winkel: Vec<f64> = felder.iter().map(Feld::soll_winkel).collect();
        drop(felder);
        if soll.iter().map(|s| s.as_ref().map(|s| s.1)).eq(ist.iter().copied()) {
            return;
        }
        let leer: Vec<bool> = soll.iter().map(Option::is_none).collect();
        let auftrag: Vec<_> = soll.into_iter().zip(ist).zip(mips).map(|((s, ist), mip)| (s.filter(|s| Some(s.1) != ist), mip)).collect();
        self.rechnet.set(true);
        let (stand, beginn, schwach) = (self.stand.get(), Instant::now(), self.obj().downgrade());
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                let nie = AtomicBool::new(false);
                let eines = |((v, s), mip): ((Arc<Volumen>, Schnitt), bool)| {
                    if mip {
                        return mip::rechne(&v, suv(&v), &s).map(|m| (s, m.werte, m.stellen));
                    }
                    Some((s, schneide(&v, suv(&v), &s, &nie)?, Vec::new()))
                };
                auftrag.into_iter().map(|(a, mip)| a.and_then(|a| eines((a, mip)))).collect::<Vec<_>>()
            })
            .await;
            let Some(o) = schwach.upgrade() else { return crate::vorrat::raeume() };
            let ich = o.imp();
            ich.rechnet.set(false);
            if ich.stand.get() != stand {
                // Die Rechnung hielt bis eben Volumen fest, die niemand mehr zeigt
                crate::vorrat::raeume();
            }
            if ich.stand.get() == stand {
                let felder = ich.felder.borrow();
                let inhalte = felder.iter().flat_map(Feld::inhalte);
                match r {
                    Ok(bilder) => {
                        let neue: Vec<bool> = bilder.iter().map(Option::is_some).collect();
                        for ((f, b), _) in inhalte.zip(bilder).zip(leer).filter(|((_, b), leer)| b.is_some() || *leer) {
                            let (bild, stellen) = b.map_or((None, Vec::new()), |(s, w, x)| (Some((s, w)), x));
                            f.bild.replace(bild);
                            f.stellen.replace(stellen);
                            f.textur.replace(None);
                        }
                        let mut n = 0;
                        for (f, w) in felder.iter().zip(winkel) {
                            if f.ist_mip() && neue.get(n) == Some(&true) {
                                f.zeige_winkel(w);
                            }
                            n += f.inhalte().count();
                        }
                    }
                    Err(_) => inhalte.for_each(|f| {
                        f.bild.replace(None);
                        f.laden.replace(Laden::Fehler("Schnitt konnte nicht gerechnet werden".into()));
                    }),
                }
                ich.dauer.set(beginn.elapsed());
            }
            o.queue_draw();
            ich.rechne();
        });
    }

    /// Lädt das Volumen eines Feldes; dieselbe Serie liegt auch in mehreren Feldern nur einmal im Speicher
    fn lade(&self, i: usize, auflage: bool) {
        self.stand.set(self.stand.get() + 1);
        let felder = self.felder.borrow();
        let Some(f) = felder[i].inhalte().nth(auflage as usize) else { return };
        let (serien, serie) = (self.serien.borrow().clone(), f.serie.get());
        let eigene = self.quelle.upgrade().map(|q| q.eigene_von(serie)).unwrap_or_default();
        f.eigene.set(eigene);
        f.laden.replace(Laden::Laeuft);
        f.bild.replace(None);
        // Die verbesserte Fassung gehört zum alten Volumen, auch wenn die neue Serie genauso groß ist und gleich liegt
        f.besser.replace(None);
        if let Some(w) = f.rechnet_fassung.take() {
            w.abort();
        }
        f.stellen.take();
        f.textur.replace(None);
        // Eine Auflage gehört zu genau diesem Grundbild
        if let Some(a) = felder[i].auflage.as_ref().filter(|_| !auflage) {
            a.bild.replace(None);
            a.textur.replace(None);
        }
        let schwach = self.obj().downgrade();
        let wartet = glib::spawn_future_local(async move {
            let r = crate::vorrat::hole(&serien, serie, eigene).await;
            let Some(o) = schwach.upgrade() else { return };
            let ich = o.imp();
            {
                let felder = ich.felder.borrow();
                let (feld, Some(f)) = (&felder[i], felder[i].inhalte().nth(auflage as usize)) else { return };
                f.wartet.take();
                f.laden.replace(match r {
                    // Richtungen bedeuten bei Tieren etwas anderes, eine Kopplung nach Ort wäre irreführend
                    Ok(v) if v.tier => Laden::Fehler("Mehrere Felder gibt es nur für Menschen, die Richtungen sind bei Tieren andere".into()),
                    Ok(v) => {
                        if feld.mittig.get() && !auflage && !feld.ist_mip() {
                            // Entlang der Schichtrichtung bleibt der Ort, quer dazu geht es in die Mitte; auch in koronaren Feldern
                            let n = v.gitter.achsen[2];
                            let (m, mut b) = (v.gitter.ort(v.masse.map(|n| (n as f64 - 1.0) / 2.0)), feld.blick.get());
                            let weg = skalar(b.punkt, n) - skalar(m, n);
                            b.punkt = std::array::from_fn(|k| m[k] + n[k] * weg);
                            // Für alle, die mitlaufen: Ihre Bildfelder können andere Mitten haben
                            for j in ich.gruppe(i).into_iter().filter(|j| felder[*j].mittig.take()) {
                                let gleich = felder[j].ist_mip() == feld.ist_mip();
                                felder[j].blick.set(if gleich { b } else { Blick { punkt: b.punkt, ..felder[j].blick.get() } });
                            }
                        }
                        if feld.ist_mip() && ich.gruppe(i).len() == 1 && feld.mittig.take() {
                            feld.blick.set(Blick { punkt: v.gitter.ort(v.masse.map(|n| (n as f64 - 1.0) / 2.0)), ..feld.blick.get() });
                        }
                        // Ein Fenster in SUV gilt nicht für Bq/ml und umgekehrt
                        let suv = suv(&v).is_some();
                        if f.hat_suv.replace(Some(suv)).is_some_and(|alt| alt != suv) {
                            f.fenster.set(None);
                            f.anfang.set(None);
                            f.umkehren.set(None);
                        }
                        f.berechnet.set(fenster_aus(&v));
                        Laden::Da(v)
                    }
                    Err(e) => Laden::Fehler(e),
                });
            }
            ich.hole_fassung(i, auflage);
            ich.rechne();
            o.queue_draw();
        });
        if let Some(alt) = f.wartet.replace(Some(wartet)) {
            alt.abort();
        }
    }

    /// Geltendes Fenster und woher es kommt
    fn fenster(&self, f: &Feld, inhalt: &Inhalt) -> Option<(Fenster, &'static str)> {
        if let Some(x) = inhalt.fenster.get() {
            return Some((x, ""));
        }
        // The comparison starts with the window of the single image, which may only approximate a table in the file
        if let Some(x) = inhalt.anfang.get().filter(|_| f.plan.seite.is_some()) {
            return Some((x, self.quelle.upgrade().map_or("", |q| q.fenster_zusatz())));
        }
        if self.serien.borrow().get(inhalt.serie.get())?.modalitaet == "CT" {
            inhalt.anfang.set(inhalt.anfang.get().or_else(|| f.plan.rolle.fenster()).or_else(|| Rolle::Weichteil.fenster()));
            return inhalt.anfang.get().map(|x| (x, ""));
        }
        if suv(&*inhalt.volumen()?).is_some() {
            inhalt.anfang.set(inhalt.anfang.get().or_else(|| Some(crate::ansicht::pet_fenster())));
            return inhalt.anfang.get().map(|x| (x, ""));
        }
        Some((inhalt.berechnet.get()?, " (berechnet)"))
    }

    /// Werte dieses Feldes unter dem Zeiger, der über Feld `von` steht; bei der Fusion beide
    fn wert(&self, i: usize, von: usize, ort: V3) -> Option<String> {
        let felder = self.felder.borrow();
        let (f, g) = (felder.get(i)?, felder.get(von)?);
        if f.ist_mip() || g.ist_mip() {
            // Ein Ort aus der MIP liegt meist nicht in der gezeigten Schicht, und einer aus der Schicht ist selten das
            // Maximum seiner Linie: Jede Seite nennt nur ihren eigenen Wert
            if i != von {
                return None;
            }
            let punkt = f.bildpunkt(self.ort_bei(i, self.maus.get()?)?)?;
            let bild = f.bild.borrow();
            return Some(f.beschrifte(&*f.volumen()?, bild.as_ref()?.1[punkt]));
        }
        let z: Vec<String> = felder.get(i)?.inhalte().filter_map(|f| f.wert(ort)).collect();
        (!z.is_empty()).then(|| z.join("\n"))
    }

    /// Ort unter dem Zeiger und das Feld, in dem er steht
    fn zeiger(&self) -> Option<(usize, V3)> {
        let m = self.maus.get()?;
        let i = self.feld_bei(m)?;
        Some((i, self.treffer(i, m)?))
    }

    /// Verbesserte Fassung von CT oder PET holen oder wieder das Original zeigen
    fn hole_fassung(&self, i: usize, auflage: bool) {
        let felder = self.felder.borrow();
        // Die MIP und die Vergleichsseite zeigen immer das Original
        let Some(x) = felder.get(i).filter(|f| !f.ist_mip() && f.plan.seite != Some(Seite::Original)).and_then(|f| f.inhalte().nth(auflage as usize)) else { return };
        let v = x.volumen();
        let f = self.quelle.upgrade().zip(v.as_ref()).map(|(q, v)| q.fassung().fuer(v)).unwrap_or_default();
        // Der Schalter des anderen Verfahrens ändert hier nichts; die laufende Rechnung finge sonst von vorn an
        if x.gewuenscht.replace(f) == f && x.rechnet_fassung.borrow().is_some() {
            return;
        }
        x.fassung_fehlt.set(false);
        if let Some(w) = x.rechnet_fassung.take() {
            w.abort();
        }
        let Some(v) = v.filter(|v| !f.original() && crate::ctbild::geht(v).is_ok()) else {
            x.besser.replace(None);
            return;
        };
        let schwach = self.obj().downgrade();
        let w = glib::spawn_future_local(async move {
            let (soll, grob) = (f, crate::ctbild::vorschau(&v, f));
            for f in grob.into_iter().chain([f]) {
                let neu = crate::ctbild::hole(v.clone(), f).await;
                let Some(o) = schwach.upgrade() else { return };
                let ich = o.imp();
                // Ein Serienwechsel in einem anderen Feld ändert hier nichts
                let gilt = ich.quelle.upgrade().is_some_and(|q| q.fassung().fuer(&v) == soll);
                let mut fertig = false;
                if let Some(x) = ich.felder.borrow().get(i).and_then(|f| f.inhalte().nth(auflage as usize)).filter(|x| gilt && x.volumen().is_some_and(|x| Arc::ptr_eq(&x, &v))) {
                    if !f.vorschau {
                        x.rechnet_fassung.take();
                        fertig = grob.is_some() && neu.is_some();
                    }
                    x.fassung_fehlt.set(neu.is_none() && !f.vorschau);
                    x.besser.replace(neu.map(|n| (f, n)));
                }
                // Erst melden, wenn auch die anderen Felder so weit sind
                let pet = crate::ctbild::ist_pet(&v);
                let offen = |x: &Inhalt| x.rechnet_fassung.borrow().is_some() && x.volumen().is_some_and(|v| crate::ctbild::ist_pet(&v) == pet);
                if fertig && !ich.felder.borrow().iter().flat_map(Feld::inhalte).any(offen) {
                    let _ = o.activate_action("win.fassung-fertig", Some(&crate::ctbild::fertigtext(&v, soll).to_variant()));
                }
                ich.rechne();
                o.queue_draw();
            }
        });
        x.rechnet_fassung.replace(Some(w));
    }

    fn fassungstext(&self, x: &Inhalt, v: &Arc<Volumen>) -> Option<String> {
        let soll = self.quelle.upgrade().map(|q| q.fassung().fuer(v)).unwrap_or_default();
        let ist = Fassung::aus_nummer(x.bild.borrow().as_ref().map_or(0, |b| b.0.fassung));
        crate::mpransicht::fassungstext(v, soll, ist, x.fassung_fehlt.get(), &*self.obj())
    }

    /// Einschränkungen, die immer im Feld stehen
    fn hinweise(&self, i: usize) -> Vec<String> {
        let felder = self.felder.borrow();
        let Some(f) = felder.get(i) else { return Vec::new() };
        let serien = self.serien.borrow();
        let mut z = Vec::new();
        match &*f.laden.borrow() {
            Laden::Laeuft => z.push("Bilder werden geladen …".into()),
            Laden::Fehler(e) => z.push(format!("Geht hier nicht: {e}")),
            Laden::Da(v) => {
                if f.ist_mip() {
                    if mip::bild(v, f.soll_winkel()).is_none() {
                        z.push("MIP geht nur, wenn die Schichten quer zur Längsachse stehen".into());
                    }
                } else if schnitt_bei(v, f.achsen(), f.blick.get().punkt).is_none() {
                    z.push("Diese Serie hat hier keine Schicht".into());
                }
                z.extend(v.hinweise.iter().map(|h| h.to_string()));
                if !f.ist_mip() && f.plan.seite != Some(Seite::Original) {
                    z.extend(self.fassungstext(&f.grund, v));
                }
                if let Some(Err(e)) = &v.suv {
                    z.push(format!("Kein SUV: {e}"));
                }
            }
        }
        if f.eigene.get().aendert_suv() {
            z.push(GEAENDERT.into());
        }
        if let Some(a) = &f.auflage {
            let gleich = gleicher_bezug(&serien, f.serie.get(), a.serie.get());
            match &*a.laden.borrow() {
                _ if !gleicher_patient(&serien, f.serie.get(), a.serie.get()) => z.push("Keine Überlagerung: Name oder Patientennummer von CT und PET verschieden".into()),
                _ if !gleich => z.push("Keine Überlagerung: CT und PET haben kein gemeinsames Bezugssystem".into()),
                Laden::Laeuft => z.push("PET wird geladen …".into()),
                Laden::Fehler(e) => z.push(format!("Keine Überlagerung: {e}")),
                Laden::Da(v) => {
                    let ort = f.volumen().and_then(|g| schnitt_bei(&g, f.achsen(), f.blick.get().punkt));
                    if ort.is_some_and(|s| schnitt_durch(v, f.achsen(), s.ort).is_none()) {
                        z.push("Das PET hat hier keine Schicht".into());
                    }
                    z.extend(v.hinweise.iter().map(|h| format!("PET: {h}")));
                    if gleich {
                        z.extend(self.fassungstext(a, v));
                    }
                    if let Some(Err(e)) = &v.suv {
                        z.push(format!("Kein SUV: {e}"));
                    }
                }
            }
            if let (Some(ct), Some(pet)) = (serien.get(f.serie.get()), serien.get(a.serie.get()))
                && gleich
                && ct.studie_uid != pet.studie_uid
            {
                z.push(format!("PET aus anderer Untersuchung ({})", if pet.datum.is_empty() { "ohne Datum" } else { &pet.datum }));
            }
            if gleich && a.eigene.get().aendert_suv() {
                z.push(GEAENDERT.into());
            }
        }
        let von = |f: &Feld| serien.get(f.serie.get());
        if let (Some(a), Some(b)) = (von(f), von(&felder[0])) {
            if (&a.patient, &a.patient_id) != (&b.patient, &b.patient_id) {
                z.push("Name oder Patientennummer anders als im ersten Feld".into());
            } else if a.studie_uid != b.studie_uid {
                z.push(format!("Andere Untersuchung als im ersten Feld ({})", if a.datum.is_empty() { "ohne Datum" } else { &a.datum }));
            }
        }
        let andere = |k: Kopplung| (0..felder.len()).any(|j| self.kopplung(i, j) == k);
        if andere(Kopplung::Erzwungen) {
            z.push("Von Hand gekoppelt, gleiche Lage ist nicht gesichert".into());
        } else if andere(Kopplung::Fremd) {
            let unbekannt = von(f).is_some_and(|s| s.bezug.is_empty());
            let person = (0..felder.len()).any(|j| self.kopplung(i, j) == Kopplung::Fremd && gleicher_patient(&serien, f.serie.get(), felder[j].serie.get()));
            z.push(if !person { "Andere Patientenangaben, läuft nicht mit" } else if unbekannt { "Bezugssystem unbekannt, läuft nicht mit" } else { "Kein gemeinsames Bezugssystem, läuft nicht mit" }.into());
        }
        let erstes = i == self.gross.get().unwrap_or(0);
        if erstes {
            if let Some(q) = self.quelle.upgrade() {
                z.extend(q.warnung());
                if q.werkzeug().misst() && !matches!(q.werkzeug(), Werkzeug::Kugel | Werkzeug::Messen) {
                    z.push("Diese Messung geht noch nur in der Einzelansicht".into());
                }
            }
        }
        z
    }

    fn zeichne(&self, s: &gtk::Snapshot) {
        let o = self.obj();
        let (w, h) = (o.width() as f32, o.height() as f32);
        s.append_color(&gdk::RGBA::new(0.3, 0.3, 0.3, 1.0), &graphene::Rect::new(0.0, 0.0, w, h));
        let zeiger = self.zeiger();
        self.flecken.borrow_mut().clear();
        self.kugeln_messen();
        for i in (0..self.felder.borrow().len()).filter(|i| self.zu_sehen(*i)) {
            let (x, y, b, t) = self.flaeche(i);
            let r = graphene::Rect::new(x as f32, y as f32, b as f32, t as f32);
            s.push_clip(&r);
            s.append_color(&gdk::RGBA::BLACK, &r);
            self.zeichne_feld(s, i, zeiger);
            if self.ablage.get() == Some(i) {
                let blau = gdk::RGBA::new(0.3, 0.6, 1.0, 1.0);
                s.append_border(&gsk::RoundedRect::from_rect(r, 0.0), &[4.0; 4], &[blau; 4]);
            }
            s.pop();
        }
    }

    fn zeichne_feld(&self, s: &gtk::Snapshot, i: usize, zeiger: Option<(usize, V3)>) {
        let o = self.obj();
        let (Some(q), felder) = (self.quelle.upgrade(), self.felder.borrow()) else { return };
        let (f, flaeche) = (&felder[i], self.flaeche(i));
        let gelb = gdk::RGBA::new(1.0, 0.85, 0.4, 1.0);
        let weiss = gdk::RGBA::new(0.95, 0.95, 0.95, 1.0);
        let orange = gdk::RGBA::new(1.0, 0.7, 0.3, 1.0);
        let bild = f.bild.borrow();
        for inhalt in f.inhalte() {
            let bild = inhalt.bild.borrow();
            let (Some((schnitt, werte)), Some((fe, _)), Some((_, je))) = (bild.as_ref(), self.fenster(f, inhalt), self.ausschnitt(i)) else { continue };
            // Verfeinert wird vor dem Einfärben, sonst entstünden falsche Farben
            let weich = q.weich();
            let k = if weich { feinheit(je * schnitt.punkt[0], schnitt.masse) } else { 1 };
            if inhalt.feinheit.replace(k) != k {
                inhalt.textur.replace(None);
            }
            let t = inhalt
                .textur
                .borrow_mut()
                .get_or_insert_with(|| {
                    let [b, h] = schnitt.masse;
                    let g = glib::Bytes::from_owned(faerbe(&verfeinere(werte, [b, h], k), fe, inhalt.dunkelt(), inhalt.farbe.get(), inhalt.ueberlagert));
                    gdk::MemoryTexture::new((b * k) as i32, (h * k) as i32, gdk::MemoryFormat::R8g8b8a8, &g, b * k * 4).upcast()
                })
                .clone();
            // Lage aus dem Ort im Patienten: So liegen verschieden große Bildfelder richtig zueinander
            if let Some((l, ob)) = self.auf_flaeche(i, schnitt.ort_von(-0.5, -0.5)) {
                let (bw, bh) = (schnitt.masse[0] as f64 * schnitt.punkt[0] * je, schnitt.masse[1] as f64 * schnitt.punkt[1] * je);
                let nah = je * schnitt.punkt[0] > 8.0 && !weich && !inhalt.ueberlagert;
                let filter = if nah { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
                if inhalt.ueberlagert {
                    s.push_opacity(self.deckkraft.get());
                }
                s.append_scaled_texture(&t, filter, &graphene::Rect::new(l as f32, ob as f32, bw as f32, bh as f32));
                if inhalt.ueberlagert {
                    s.pop();
                }
            }
        }
        self.zeichne_kugeln(s, i);
        self.zeichne_strecken(s, i);
        // Fadenkreuz am gewählten Punkt, in der Mitte offen. Der Zeiger der anderen Felder erscheint als kleines Kreuz.
        let kreuz_an = |ort: V3, innen: f32, aussen: f32, farbe: &gdk::RGBA| {
            let Some((x, y)) = self.auf_flaeche(i, ort) else { return };
            let (x, y, w) = (x as f32, y as f32, gsk::PathBuilder::new());
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                w.move_to(x + dx * innen, y + dy * innen);
                w.line_to(x + dx * aussen, y + dy * aussen);
            }
            s.append_stroke(&w.to_path(), &gsk::Stroke::new(1.5), farbe);
        };
        if bild.is_some() {
            kreuz_an(f.blick.get().punkt, 10.0, 26.0, &gdk::RGBA::new(0.4, 0.9, 0.5, 0.8));
        }
        let hier = zeiger.filter(|(j, _)| self.gruppe(*j).contains(&i));
        // Ein Ort aus der MIP liegt meist nicht in der gezeigten Schicht, dort stünde das Kreuz falsch
        let in_schicht = |j: usize| f.ist_mip() || !felder[j].ist_mip();
        if let Some((j, ort)) = hier.filter(|z| z.0 != i && bild.is_some() && in_schicht(z.0)) {
            debug_assert_ne!(i, j);
            kreuz_an(ort, 0.0, 6.0, &gelb);
        }

        let serien = self.serien.borrow();
        let Some(serie) = serien.get(f.serie.get()) else { return };
        // Name der Rolle nur, wenn die Serie auch dazu passt
        // und ihr Fenster nicht verstellt ist
        let passt = serie.modalitaet == f.plan.rolle.modalitaet() && (serie.modalitaet != "CT" || f.auflage.is_some() || f.fenster.get().is_none());
        let mut kopf = match f.plan.rolle {
            _ if f.plan.seite == Some(Seite::Original) => format!("{} Original", serie.modalitaet),
            _ if f.plan.seite.is_some() => serie.modalitaet.clone(),
            _ if passt => f.plan.rolle.name().to_string(),
            Rolle::Mip => format!("{}-MIP", serie.modalitaet),
            _ => serie.modalitaet.clone(),
        };
        let (titel, buchstabe) = name(f.plan.ebene);
        if f.ist_mip() {
            let w = f.gezeigt.get();
            let seite = match w {
                0.0 => "von vorn, ",
                90.0 => "von links, ",
                180.0 => "von hinten, ",
                270.0 => "von rechts, ",
                _ => "",
            };
            kopf += &format!("\n{seite}{}°", zahl(w));
        } else if let Some((schnitt, _)) = bild.as_ref() {
            kopf += &format!("\n{titel}, {buchstabe} {} mm", komma(lage(f.plan.ebene, schnitt.ort), 1));
            if f.volumen().is_some_and(|v| !echt(&v, schnitt)) {
                kopf += "\ninterpoliert";
            }
            if let Some(a) = &f.auflage
                && a.volumen().zip(a.bild.borrow().as_ref()).is_some_and(|(v, b)| !echt(&v, &b.0))
            {
                kopf += "\nPET interpoliert";
            }
        }
        if q.beschriftung() {
            for x in f.inhalte().filter_map(|x| serien.get(x.serie.get())) {
                kopf += &format!("\n{}", if x.name.is_empty() { "Ohne Bezeichnung" } else { &x.name });
            }
        }
        let aktiv = i == self.ziel();
        let breite = ((flaeche.2 * 0.55) as i32).max(80);
        let p = o.create_pango_layout(Some(&kopf));
        p.set_width(breite * gtk::pango::SCALE);
        p.set_wrap(gtk::pango::WrapMode::WordChar);
        crate::ansicht::schriftzug(s, &p, flaeche.0 as f32 + 10.0, flaeche.1 as f32 + 10.0, if aktiv { &gelb } else { &weiss });

        // Kopplung ist immer zu sehen, der Patient auf Wunsch
        let mit = self.gruppe(i).len() > 1;
        let mut y = flaeche.1 + 10.0;
        let mut rechts = |t: &str, farbe: &gdk::RGBA| {
            let p = o.create_pango_layout(Some(t));
            p.set_alignment(gtk::pango::Alignment::Right);
            p.set_width(((flaeche.2 * 0.4 - 10.0).max(60.0) as i32) * gtk::pango::SCALE);
            p.set_wrap(gtk::pango::WrapMode::WordChar);
            let (tw, th) = p.pixel_size();
            p.set_width(tw * gtk::pango::SCALE);
            crate::ansicht::schriftzug(s, &p, (flaeche.0 + flaeche.2 - 10.0 - tw as f64) as f32, y as f32, farbe);
            y += th as f64;
        };
        rechts(if mit { "gekoppelt" } else { "läuft allein" }, if mit { &weiss } else { &orange });
        if q.patient_zeigen() && (i == self.gross.get().unwrap_or(0) || q.beschriftung()) {
            let person: Vec<&str> = [&serie.patient, &serie.patient_id, &serie.datum].into_iter().map(String::as_str).filter(|x| !x.is_empty()).collect();
            if !person.is_empty() {
                rechts(&person.join("\n"), &weiss);
            }
        }

        // Messwert und Fenster mit Einheit
        let mut unten: Vec<(String, Option<bool>)> = hier.and_then(|(j, ort)| self.wert(i, j, ort)).map(|t| (t, None)).into_iter().collect();
        for x in f.inhalte() {
            let Some((fe, zusatz)) = self.fenster(f, x).filter(|_| !x.ueberlagert || x.bild.borrow().is_some()) else { continue };
            let deckt = if x.ueberlagert { format!(", Deckkraft {} %", (self.deckkraft.get() * 100.0).round()) } else { String::new() };
            unten.extend(x.fenstertext(fe).map(|t| (t + &deckt + zusatz + " ▾", Some(x.ueberlagert))));
            // Bei der Fusion nur für das PET
            if let Some(v) = x.volumen().filter(|_| x.bild.borrow().is_some() && (x.ueberlagert || f.auflage.is_none())) {
                let einheit = if suv(&v).is_some() { "SUV" } else { &v.einheit };
                let platz = crate::ansicht::farbskala(&*o, s, flaeche, 20.0, fe, x.farbe.get(), x.dunkelt(), einheit, crate::bild::Kennlinie::LinearExakt);
                self.flecken.borrow_mut().extend(platz.map(|platz| Fleck { feld: i, ueberlagert: x.ueberlagert, platz }));
            }
        }
        // Von unten nach oben, jede Zeile für sich: Das Fenster lässt sich anklicken
        let mut y = flaeche.1 + flaeche.3 - 10.0;
        for (text, klickbar) in unten.iter().rev() {
            let p = o.create_pango_layout(Some(text));
            let (tw, th) = p.pixel_size();
            y -= th as f64;
            let fleck = klickbar.map(|ueberlagert| Fleck { feld: i, ueberlagert, platz: (flaeche.0 + 6.0, y - 1.0, tw as f64 + 8.0, th as f64 + 2.0) });
            let hell = fleck.is_some_and(|k| self.maus.get().is_some_and(|m| k.trifft(m)));
            crate::ansicht::schriftzug(s, &p, flaeche.0 as f32 + 10.0, y as f32, if hell { &gelb } else { &weiss });
            self.flecken.borrow_mut().extend(fleck);
        }
        if q.beschriftung() && bild.is_some() {
            let [r, u] = f.achsen();
            let lage = Lage { ort: [0.0; 3], rechts: r, unten: u };
            let [li, re, ob, un] = lage.raender();
            // Oben und unten steht Text in den Ecken; diese beiden liegen deshalb etwas tiefer und höher
            // Die MIP füllt die ganze Höhe, dort lägen sie auf dem Patienten
            let (hoch, tief) = if f.ist_mip() { (0.0, 1.0) } else { (0.16, 0.88) };
            for (t, x, y) in [(li, 0.0, 0.5), (re, 1.0, 0.5), (ob, 0.5, hoch), (un, 0.5, tief)] {
                schrift(&*o, s, flaeche, &t, x, y, &gelb);
            }
        }
        let z = self.hinweise(i);
        if !z.is_empty() {
            let p = o.create_pango_layout(Some(&z.join("\n")));
            p.set_alignment(gtk::pango::Alignment::Center);
            p.set_wrap(gtk::pango::WrapMode::WordChar);
            p.set_width(((flaeche.2 - 30.0).max(60.0) as i32) * gtk::pango::SCALE);
            let (tw, th) = p.pixel_size();
            p.set_width(tw * gtk::pango::SCALE);
            crate::ansicht::schriftzug(s, &p, (flaeche.0 + (flaeche.2 - tw as f64) / 2.0) as f32, (flaeche.1 + flaeche.3 * 0.8 - th as f64) as f32, &orange);
        }
    }

    /// Zur nächsten Schicht dieses Feldes; die anderen zeigen denselben Ort
    fn blaettere(&self, i: usize, um: f64) {
        if self.felder.borrow().get(i).is_some_and(Feld::ist_mip) {
            // Eine Drehung hat keinen Anfang und kein Ende
            if um.abs() < belegung::GANZ as f64 {
                self.drehe_schritte(i, um);
            }
            return;
        }
        let Some(mut b) = self.blick(i) else { return };
        let gruppe = self.gruppe(i);
        let felder = self.felder.borrow();
        let Some(v) = felder[i].volumen() else { return };
        let [r, u] = felder[i].achsen();
        let n = kreuz(r, u);
        let schritt = schichtabstand(&v, n);
        // Von der Mitte der gezeigten Schicht aus, damit nie eine übersprungen wird
        let von = schnitt_bei(&v, [r, u], b.punkt).map_or(skalar(b.punkt, n), |s| skalar(s.ort, n));
        // Bis zum Ende der längsten Serie der Gruppe, denn dort zeigt noch ein anderes Feld etwas
        let grenzen = gruppe.iter().filter(|j| !felder[**j].ist_mip()).filter_map(|j| felder[*j].volumen()).map(|v| (spanne(&v, n), schichtabstand(&v, n) / 2.0));
        let (a, z) = grenzen.fold((f64::INFINITY, f64::NEG_INFINITY), |g, (s, h)| (g.0.min(s.0 + h), g.1.max(s.1 - h)));
        // Axial nach unten heißt fußwärts, koronar nach hinten, sagittal nach rechts: wie in den drei Ebenen
        let um = if felder[i].plan.ebene == Ebene::Axial { um } else { -um };
        let ziel = (von - um * schritt).clamp(a.min(z), z.max(a));
        let d = ziel - skalar(b.punkt, n);
        b.punkt = std::array::from_fn(|k| b.punkt[k] + n[k] * d);
        drop(felder);
        self.schaue(i, b);
    }

    /// Blättern mit gehaltener Taste
    fn ziehe_schichten(&self, i: usize, dy: f64) {
        let bilder = {
            let felder = self.felder.borrow();
            let Some((f, v)) = felder.get(i).and_then(|f| Some((f, f.volumen()?))) else { return };
            let n = kreuz(f.achsen()[0], f.achsen()[1]);
            let (a, b) = spanne(&v, n);
            (b - a) / schichtabstand(&v, n)
        };
        let summe = self.rad.get() + dy / ziehweg(bilder, self.flaeche(i).3);
        self.rad.set(summe - summe.trunc());
        if summe.trunc() != 0.0 {
            self.blaettere(i, summe.trunc());
        }
    }

    fn springe(&self, i: usize, ort: V3) {
        if let Some(mut b) = self.blick(i) {
            b.punkt = ort;
            self.felder.borrow()[i].mittig.set(false);
            self.schaue(i, b);
        }
    }

    /// Die Stelle unter dem Zeiger bleibt stehen
    fn zoome(&self, i: usize, faktor: f64, um: Punkt) {
        let (Some(mut b), Some((mitte, _)), Some(fest)) = (self.blick(i), self.ausschnitt(i), self.ort_bei(i, um)) else { return };
        let neu = (b.zoom * faktor).clamp(0.1, 60.0);
        let q = b.zoom / neu;
        b.zoom = neu;
        b.mitte = Some(std::array::from_fn(|k| fest[k] + (mitte[k] - fest[k]) * q));
        self.schaue(i, b);
    }

    fn verschiebe(&self, i: usize, dx: f64, dy: f64) {
        let (Some(mut b), Some((mitte, je))) = (self.blick(i), self.ausschnitt(i)) else { return };
        let [r, u] = self.felder.borrow()[i].achsen();
        b.mitte = Some(std::array::from_fn(|k| mitte[k] - (r[k] * dx + u[k] * dy) / je));
        self.schaue(i, b);
    }

    fn fenstere(&self, i: usize, dx: f64, dy: f64, grund: bool) {
        let felder = self.felder.borrow();
        let Some(feld) = felder.get(i) else { return };
        let x = if grund { &feld.grund } else { feld.oberster() };
        let Some((f, _)) = self.fenster(feld, x) else { return };
        // Eine von Hand gesetzte untere Grenze bleibt
        let unten = nuklear(&modalitaet(&self.serien.borrow(), x)).then(|| if x.fenster.get().is_some() || feld.plan.seite.is_some() { f.unten() } else { 0.0 });
        let neu = f.gezogen(dx, dy, x.dunkelt(), unten);
        let ueberlagert = x.ueberlagert;
        drop(felder);
        self.stelle_fenster(i, ueberlagert, Some(neu));
    }

    /// None: Vorgabe. Was im CT- oder PET-Feld eingestellt wird, gilt sofort auch in der Fusion; umgekehrt nicht.
    fn stelle_fenster(&self, i: usize, ueberlagert: bool, neu: Option<Fenster>) {
        let felder = self.felder.borrow();
        let Some(f) = felder.get(i) else { return };
        let Some(x) = f.inhalte().find(|x| x.ueberlagert == ueberlagert) else { return };
        x.fenster.set(neu);
        x.textur.replace(None);
        self.obj().queue_draw();
        if f.plan.seite.is_some() {
            return self.gleiche_seiten(i);
        }
        if matches!(f.plan.rolle, Rolle::Fusion | Rolle::Mip) {
            return;
        }
        let serien = self.serien.borrow();
        let Some((fe, _)) = self.fenster(f, x) else { return };
        for y in felder.iter().filter(|g| g.plan.rolle == Rolle::Fusion).flat_map(Feld::inhalte) {
            // Ein Fenster in SUV gilt nicht für Bq/ml und eines in Bq/ml nicht für Zählraten
            let einheit = |x: &Inhalt| x.volumen().map(|v| (suv(&v).is_some(), v.einheit.clone()));
            let vergleichbar = y.serie.get() == x.serie.get() || einheit(x).is_some() && einheit(x) == einheit(y);
            if vergleichbar && modalitaet(&serien, y) == modalitaet(&serien, x) && gleicher_patient(&serien, y.serie.get(), x.serie.get()) {
                y.fenster.set(Some(fe));
                y.textur.replace(None);
            }
        }
    }

    /// Im Vergleich sieht die andere Seite aus wie diese: Sonst täuschte ein anderes Fenster eine Wirkung vor
    fn gleiche_seiten(&self, i: usize) {
        let felder = self.felder.borrow();
        let Some(f) = felder.get(i).filter(|f| f.plan.seite.is_some()) else { return };
        for g in felder.iter().filter(|g| g.plan.seite.is_some()) {
            g.fenster.set(f.fenster.get());
            g.farbe.set(f.farbe.get());
            g.umkehren.set(f.umkehren.get());
            g.textur.replace(None);
        }
        self.obj().queue_draw();
    }

    fn stelle_farbe(&self, i: usize, ueberlagert: bool, farbe: Farbe) {
        let mut serie = None;
        if let Some(x) = self.felder.borrow().get(i).and_then(|f| f.inhalte().find(|x| x.ueberlagert == ueberlagert)) {
            x.farbe.set(farbe);
            x.umkehren.set(None);
            x.textur.replace(None);
            self.obj().queue_draw();
            serie = self.serien.borrow().get(x.serie.get()).cloned();
        }
        self.gleiche_seiten(i);
        // Die Überlagerung hat ihre eigene Farbe
        if let Some(s) = serie.filter(|_| !ueberlagert) {
            belegung::merke_farbe(&s, farbe);
        }
    }

    /// Ein Feld füllt die ganze Fläche; None: alle wie zuvor
    fn setze_gross(&self, neu: Option<usize>) {
        if self.gross.replace(neu) == neu {
            return;
        }
        if let Some(i) = neu {
            self.aktiv.set(i);
        }
        self.obj().queue_draw();
        if let Some(f) = &*self.bei_gross.borrow() {
            f(neu.is_some());
        }
    }

    /// Der erste Klick hat das Kreuz schon versetzt; das nimmt der Doppelklick zurück
    fn doppelklick(&self, p: Punkt) {
        let Some(i) = self.feld_bei(p).filter(|_| !self.flecken.borrow().iter().any(|f| f.trifft(p))) else { return };
        self.doppelt.set(true);
        for (f, (blick, mittig)) in self.felder.borrow().iter().zip(self.vorher.take()) {
            f.blick.set(blick);
            f.mittig.set(mittig);
        }
        self.rechne();
        if belegung::doppelt_ist_feld() {
            self.wechsle_gross(i);
        } else {
            belegung::fuehre_aus(&*self.obj(), &belegung::mit(|b| b.klick("doppelt")), |um| self.blaettere(i, um as f64));
        }
    }

    fn wechsle_gross(&self, i: usize) {
        self.setze_gross(if self.gross.get().is_some() { None } else { Some(i) });
    }

    /// Fenster und Farben zum Anklicken, an der Beschriftung, die sie zeigt
    fn zeige_auswahl(&self, k: Fleck) {
        let felder = self.felder.borrow();
        let Some(f) = felder.get(k.feld) else { return };
        let Some(x) = f.inhalte().find(|x| x.ueberlagert == k.ueberlagert) else { return };
        let Some(v) = x.volumen() else { return };
        let ct = self.serien.borrow().get(x.serie.get()).is_some_and(|s| s.modalitaet == "CT");
        let ist = self.fenster(f, x).map(|x| x.0);
        let mut fenster: Vec<(String, Option<Fenster>)> = Vec::new();
        if ct {
            fenster.extend(belegung::mit(|b| b.ct.clone()).into_iter().map(|c| (format!("{}  {} / {}", c.name, zahl(c.fenster.mitte), zahl(c.fenster.breite)), Some(c.fenster))));
        } else if suv(&v).is_some() {
            fenster.extend(belegung::mit(|b| b.pet.clone()).into_iter().map(|f| (format!("SUV {} bis {}", zahl(f.unten()), zahl(f.oben())), Some(f))));
        }
        fenster.push(("Vorgabe".into(), None));
        let nuklear = self.serien.borrow().get(x.serie.get()).is_some_and(|s| matches!(s.modalitaet.as_str(), "PT" | "NM"));
        let grenzen = Grenzen::neu(ist, !nuklear);

        let auswahl = gtk::Popover::builder().position(gtk::PositionType::Top).build();
        let spalten = gtk::Box::builder().spacing(12).build();
        let belegung = self.belegung.get();
        let schwach = self.obj().downgrade();
        let knopf = |inhalt: &gtk::Widget, gewaehlt: bool, tun: Box<dyn Fn(&Innen)>| {
            let zeile = gtk::Box::builder().spacing(8).build();
            let haken = gtk::Image::from_icon_name("object-select-symbolic");
            haken.set_opacity(if gewaehlt { 1.0 } else { 0.0 });
            zeile.append(inhalt);
            inhalt.set_hexpand(true);
            zeile.append(&haken);
            let b = gtk::Button::builder().child(&zeile).css_classes(["flat"]).build();
            let (schwach, zu) = (schwach.clone(), auswahl.downgrade());
            b.connect_clicked(move |_| {
                // Inzwischen kann eine andere Anordnung oder Serie da sein
                if let Some(o) = schwach.upgrade().filter(|o| o.imp().belegung.get() == belegung) {
                    tun(o.imp());
                }
                if let Some(zu) = zu.upgrade() {
                    zu.popdown();
                }
            });
            b
        };
        let spalte = |titel: &str| {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
            b.append(&gtk::Label::builder().label(titel).xalign(0.0).margin_start(8).margin_bottom(4).css_classes(["heading"]).build());
            spalten.append(&b);
            b
        };
        let links = spalte(if ct { "CT-Fenster in HU" } else { "Bereich" });
        for (text, neu) in fenster {
            let l = gtk::Label::builder().label(&text).xalign(0.0).build();
            let gewaehlt = neu.is_some() && neu == ist;
            links.append(&knopf(l.upcast_ref(), gewaehlt, Box::new(move |i| i.stelle_fenster(k.feld, k.ueberlagert, neu))));
        }
        links.append(&gtk::Label::builder().label("Von Hand").xalign(0.0).margin_start(8).margin_top(8).margin_bottom(4).css_classes(["heading"]).build());
        grenzen.kasten.set_margin_start(8);
        links.append(&grenzen.kasten);
        let anwenden = gtk::Button::builder().label("Anwenden").margin_start(8).margin_top(6).sensitive(grenzen.fenster().is_some()).build();
        links.append(&anwenden);
        let (schwach_g, zu) = (self.obj().downgrade(), auswahl.downgrade());
        let setze = move |neu: Fenster| {
            if let Some(o) = schwach_g.upgrade().filter(|o| o.imp().belegung.get() == belegung) {
                o.imp().stelle_fenster(k.feld, k.ueberlagert, Some(neu));
            }
            if let Some(zu) = zu.upgrade() {
                zu.popdown();
            }
        };
        let a = anwenden.downgrade();
        grenzen.bei_aenderung(move |gut| {
            if let Some(a) = a.upgrade() {
                a.set_sensitive(gut);
            }
        });
        grenzen.bei_eingabe(setze.clone());
        let g = grenzen.schwach();
        anwenden.connect_clicked(move |_| {
            if let Some(neu) = g().and_then(|g| g.fenster()) {
                setze(neu);
            }
        });
        if !ct {
            let rechts = spalte("Farbtabelle");
            for (_, name, farbe) in Farbe::ALLE {
                let b = gtk::Box::builder().spacing(8).build();
                let stufen: Vec<f32> = (0..120).map(|i| i as f32).collect();
                let g = glib::Bytes::from_owned(faerbe(&stufen, Fenster::bis(119.0), false, farbe, false));
                let t = gdk::MemoryTexture::new(120, 1, gdk::MemoryFormat::R8g8b8a8, &g, 480);
                let bild = gtk::Picture::builder().paintable(&t).content_fit(gtk::ContentFit::Fill).can_shrink(true).height_request(14).valign(gtk::Align::Center).build();
                // Ein Bild von einer Zeile Höhe will sonst beliebig breit werden
                b.append(&adw::Clamp::builder().maximum_size(140).tightening_threshold(140).width_request(140).child(&bild).build());
                b.append(&gtk::Label::builder().label(name).xalign(0.0).hexpand(true).build());
                b.set_tooltip_text(farbe.hinweis());
                rechts.append(&knopf(b.upcast_ref(), farbe == x.farbe.get(), Box::new(move |i| i.stelle_farbe(k.feld, k.ueberlagert, farbe))));
            }
            let l = gtk::Label::builder().label("Umkehren").xalign(0.0).build();
            let neu = !x.dunkelt();
            rechts.append(&knopf(l.upcast_ref(), false, Box::new(move |i| {
                if let Some(x) = i.felder.borrow().get(k.feld).and_then(|f| f.inhalte().find(|x| x.ueberlagert == k.ueberlagert)) {
                    x.umkehren.set(Some(neu));
                    x.textur.replace(None);
                    i.obj().queue_draw();
                }
                i.gleiche_seiten(k.feld);
            })));
        }
        auswahl.set_child(Some(&spalten));
        auswahl.set_parent(&*self.obj());
        let (x, y, w, h) = k.platz;
        auswahl.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, w as i32, h as i32)));
        auswahl.connect_closed(|a| {
            let a = a.clone();
            glib::idle_add_local_once(move || {
                if a.parent().is_some() {
                    a.unparent();
                }
            });
        });
        self.maus.set(None);
        auswahl.popup();
    }
}

impl Felder {
    pub fn neu(quelle: &Ansicht) -> Self {
        let o: Self = glib::Object::new();
        o.imp().quelle.set(Some(quelle));
        quelle.bei_aenderung(glib::clone!(#[weak] o, move || o.aktualisiere()));
        o
    }

    /// Belegt die Felder neu; `start` ist der Ort, der zuerst zu sehen ist, und die Serie, aus der er
    /// stammt. Er gilt nur in deren Bezugssystem; andere Felder beginnen in der Mitte ihrer Serie.
    pub fn zeige(&self, plan: &[Feldplan], serien: Arc<Vec<Serie>>, belegung: &[usize], start: Option<(usize, Start)>) {
        let i = self.imp();
        // Gekoppelte Felder brauchen denselben Blick: Ohne Startort gilt die Mitte der ersten Serie mit diesem Bezugssystem
        let blick = |s: usize| {
            let punkt = start.filter(|(q, _)| gleicher_bezug(&serien, *q, s)).map(|x| x.1);
            let erste = belegung.iter().find(|x| gleicher_bezug(&serien, **x, s)).and_then(|x| mittlere_schicht(&serien[*x]));
            let mittig = punkt.is_none_or(|p| p.mittig);
            (Blick { punkt: punkt.map(|p| p.punkt).or(erste).unwrap_or_default(), mitte: None, zoom: 1.0 }, mittig)
        };
        let felder = plan.iter().zip(belegung).map(|(p, s)| Feld {
            plan: *p,
            blick: Cell::new(blick(*s).0),
            mittig: Cell::new(blick(*s).1),
            grund: Inhalt::neu(&serien, *s, false),
            winkel: Cell::default(),
            gezeigt: Cell::default(),
            auflage: (p.rolle == Rolle::Fusion).then(|| auflage(&serien, *s, belegung)).flatten().map(|a| Inhalt::neu(&serien, a, true)),
        });
        let felder: Vec<_> = felder.collect();
        i.setze_gross(None);
        i.vergiss_angefangenes();
        drop(i.felder.replace(felder));
        i.serien.replace(serien);
        i.belegung.set(i.belegung.get() + 1);
        i.aktiv.set(0);
        i.getrennt.set(false);
        i.erzwungen.set(false);
        i.stand.set(i.stand.get() + 1);
        (0..belegung.len()).for_each(|k| [false, true].into_iter().for_each(|a| i.lade(k, a)));
        self.queue_draw();
    }

    /// Alles freigeben: Es können Gigabytes sein, und Patientendaten
    pub fn leere(&self) {
        let i = self.imp();
        i.stand.set(i.stand.get() + 1);
        i.belegung.set(i.belegung.get() + 1);
        i.setze_gross(None);
        i.vergiss_angefangenes();
        drop(i.felder.take());
        i.serien.take();
        self.halte_film_an();
        i.getrennt.set(false);
        i.erzwungen.set(false);
        crate::vorrat::raeume();
        self.queue_draw();
    }

    pub fn ist_leer(&self) -> bool {
        self.imp().felder.borrow().is_empty()
    }

    fn aktualisiere(&self) {
        let i = self.imp();
        let Some(q) = i.quelle.upgrade() else { return };
        // Geänderte PET-Angaben gelten sofort auch hier
        let mut neu = Vec::new();
        for (k, f) in i.felder.borrow().iter().enumerate() {
            neu.extend(f.inhalte().filter(|f| f.eigene.get() != q.eigene_von(f.serie.get())).map(|x| (k, x.ueberlagert)));
        }
        neu.into_iter().for_each(|(k, a)| i.lade(k, a));
        self.queue_draw();
    }

    /// Hängt eine andere Serie in ein Feld, ein PET bei der Fusion als Auflage
    pub fn setze_serie(&self, feld: usize, serie: usize) {
        let i = self.imp();
        let Some(pet) = i.serien.borrow().get(serie).map(|s| s.modalitaet == "PT") else { return };
        let auflage = {
            let felder = i.felder.borrow();
            let Some(f) = felder.get(feld) else { return };
            let (x, auflage) = f.auflage.as_ref().filter(|_| pet).map_or((&f.grund, false), |a| (a, true));
            if x.serie.get() == serie {
                return;
            }
            x.wechsle(&i.serien.borrow(), serie);
            auflage
        };
        i.belegung.set(i.belegung.get() + 1);
        if auflage {
            i.lade(feld, true);
            return self.queue_draw();
        }
        // Läuft es mit, übernimmt es den Blick der anderen; sonst beginnt es in der Mitte seiner Serie
        let andere = {
            let (gruppe, felder) = (i.gruppe(feld), i.felder.borrow());
            let gleich = |j: &usize| felder[*j].ist_mip() == felder[feld].ist_mip();
            let mut andere = gruppe.into_iter().filter(|j| *j != feld).collect::<Vec<_>>();
            andere.sort_by_key(|j| !gleich(j));
            // Zwischen MIP und Schicht ist nur der Ort gemeinsam
            andere.first().map(|j| (felder[*j].blick.get(), felder[*j].mittig.get(), gleich(j))).map(|(b, m, g)| (if g { b } else { Blick { mitte: None, zoom: 1.0, ..b } }, m))
        };
        let eigener = mittlere_schicht(&i.serien.borrow()[serie]).map(|punkt| Blick { punkt, mitte: None, zoom: 1.0 });
        if let Some((b, mittig)) = andere.or(eigener.map(|b| (b, true))) {
            i.felder.borrow()[feld].blick.set(b);
            i.felder.borrow()[feld].mittig.set(mittig);
        }
        i.lade(feld, false);
        self.queue_draw();
    }

    /// Ruft bei jedem Wechsel zwischen einem großen Feld (true) und allen
    pub fn bei_gross(&self, f: impl Fn(bool) + 'static) {
        self.imp().bei_gross.replace(Some(Box::new(f)));
    }

    /// Eine Serie wurde aus der Liste auf ein Feld gezogen: (Feld, Kennung aus dem Ziehen)
    pub fn bei_ablage(&self, f: impl Fn(usize, u64) + 'static) {
        self.imp().bei_ablage.replace(Some(Box::new(f)));
    }

    /// Beendet die große Ansicht eines Feldes
    pub fn zeige_alle(&self) {
        self.imp().setze_gross(None);
    }

    /// Öffnet die Auswahl für Fenster und Farben des aktiven Feldes
    pub fn zeige_auswahl(&self) {
        let i = self.imp();
        let feld = i.ziel();
        let Some(ueberlagert) = i.felder.borrow().get(feld).map(|f| f.oberster().ueberlagert) else { return };
        let (x, y, _, h) = i.flaeche(feld);
        i.zeige_auswahl(Fleck { feld, ueberlagert, platz: (x + 6.0, y + h - 30.0, 120.0, 20.0) });
    }

    /// Feld, das allein zu sehen ist
    pub fn gross(&self) -> Option<usize> {
        self.imp().gross.get()
    }

    /// Mitten der anklickbaren Beschriftungen: Feld, Auflage?, Ort
    pub fn flecken(&self) -> Vec<(usize, bool, Punkt)> {
        self.imp().flecken.borrow().iter().map(|k| (k.feld, k.ueberlagert, (k.platz.0 + k.platz.2 / 2.0, k.platz.1 + k.platz.3 / 2.0))).collect()
    }

    /// Löscht Kugeln und Strecken, die im aktiven Feld zu sehen sind
    pub fn loesche_messungen(&self) -> usize {
        self.imp().loesche_messungen(self.imp().ziel())
    }

    /// Serie, Kugel und Ergebnis, sobald gerechnet
    pub fn kugeln(&self) -> Vec<(usize, crate::voi::Kugel, Option<Result<crate::voi::Messung, String>>)> {
        self.imp().alle_kugeln()
    }

    pub fn aktives_feld(&self) -> usize {
        self.imp().ziel()
    }

    /// Serie im aktiven Feld und der gewählte Ort
    pub fn aktiv(&self) -> Option<(usize, Start)> {
        let i = self.imp();
        let f = i.felder.borrow();
        f.get(i.ziel()).map(|f| (f.serie.get(), Start { punkt: f.blick.get().punkt, mittig: f.mittig.get() }))
    }

    /// Die Serie, um die es im aktiven Feld geht: bei der Fusion das PET
    pub fn aktive_auflage(&self) -> Option<usize> {
        let i = self.imp();
        i.felder.borrow().get(i.ziel()).map(|f| f.oberster().serie.get())
    }

    /// Modalität, für die die Zifferntasten gelten: bei der Fusion das PET, wie beim Ziehen
    pub fn ziffern(&self) -> Option<String> {
        let serie = self.aktive_auflage()?;
        self.imp().serien.borrow().get(serie).map(|s| s.modalitaet.clone())
    }

    /// Feld, Serie und Text: eine Serie, die statt der gewählten ins Lungenfeld passen könnte
    pub fn lungenangebot(&self) -> Option<(usize, usize, String)> {
        let i = self.imp();
        let (felder, serien) = (i.felder.borrow(), i.serien.borrow());
        let k = felder.iter().position(|f| f.plan.rolle == Rolle::Lunge)?;
        let (s, text) = lungenserie(&serien, felder[k].serie.get())?;
        Some((k, s, text))
    }

    /// Gekoppelt? Auch ohne gemeinsames Bezugssystem?
    pub fn kopplung(&self) -> (bool, bool) {
        (!self.imp().getrennt.get(), self.imp().erzwungen.get())
    }

    /// true: Felder laufen wieder zusammen
    pub fn kopple(&self) -> bool {
        let i = self.imp();
        i.getrennt.set(!i.getrennt.get());
        self.richte_aus();
        !i.getrennt.get()
    }

    /// Koppelt auch Serien ohne gemeinsames Bezugssystem; bleibt als Hinweis im Bild
    pub fn erzwinge(&self, an: bool) {
        let i = self.imp();
        i.erzwungen.set(an);
        if an {
            i.getrennt.set(false);
        }
        self.richte_aus();
    }

    /// Nach dem Koppeln zeigen alle, was das aktive Feld zeigt
    fn richte_aus(&self) {
        let i = self.imp();
        let k = i.ziel();
        if let Some(b) = i.blick(k) {
            i.schaue(k, b);
            // Eine MIP gibt nur den Ort weiter; die Schichten gleichen sich untereinander an
            let art = |j: usize| i.felder.borrow()[j].ist_mip();
            if let Some(j) = i.gruppe(k).into_iter().find(|j| art(*j) != art(k))
                && let Some(b) = i.blick(j)
            {
                i.schaue(j, b);
            }
        }
    }

    /// Dreht die MIP von selbst, ein Umlauf in 6 s; noch einmal hält an. false: Hier gibt es keine
    pub fn film(&self) -> bool {
        if self.halte_film_an() {
            return true;
        }
        let i = self.imp();
        if !i.felder.borrow().iter().any(Feld::ist_mip) {
            return false;
        }
        let a = self.downgrade();
        let uhr = glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(a) = a.upgrade() else { return glib::ControlFlow::Break };
            let i = a.imp();
            // Lieber langsamer drehen als Aufträge stauen
            let zu_sehen = a.is_mapped() && !a.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_suspended());
            if zu_sehen && !i.rechnet.get() {
                let alle: Vec<usize> = i.felder.borrow().iter().enumerate().filter(|(_, f)| f.ist_mip()).map(|x| x.0).collect();
                alle.into_iter().for_each(|k| i.drehe_schritte(k, 1.0));
            }
            glib::ControlFlow::Continue
        });
        i.film.replace(Some(uhr));
        true
    }

    fn halte_film_an(&self) -> bool {
        self.imp().film.take().map(glib::SourceId::remove).is_some()
    }

    /// Winkel, unter dem die erste MIP gerade zu sehen ist
    pub fn winkel(&self) -> Option<f64> {
        self.imp().felder.borrow().iter().find(|f| f.ist_mip()).map(|f| f.gezeigt.get())
    }

    /// Fenster des aktiven Feldes, wenn es zu seiner Serie passt
    pub fn setze_fenster(&self, modalitaet: &str, f: Fenster) {
        let i = self.imp();
        let k = i.ziel();
        let felder = i.felder.borrow();
        let Some(feld) = felder.get(k) else { return };
        let serien = i.serien.borrow();
        let Some(x) = feld.inhalte().find(|x| serien.get(x.serie.get()).is_some_and(|s| s.modalitaet == modalitaet)) else { return };
        // Ohne SUV wären es Bq/ml
        if modalitaet != "PT" || x.volumen().is_some_and(|v| suv(&v).is_some()) {
            let ueberlagert = x.ueberlagert;
            drop(serien);
            drop(felder);
            i.stelle_fenster(k, ueberlagert, Some(f));
        }
    }

    pub fn fenster_vorgabe(&self) {
        let i = self.imp();
        let k = i.ziel();
        for ueberlagert in [false, true] {
            i.stelle_fenster(k, ueberlagert, None);
        }
    }

    /// Bei der Fusion das Grundbild
    pub fn umkehren(&self) {
        let i = self.imp();
        if let Some(f) = i.felder.borrow().get(i.ziel()) {
            // Vor dem Laden ist die Vorgabe noch unbekannt
            if f.volumen().is_none() {
                return;
            }
            f.umkehren.set(Some(!f.dunkelt()));
            f.textur.replace(None);
            self.queue_draw();
        }
        i.gleiche_seiten(i.ziel());
    }

    pub fn fassung_geaendert(&self) {
        let i = self.imp();
        (0..i.felder.borrow().len()).flat_map(|k| [(k, false), (k, true)]).for_each(|(k, auflage)| i.hole_fassung(k, auflage));
        i.rechne();
        self.queue_draw();
    }

    /// Farbtabelle des aktiven Feldes, bei der Fusion des PET
    pub fn setze_farbe(&self, farbe: Farbe) {
        let i = self.imp();
        let k = i.ziel();
        let Some(ueberlagert) = i.felder.borrow().get(k).map(|f| f.auflage.is_some()) else { return };
        i.stelle_farbe(k, ueberlagert, farbe);
    }

    /// Fenster (auch hinter „Vorgabe“), Farbe und Richtung für alle Felder, gleich nach `zeige`
    pub fn beginne_mit(&self, fenster: Option<Fenster>, farbe: Farbe, dunkelt: bool) {
        for f in self.imp().felder.borrow().iter() {
            f.anfang.set(fenster);
            f.farbe.set(farbe);
            f.umkehren.set(Some(dunkelt));
        }
    }

    /// First field: window changed by the user, colour table, whether high values are dark, and whether these are SUV
    pub fn darstellung(&self) -> Option<(Option<Fenster>, Farbe, bool, bool)> {
        self.imp().felder.borrow().first().filter(|f| f.volumen().is_some()).map(|f| (f.fenster.get(), f.farbe.get(), f.dunkelt(), f.hat_suv.get() == Some(true)))
    }

    pub fn deckkraft(&self) -> f64 {
        self.imp().deckkraft.get()
    }

    pub fn setze_deckkraft(&self, d: f64) {
        self.imp().deckkraft.set(d.clamp(0.0, 1.0));
        self.queue_draw();
    }

    pub fn einpassen(&self) {
        let i = self.imp();
        let k = i.ziel();
        if let Some(b) = i.blick(k) {
            // Schon eingepasst: Dann die ganze Aufnahme zeigen, auch was neben dem Körper liegt
            let schon = b.mitte.is_none() && b.zoom == 1.0 && i.felder.borrow()[k].winkel.get() == 0.0;
            let ganz = i.einpassung(k, false).zip(i.einpassung(k, true)).filter(|_| schon).map(|((m, g), (_, p))| (m, g / p)).filter(|g| g.1 < 0.999);
            i.schaue(k, Blick { mitte: ganz.map(|g| g.0), zoom: ganz.map_or(1.0, |g| g.1), ..b });
            // Die MIP zeigt dann auch wieder von vorn
            i.felder.borrow()[k].winkel.set(0.0);
            i.rechne();
        }
    }

    pub fn zustand(&self) -> Vec<Feldzustand> {
        let i = self.imp();
        let zeiger = i.zeiger();
        (0..i.felder.borrow().len())
            .map(|k| {
                let f = &i.felder.borrow()[k];
                Feldzustand {
                    serie: f.serie.get(),
                    blick: f.blick.get(),
                    tiefe: f.bild.borrow().as_ref().filter(|_| !f.ist_mip()).map(|b| lage(f.plan.ebene, b.0.ort)),
                    wert: zeiger.filter(|(j, _)| i.gruppe(*j).contains(&k)).and_then(|(j, ort)| i.wert(k, j, ort)),
                    fenster: i.fenster(f, f).map(|x| x.0),
                    fassung: f.bild.borrow().as_ref().map_or(0, |b| b.0.fassung),
                    je_mm: i.ausschnitt(k).map_or(0.0, |a| a.1),
                    hinweise: i.hinweise(k),
                    gekoppelt: i.gruppe(k).len() > 1,
                    farbe: f.oberster().farbe.get(),
                    auflage: f.auflage.as_ref().map(|a| (a.serie.get(), i.fenster(f, a).map(|x| x.0), a.bild.borrow().as_ref().map(|b| lage(f.plan.ebene, b.0.ort)))),
                }
            })
            .collect()
    }

    /// Blättert von einem Feld aus, wie mit dem Mausrad über ihm
    /// Das Feld unter dem Zeiger allein zeigen oder wieder alle
    pub fn wechsle_gross(&self) {
        if !self.ist_leer() {
            self.imp().wechsle_gross(self.imp().ziel());
        }
    }

    pub fn blaettere(&self, feld: usize, um: f64) {
        self.imp().blaettere(feld, um);
    }

    /// Alle Volumen da und alle Felder zeigen den gewählten Ort
    pub fn fertig(&self) -> bool {
        let i = self.imp();
        let felder = i.felder.borrow();
        !felder.is_empty()
            && !i.rechnet.get()
            && felder.iter().enumerate().all(|(k, f)| {
                f.inhalte().zip(i.soll(k)).all(|(f, soll)| {
                    !matches!(&*f.laden.borrow(), Laden::Laeuft) && soll.map(|s| s.1) == f.bild.borrow().as_ref().map(|b| b.0)
                })
            })
    }

    /// Dauer der letzten gemeinsamen Rechnung
    pub fn dauer(&self) -> Duration {
        self.imp().dauer.get()
    }

    /// Zahl der verschiedenen Volumen im Speicher
    pub fn volumen(&self) -> Vec<Weak<Volumen>> {
        let mut v: Vec<Weak<Volumen>> = Vec::new();
        for w in self.imp().felder.borrow().iter().flat_map(Feld::inhalte).filter_map(Inhalt::volumen) {
            if !v.iter().any(|x| x.as_ptr() == Arc::as_ptr(&w)) {
                v.push(Arc::downgrade(&w));
            }
        }
        v
    }

    /// Stelle eines Orts im Patienten in einem Feld
    pub fn stelle(&self, feld: usize, ort: V3) -> Option<Punkt> {
        self.imp().auf_flaeche(feld, ort)
    }

    fn baue_bedienung(&self) {
        let tasten = gtk::EventControllerKey::new();
        let a = self.downgrade();
        tasten.connect_key_pressed(move |t, _, _, _| {
            let um = t.current_event().and_then(|e| e.downcast::<gdk::KeyEvent>().ok()).and_then(|e| belegung::blatt(&e));
            match a.upgrade().zip(um) {
                Some((a, um)) => {
                    a.imp().blaettere(a.imp().ziel(), um as f64);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        self.add_controller(tasten);
        let tasten = gtk::ShortcutController::new();
        let esc = gtk::CallbackAction::new(|w, _| match w.downcast_ref::<Felder>() {
            Some(a) if a.imp().gross.get().is_some() => {
                a.imp().setze_gross(None);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        tasten.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("Escape"), Some(esc)));
        self.add_controller(tasten);

        let ziel = gtk::DropTarget::new(u64::static_type(), gdk::DragAction::COPY);
        let a = self.downgrade();
        ziel.connect_motion(move |_, x, y| {
            let Some(a) = a.upgrade() else { return gdk::DragAction::empty() };
            let feld = a.imp().feld_bei((x, y));
            if a.imp().ablage.replace(feld) != feld {
                a.queue_draw();
            }
            if feld.is_some() { gdk::DragAction::COPY } else { gdk::DragAction::empty() }
        });
        let a = self.downgrade();
        ziel.connect_leave(move |_| {
            if let Some(a) = a.upgrade() {
                a.imp().ablage.set(None);
                a.queue_draw();
            }
        });
        let a = self.downgrade();
        ziel.connect_drop(move |_, wert, x, y| {
            let (Some(a), Ok(serie)) = (a.upgrade(), wert.get::<u64>()) else { return false };
            let i = a.imp();
            i.ablage.set(None);
            a.queue_draw();
            let Some(feld) = i.feld_bei((x, y)) else { return false };
            i.aktiv.set(feld);
            if let Some(f) = &*i.bei_ablage.borrow() {
                f(feld, serie);
            }
            true
        });
        self.add_controller(ziel);

        let klick = gtk::GestureClick::new();
        let a = self.downgrade();
        klick.connect_pressed(move |_, n, x, y| {
            let Some(a) = a.upgrade() else { return };
            let i = a.imp();
            i.doppelt.set(false);
            match n % 2 {
                1 => drop(i.vorher.replace(i.felder.borrow().iter().map(|f| (f.blick.get(), f.mittig.get())).collect())),
                _ => i.doppelklick((x, y)),
            }
        });
        self.add_controller(klick);

        let rad = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let a = self.downgrade();
        rad.connect_scroll(move |r, _, dy| {
            let Some(a) = a.upgrade() else { return glib::Propagation::Proceed };
            let i = a.imp();
            let dy = if r.unit() == gdk::ScrollUnit::Surface { dy / 25.0 } else { dy };
            let feld = i.ziel();
            i.aktiv.set(feld);
            match belegung::radzug(r.current_event_state()) {
                Rad::Zoomen => i.zoome(feld, 1.15f64.powf(-dy), i.maus.get().unwrap_or_default()),
                Rad::Breite => i.fenstere(feld, -dy * RADWEG, 0.0, false),
                Rad::Mitte => i.fenstere(feld, 0.0, dy * RADWEG, false),
                Rad::Nichts => {}
                art => {
                    let summe = i.rad.get() + dy;
                    i.rad.set(summe - summe.trunc());
                    if summe.trunc() != 0.0 {
                        i.blaettere(feld, summe.trunc() * if art == Rad::Zehner { 10.0 } else { 1.0 });
                    }
                }
            }
            glib::Propagation::Stop
        });
        self.add_controller(rad);

        let maus = gtk::EventControllerMotion::new();
        let a = self.downgrade();
        maus.connect_motion(move |_, x, y| {
            let Some(a) = a.upgrade() else { return };
            let i = a.imp();
            i.maus.set(Some((x, y)));
            let klickbar = i.flecken.borrow().iter().any(|k| k.trifft((x, y)));
            a.set_cursor_from_name(klickbar.then_some("pointer"));
            a.queue_draw();
        });
        let a = self.downgrade();
        maus.connect_leave(move |_| {
            if let Some(a) = a.upgrade() {
                a.imp().maus.set(None);
                a.queue_draw();
            }
        });
        self.add_controller(maus);

        for (_, _, taste) in belegung::MAUSTASTEN {
            let z = gtk::GestureDrag::new();
            z.set_button(taste);
            let stand = std::rc::Rc::new(Cell::new((0usize, Ziehen::Nichts, (0.0, 0.0), true)));
            let belegung = std::rc::Rc::new(Cell::new(0));
            // Beim Loslassen kann die MIP schon weitergedreht sein; es gilt, was beim Drücken zu sehen war
            let treffer = std::rc::Rc::new(Cell::new(None));
            let auf = std::rc::Rc::new(Cell::new(None::<Fleck>));
            let (a, st, bel, tr, fl) = (self.downgrade(), stand.clone(), belegung.clone(), treffer.clone(), auf.clone());
            z.connect_drag_begin(move |g, x, y| {
                let Some(a) = a.upgrade() else { return };
                a.grab_focus();
                let i = a.imp();
                bel.set(i.belegung.get());
                let Some(f) = i.feld_bei((x, y)) else { return st.set((0, Ziehen::Nichts, (0.0, 0.0), true)) };
                i.aktiv.set(f);
                tr.set(i.treffer(f, (x, y)));
                i.rad.set(0.0);
                fl.set(i.flecken.borrow().iter().find(|k| k.trifft((x, y))).copied());
                let mip = i.felder.borrow()[f].ist_mip();
                let zug = match belegung::zug(taste, g.current_event_state()) {
                    Zug::Werkzeug => match i.quelle.upgrade().map(|q| q.werkzeug()) {
                        Some(Werkzeug::Blaettern) => Zug::Blaettern,
                        Some(Werkzeug::Fenstern) => Zug::Fenstern,
                        Some(Werkzeug::Verschieben) => Zug::Verschieben,
                        Some(Werkzeug::Kugel) => Zug::Kugel,
                        Some(Werkzeug::Messen) => Zug::Messen,
                        _ => Zug::Nichts,
                    },
                    z => z,
                };
                let was = match zug {
                    Zug::Blaettern | Zug::Grundbild if mip => Ziehen::Drehen,
                    Zug::Blaettern => Ziehen::Blaettern,
                    Zug::Fenstern => Ziehen::Fenstern(false),
                    Zug::Grundbild => Ziehen::Fenstern(true),
                    Zug::Verschieben => Ziehen::Verschieben,
                    Zug::Zoomen => Ziehen::Zoomen,
                    Zug::Kugel => Ziehen::Kugel,
                    Zug::Messen => Ziehen::Strecke,
                    Zug::Werkzeug | Zug::Nichts => Ziehen::Nichts,
                };
                match was {
                    Ziehen::Kugel if fl.get().is_none() => i.kugel_beginnt(f, (x, y)),
                    Ziehen::Strecke if fl.get().is_none() => i.strecke_beginnt(f, (x, y)),
                    _ => {}
                }
                st.set((f, was, (0.0, 0.0), false));
            });
            let (a, st, bel) = (self.downgrade(), stand.clone(), belegung.clone());
            z.connect_drag_update(move |g, x, y| {
                let Some(a) = a.upgrade() else { return };
                let i = a.imp();
                // Beim Wechsel zum großen Feld rückt die Fläche unter dem Zeiger weg; das ist kein Ziehen
                if bel.get() != i.belegung.get() || taste == gdk::BUTTON_PRIMARY && i.doppelt.get() {
                    return;
                }
                let (f, was, (vx, vy), weit) = st.get();
                let weit = weit || x.hypot(y) > 3.0;
                // Bis dahin könnte es ein Klick sein; danach zählt der ganze Weg
                st.set((f, was, if weit { (x, y) } else { (0.0, 0.0) }, weit));
                if !weit {
                    return;
                }
                let (dx, dy) = (x - vx, y - vy);
                match was {
                    Ziehen::Nichts => {}
                    Ziehen::Zoomen => i.zoome(f, (-dy / 150.0).exp(), g.start_point().unwrap_or_default()),
                    Ziehen::Verschieben => i.verschiebe(f, dx, dy),
                    // Nach rechts ziehen dreht die Vorderseite nach rechts
                    Ziehen::Drehen => i.drehe(f, -dx * 0.5),
                    Ziehen::Blaettern => i.ziehe_schichten(f, dy),
                    Ziehen::Fenstern(grund) => i.fenstere(f, dx, dy, grund),
                    Ziehen::Strecke => {
                        let (sx, sy) = g.start_point().unwrap_or_default();
                        i.strecke_gezogen(f, (sx + x, sy + y));
                    }
                    Ziehen::Kugel => {
                        let (sx, sy) = g.start_point().unwrap_or_default();
                        i.kugel_gezogen(f, (sx + x, sy + y), (x, y));
                    }
                }
            });
            let a = self.downgrade();
            z.connect_drag_end(move |_, _, _| {
                let Some(a) = a.upgrade() else { return };
                let (f, _, _, weit) = stand.get();
                a.imp().kugel_fertig(f);
                a.imp().strecke_fertig(f);
                if !weit && belegung::klick(&a, taste, |um| a.imp().blaettere(f, um as f64)) {
                    return;
                }
                let doppelt = taste == gdk::BUTTON_PRIMARY && a.imp().doppelt.take();
                let gilt = taste == gdk::BUTTON_PRIMARY && !weit && belegung.get() == a.imp().belegung.get() && !doppelt;
                if let Some(k) = auf.take().filter(|_| gilt) {
                    treffer.take();
                    return a.imp().zeige_auswahl(k);
                }
                if let Some(ort) = treffer.take().filter(|_| gilt) {
                    a.imp().springe(f, ort);
                }
            });
            self.add_controller(z);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumen::Gitter;

    fn volumen(ort_z: f64, schritt_z: f64, n: usize) -> Volumen {
        Volumen {
            masse: [4, 4, n],
            werte: vec![1.0; 16 * n],
            einheit: "HU".into(),
            gitter: Gitter { ort: [0.0, 0.0, ort_z], achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], schritt: [2.0, 2.0, schritt_z] },
            bezug: "1".into(),
            bilder: (0..n).collect(),
            suv: None,
            hinweise: Vec::new(),
            tier: false, fassungen: Default::default(),
            koerper: None
        }
    }

    #[test]
    fn schicht_am_selben_ort_oder_keine() {
        // Schichten zu 5 mm bei 10, 15 … 55: Sie decken 7,5 bis 57,5 mm ab
        let v = volumen(10.0, 5.0, 10);
        let z = |z: f64| schnitt_bei(&v, Ebene::Axial.achsen(), [3.0, 3.0, z]).map(|s| s.ort[2]);
        assert_eq!([7.4, 7.6, 12.4, 12.6, 33.0, 57.4, 57.6].map(z), [None, Some(10.0), Some(10.0), Some(15.0), Some(35.0), Some(55.0), None]);
        // Neben dem Bildfeld, aber in der Schicht: Das Bild bleibt
        assert!(schnitt_bei(&v, Ebene::Axial.achsen(), [500.0, 0.0, 20.0]).is_some());
    }

    #[test]
    fn fenster_aus_dem_inhalt() {
        let mut v = volumen(0.0, 1.0, 100);
        v.werte.iter_mut().enumerate().for_each(|(i, w)| *w = if i % 7 == 0 { f32::NAN } else { (i % 100) as f32 });
        let f = fenster_aus(&v).unwrap();
        assert!(f.mitte - f.breite / 2.0 <= 1.0 && (f.mitte + f.breite / 2.0 - 99.0).abs() <= 1.0, "{f:?}");
        v.werte.fill(f32::NAN);
        assert!(fenster_aus(&v).is_none());
    }
}
