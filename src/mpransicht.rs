//! Drei gekoppelte Schnittebenen (MPR). Volumen, Fenster, SUV, Werkzeug und Hinweise kommen aus der Bildansicht, damit
//! nichts doppelt im Speicher liegt oder auseinanderläuft.
mod kugeln;

use crate::ansicht::{Ansicht, Volumenstand, Werkzeug, komma, schrift, schriftzug, zahl};
use crate::ansicht::RADWEG;
use crate::belegung::{self, Rad, Zug};
use crate::ctbild::Fassung;
use crate::bild::Fenster;
use crate::geometrie::{Lage, V3, kreuz, skalar};
use crate::modell::Serie;
use crate::mpr::{Art, Ebene, Schnitt, achse, drehe_andere, echt, kreuzpunkt, raster, schneide};
use crate::volumen::Volumen;
use adw::subclass::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

type Punkt = (f64, f64);

const EBENEN: [Ebene; 3] = [Ebene::Axial, Ebene::Koronar, Ebene::Sagittal];
/// Erst danach steht „rechnet …“ da, sonst flackert es beim Blättern
const GEDULD: Duration = Duration::from_millis(150);
/// Nähe zur Linie in Bildschirmpunkten, um sie zu greifen
const GREIFEN: f64 = 6.0;
/// Um diesen Griff herum dreht das Ziehen
const GRIFF: f64 = 9.0;

/// Bildrichtungen der drei Felder
type Achsen = [[V3; 2]; 3];

fn gerade_ebenen() -> Achsen {
    EBENEN.map(Ebene::achsen)
}

pub(crate) fn name(e: Ebene) -> (&'static str, &'static str) {
    match e {
        Ebene::Axial => ("Axial", "z"),
        Ebene::Koronar => ("Koronar", "y"),
        Ebene::Sagittal => ("Sagittal", "x"),
    }
}

fn farbe(e: Ebene) -> gdk::RGBA {
    match e {
        Ebene::Axial => gdk::RGBA::new(1.0, 0.45, 0.4, 1.0),
        Ebene::Koronar => gdk::RGBA::new(0.4, 0.9, 0.5, 1.0),
        Ebene::Sagittal => gdk::RGBA::new(0.45, 0.7, 1.0, 1.0),
    }
}

/// Felder, deren Ebenen in ungedrehter Lage als senkrechte und waagerechte Linie erscheinen
fn linien(i: usize) -> [usize; 2] {
    [[2, 1], [2, 0], [1, 0]][i]
}

struct Feld {
    bild: RefCell<Option<(Schnitt, Vec<f32>)>>,
    textur: RefCell<Option<gdk::Texture>>,
    /// Um so viel feiner ist `textur` gerechnet
    feinheit: Cell<usize>,
    /// Dieser Schnitt wird gerade gerechnet
    rechnet: Cell<Option<Schnitt>>,
    /// Seit wann das Bild nicht mehr zum gewählten Punkt passt
    veraltet: Cell<Option<Instant>>,
    abbruch: RefCell<Arc<AtomicBool>>,
    zoom: Cell<f64>,
    versatz: Cell<Punkt>,
}

impl Default for Feld {
    fn default() -> Self {
        Feld { bild: RefCell::default(), textur: RefCell::default(), feinheit: Cell::new(1), rechnet: Cell::default(), veraltet: Cell::default(), abbruch: RefCell::default(), zoom: Cell::new(1.0), versatz: Cell::default() }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ziehen {
    Nichts,
    /// Diese der beiden `linien`
    Kreuz([bool; 2]),
    Drehen,
    Blaettern,
    Fenstern,
    Verschieben,
    Zoomen,
    Kugel,
    Strecke,
}

pub struct Innen {
    quelle: glib::WeakRef<Ansicht>,
    an: Cell<bool>,
    /// Gegriffene Messkugel
    griff: Cell<Option<kugeln::Griff>>,
    /// Strecke, die gerade gezogen wird
    strecke: Cell<Option<crate::strecken::Strecke>>,
    volumen: RefCell<Option<Arc<Volumen>>>,
    meldung: RefCell<Option<String>>,
    /// Gemeinsamer Punkt aller Ebenen im Patienten
    punkt: Cell<V3>,
    achsen: Cell<Achsen>,
    /// None: Vorgabe, beim CT nach den Einstellungen, sonst dünn
    dicke: Cell<Option<f64>>,
    /// Verbesserte Fassung des gezeigten CT oder PET
    besser: RefCell<Option<(Fassung, Arc<Volumen>)>>,
    wartet: RefCell<Option<glib::JoinHandle<()>>>,
    fassung_fehlt: Cell<bool>,
    /// Fassung, die zuletzt verlangt wurde
    gewuenscht: Cell<Fassung>,
    /// Finer transitions between thick CT slices wanted
    fein: Cell<bool>,
    art: Cell<Art>,
    /// Serie, zu der der Punkt gehört
    serie: RefCell<Option<(Weak<Vec<Serie>>, usize)>>,
    felder: [Feld; 3],
    /// Fenster und Richtung, mit denen die Texturen gerechnet sind
    grau: Cell<Option<(Fenster, bool)>>,
    maus: Cell<Option<Punkt>>,
    aktiv: Cell<usize>,
    rad: Cell<f64>,
    /// Ganze Aufnahme statt nur den Körper einpassen
    ganz: Cell<bool>,
    /// Nur diese Ebene zeigen
    gross: Cell<Option<usize>>,
    /// Punkt vor dem ersten Klick und ob gerade ein Doppelklick lief
    vorher: Cell<V3>,
    doppelt: Cell<bool>,
}

impl Default for Innen {
    fn default() -> Self {
        Innen {
            quelle: Default::default(),
            griff: Default::default(),
            strecke: Default::default(),
            an: Default::default(),
            volumen: Default::default(),
            meldung: Default::default(),
            punkt: Default::default(),
            achsen: Cell::new(gerade_ebenen()),
            dicke: Default::default(),
            besser: Default::default(),
            wartet: Default::default(),
            fassung_fehlt: Default::default(),
            fein: Default::default(),
            gewuenscht: Default::default(),
            art: Default::default(),
            serie: Default::default(),
            felder: Default::default(),
            grau: Default::default(),
            maus: Default::default(),
            aktiv: Default::default(),
            rad: Default::default(),
            ganz: Default::default(),
            gross: Default::default(),
            vorher: Default::default(),
            doppelt: Default::default(),
        }
    }
}

#[glib::object_subclass]
impl ObjectSubclass for Innen {
    const NAME: &'static str = "TemnoraMprAnsicht";
    type Type = MprAnsicht;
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
        o.baue_bedienung();
    }
}

impl WidgetImpl for Innen {
    fn snapshot(&self, s: &gtk::Snapshot) {
        self.zeichne(s);
    }
}

glib::wrapper! {
    pub struct MprAnsicht(ObjectSubclass<Innen>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Momentaufnahme für Oberflächentests
#[derive(Debug, Clone, PartialEq)]
pub struct MprZustand {
    pub punkt: V3,
    /// Bildrichtungen nach rechts und unten je Ebene
    pub achsen: [[V3; 2]; 3],
    /// Alle Ebenen zeigen den gewählten Punkt
    pub fertig: bool,
    pub meldung: Option<String>,
    pub zeiger: Option<String>,
    pub zoom: [f64; 3],
    pub dicke: f64,
    pub fassung: u8,
    /// Which planes show finer transitions between slices
    pub fein: [bool; 3],
    /// Nur diese Ebene ist zu sehen
    pub gross: Option<usize>,
}

/// Steht immer im Bild, wenn CT oder PET nicht aussehen, wie sie aufgenommen wurden, oder die Rechnung noch läuft
/// `ist` gehört zum Bild, das gerade zu sehen ist, `fehlt`: Die Rechnung ist gescheitert.
pub(crate) fn fassungstext(v: &Arc<Volumen>, soll: Fassung, ist: Fassung, fehlt: bool, w: &impl IsA<gtk::Widget>) -> Option<String> {
    if soll.original() && ist.original() {
        return None;
    }
    let pet = crate::ctbild::ist_pet(v);
    let was = if pet { "PET" } else { "CT" };
    if ist == soll || soll.original() {
        let warnung = if pet { "\nKleine Herde und Aussparungen können deutlich verblassen" } else { "" };
        return Some(format!("{was} nur zur Ansicht {}, Messwerte vom Original{warnung}", ist.name()));
    }
    if let Err(grund) = crate::ctbild::geht(v) {
        return Some(grund.into());
    }
    if fehlt && ist.original() {
        return Some(format!("{was} konnte nicht verbessert werden, zu sehen ist das Original"));
    }
    // Fortschritt nachzeichnen; höchstens ein Wecker, sonst käme mit jeder Mausbewegung einer dazu
    thread_local!(static WECKER: Cell<bool> = const { Cell::new(false) });
    if !WECKER.replace(true) {
        let w = w.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(400), move || {
            WECKER.set(false);
            w.upgrade().into_iter().for_each(|w| w.queue_draw());
        });
    }
    let vorher = if ist.vorschau { format!("; Vorschau, {}", ist.name()) } else if ist.original() { String::new() } else { format!("; noch {}", ist.name()) };
    let weit = crate::ctbild::fortschritt(v, soll).map_or(String::new(), |p| format!(" {p} %"));
    Some(format!("{was} wird verbessert …{weit}{vorher}"))
}

fn feiner(v: &Volumen) -> Result<(), &'static str> {
    if crate::ctbild::ist_pet(v) {
        return Err("Feinere Übergänge gibt es nur für CT in HU");
    }
    crate::zwischenlagen::geeignet(&v.einheit, v.masse, v.gitter.schritt)
}

pub(crate) fn grau(werte: &[f32], f: Fenster, dunkelt: bool) -> Vec<u8> {
    let (steigung, start) = (255.0 / f.breite, 127.5 - f.mitte / f.breite * 255.0);
    werte
        .iter()
        .map(|w| {
            // Außerhalb des Volumens immer schwarz, auch umgekehrt: Dort ist nichts gemessen
            if !w.is_finite() {
                return 0;
            }
            let g = (*w as f64 * steigung + start).clamp(0.0, 255.0).round() as u8;
            if dunkelt { 255 - g } else { g }
        })
        .collect()
}

impl Innen {
    fn faktoren(v: &Volumen) -> Option<&[f64]> {
        v.suv.as_ref()?.as_ref().ok().map(Vec::as_slice)
    }

    /// Spalten, auf hohen Fenstern Zeilen: (links, oben, Breite, Höhe)
    fn flaechen(&self) -> [(f64, f64, f64, f64); 3] {
        let (w, h) = (self.obj().width() as f64, self.obj().height() as f64);
        if let Some(g) = self.gross.get() {
            return std::array::from_fn(|i| if i == g { (0.0, 0.0, w, h) } else { (0.0, 0.0, 0.0, 0.0) });
        }
        let (lang, anteile) = (if w >= h { w } else { h }, [0.0, 0.4, 0.7, 1.0]);
        std::array::from_fn(|i| {
            let (a, b) = (anteile[i] * lang, anteile[i + 1] * lang - if i < 2 { 3.0 } else { 0.0 });
            if w >= h { (a, 0.0, b - a, h) } else { (0.0, a, w, b - a) }
        })
    }

    fn feld_bei(&self, p: Punkt) -> Option<usize> {
        self.flaechen().iter().position(|(x, y, w, h)| p.0 >= *x && p.0 < x + w && p.1 >= *y && p.1 < y + h)
    }

    /// Bildschirmpunkte je mm ohne Zoom
    fn einpassung(&self, i: usize) -> Option<f64> {
        let (_, _, w, h) = self.flaechen()[i];
        let v = self.volumen.borrow();
        // Am ungedrehten Bild gemessen, sonst änderte sich der Maßstab beim Drehen
        let [r, u] = EBENEN[i].achsen().map(|a| v.as_ref().map(|v| v.umfang(a, !self.ganz.get())));
        let (r, u) = r.zip(u)?;
        Some((w / (r.1 - r.0)).min(h / (u.1 - u.0)))
    }

    /// Schnitt → Fläche: links, oben, Bildschirmpunkte je mm
    fn abbildung(&self, i: usize, s: &Schnitt) -> (f64, f64, f64) {
        let (x, y, w, h) = self.flaechen()[i];
        let (bw, bh) = (s.masse[0] as f64 * s.punkt[0], s.masse[1] as f64 * s.punkt[1]);
        let f = &self.felder[i];
        let q = self.einpassung(i).unwrap_or_else(|| (w / bw).min(h / bh)) * f.zoom.get();
        let (dx, dy) = f.versatz.get();
        // Der Körper liegt selten in der Mitte des Bildfelds. Das Bild ist dagegen immer um die Volumenmitte gelegt
        let (mx, my) = self.volumen.borrow().as_ref().map_or((0.0, 0.0), |v| {
            let (k, m) = (v.kastenmitte(!self.ganz.get()), v.kastenmitte(false));
            let d: V3 = std::array::from_fn(|j| k[j] - m[j]);
            (skalar(d, s.rechts), skalar(d, s.unten))
        });
        (x + (w - bw * q) / 2.0 - mx * q + dx, y + (h - bh * q) / 2.0 - my * q + dy, q)
    }

    fn auf_flaeche(&self, i: usize, s: &Schnitt, p: V3) -> Punkt {
        let ([x, y], _) = s.punkt_von(p);
        let (l, o, q) = self.abbildung(i, s);
        (l + (x + 0.5) * s.punkt[0] * q, o + (y + 0.5) * s.punkt[1] * q)
    }

    /// Bildpunkt (ganze Zahl: Mitte) unter einer Stelle der Fläche
    fn im_bild(&self, i: usize, s: &Schnitt, p: Punkt) -> Punkt {
        let (l, o, q) = self.abbildung(i, s);
        ((p.0 - l) / q / s.punkt[0] - 0.5, (p.1 - o) / q / s.punkt[1] - 0.5)
    }

    fn schichtdicke(&self, v: &Volumen) -> f64 {
        self.dicke.get().unwrap_or_else(|| if v.einheit == "HU" { belegung::mit(|b| b.start.mpr_dicke) } else { 0.0 })
    }

    /// Schrittweite beim Blättern: eine Schicht, in der CT-Vorgabe etwa die halbe Dicke (3 mm Dicke, 1,5 mm Abstand).
    /// Immer ganze Schichten, denn der Punkt rastet auf ihnen ein: Sonst ginge es hin und zurück ungleich weit
    fn schritt(&self, v: &Volumen, i: usize) -> f64 {
        let schicht = v.gitter.schritt[self.blaetterachse(v, i)];
        if self.dicke.get().is_none() { schicht * (self.schichtdicke(v) / 2.0 / schicht + 1e-6).floor().max(1.0) } else { schicht }
    }

    /// Fassung der Bilder auf dem Schirm; die gewünschte erst, wenn alle Ebenen sie zeigen
    fn gezeigte_fassung(&self, soll: Fassung) -> Fassung {
        let bilder: Vec<u8> = self.felder.iter().filter_map(|f| f.bild.borrow().as_ref().map(|b| b.0.fassung)).collect();
        let andere = bilder.iter().find(|n| **n != soll.nummer()).or(bilder.first());
        Fassung::aus_nummer(andere.copied().unwrap_or(0))
    }

    /// Verbesserte Fassung holen oder wieder das Original zeigen
    fn hole_fassung(&self) {
        let v = self.volumen.borrow().clone();
        let f = self.quelle.upgrade().zip(v.as_ref()).map(|(q, v)| q.fassung().fuer(v)).unwrap_or_default();
        // Der Schalter des anderen Verfahrens ändert hier nichts; die laufende Rechnung finge sonst von vorn an
        if self.gewuenscht.replace(f) == f && self.wartet.borrow().is_some() {
            return;
        }
        self.fassung_fehlt.set(false);
        if let Some(w) = self.wartet.take() {
            w.abort();
        }
        let v = v.filter(|v| !f.original() && crate::ctbild::geht(v).is_ok());
        let Some(v) = v else {
            self.besser.replace(None);
            return self.rechne_alle();
        };
        let schwach = self.obj().downgrade();
        let w = glib::spawn_future_local(async move {
            let grob = crate::ctbild::vorschau(&v, f);
            for f in grob.into_iter().chain([f]) {
                let neu = crate::ctbild::hole(v.clone(), f).await;
                let Some(o) = schwach.upgrade() else { return };
                let i = o.imp();
                if !f.vorschau {
                    i.wartet.take();
                }
                if i.volumen.borrow().as_ref().is_some_and(|x| Arc::ptr_eq(x, &v)) {
                    if grob.is_some() && !f.vorschau && neu.is_some() {
                        let _ = o.activate_action("win.fassung-fertig", Some(&crate::ctbild::fertigtext(&v, f).to_variant()));
                    }
                    i.fassung_fehlt.set(neu.is_none() && !f.vorschau);
                    i.besser.replace(neu.map(|n| (f, n)));
                    i.rechne_alle();
                    o.queue_draw();
                }
            }
        });
        self.wartet.replace(Some(w));
        self.obj().queue_draw();
    }

    fn soll(&self, i: usize) -> Option<Schnitt> {
        let v = self.volumen.borrow();
        let v = v.as_ref()?;
        let achsen = self.achsen.get()[i];
        let mut dicke = self.schichtdicke(v);
        // Dünner als die aufgenommene Schicht hilft keine Mittelung; die Vorgabe zeigt dort die echte Schicht
        if self.dicke.get().is_none() && achse(v, kreuz(achsen[0], achsen[1])).is_some_and(|a| v.gitter.schritt[a] >= dicke) {
            dicke = 0.0;
        }
        let fassung = self.besser.borrow().as_ref().map_or(0, |b| b.0.nummer());
        let s = Schnitt { dicke, art: self.art.get(), fassung, ..Schnitt::durch(v, achsen, self.punkt.get(), raster(v, achsen)) };
        // A slice as it was scanned stays as it is, and is not marked as changed
        let kubisch = self.fein.get() && feiner(v).is_ok() && !(dicke == 0.0 && echt(v, &s));
        Some(Schnitt { kubisch, ..s })
    }

    fn rechne_alle(&self) {
        (0..3).for_each(|i| self.rechne(i));
    }

    /// Rechnet neben der Oberfläche. Ändert sich der Punkt inzwischen, folgt gleich der nächste Schnitt.
    fn rechne(&self, i: usize) {
        let feld = &self.felder[i];
        let Some(s) = self.soll(i).filter(|_| self.an.get()) else { return };
        if feld.bild.borrow().as_ref().is_some_and(|b| b.0 == s) {
            return feld.veraltet.set(None);
        }
        if feld.veraltet.get().is_none() {
            feld.veraltet.set(Some(Instant::now()));
            glib::timeout_add_local_once(GEDULD, glib::clone!(#[weak(rename_to = o)] self.obj(), move || o.queue_draw()));
        }
        if let Some(alt) = feld.rechnet.get() {
            // Andere Dicke oder Art: nicht erst zu Ende rechnen. Beim Blättern schon, sonst erschiene unterwegs kein Bild
            if (alt.dicke, alt.art, alt.fassung, alt.kubisch) != (s.dicke, s.art, s.fassung, s.kubisch) {
                feld.abbruch.borrow().store(true, Ordering::Relaxed);
            }
            return;
        }
        let v = if s.fassung == 0 { self.volumen.borrow().clone() } else { self.besser.borrow().as_ref().map(|b| b.1.clone()) };
        let Some(v) = v else { return };
        feld.rechnet.set(Some(s));
        let abbruch = Arc::new(AtomicBool::new(false));
        feld.abbruch.replace(abbruch.clone());
        let schwach = self.obj().downgrade();
        glib::spawn_future_local(async move {
            let ab = abbruch.clone();
            let r = gio::spawn_blocking(move || schneide(&v, Self::faktoren(&v), &s, &ab)).await;
            let Some(o) = schwach.upgrade() else { return };
            let ich = o.imp();
            let feld = &ich.felder[i];
            feld.rechnet.set(None);
            // Abgebrochen: Volumen, Dicke oder Art gelten nicht mehr, das Ergebnis nie zeigen
            if !abbruch.load(Ordering::Relaxed) {
                let Ok(Some(w)) = r else {
                    ich.vergiss_bilder();
                    ich.meldung.replace(Some("Schnitt konnte nicht gerechnet werden".into()));
                    return o.queue_draw();
                };
                feld.bild.replace(Some((s, w)));
                feld.textur.replace(None);
            }
            o.queue_draw();
            ich.rechne(i);
        });
    }

    fn vergiss_bilder(&self) {
        for f in &self.felder {
            f.abbruch.borrow().store(true, Ordering::Relaxed);
            f.veraltet.set(None);
            f.bild.replace(None);
            f.textur.replace(None);
        }
    }

    fn setze_punkt(&self, p: V3) {
        let Some(v) = self.volumen.borrow().clone() else { return };
        self.punkt.set(kreuzpunkt(&v, p, &self.achsen.get()));
        self.rechne_alle();
        self.obj().queue_draw();
    }

    fn normale(&self, i: usize) -> V3 {
        let [r, u] = self.achsen.get()[i];
        kreuz(r, u)
    }

    /// Richtung auf dem Bildschirm, in der die Ebene `j` im Feld `i` als Linie erscheint
    fn linie(&self, i: usize, j: usize) -> Punkt {
        let (d, [r, u]) = (kreuz(self.normale(i), self.normale(j)), self.achsen.get()[i]);
        (skalar(d, r), skalar(d, u))
    }

    fn kreuz_auf_flaeche(&self, i: usize) -> Option<Punkt> {
        let bild = self.felder[i].bild.borrow();
        Some(self.auf_flaeche(i, &bild.as_ref()?.0, self.punkt.get()))
    }

    /// Griffe zum Drehen, je zwei an beiden Linien
    fn griffe(&self, i: usize) -> Option<[Punkt; 4]> {
        let (x, y) = self.kreuz_auf_flaeche(i)?;
        let (_, _, w, h) = self.flaechen()[i];
        let weit = 0.36 * w.min(h);
        Some(std::array::from_fn(|k| {
            let (dx, dy) = self.linie(i, linien(i)[k / 2]);
            let weit = if k % 2 == 0 { weit } else { -weit };
            (x + dx * weit, y + dy * weit)
        }))
    }

    /// Dreht die beiden anderen Ebenen um den Punkt, im Bild `i` im Uhrzeigersinn
    fn drehe(&self, i: usize, winkel: f64) {
        let mut a = self.achsen.get();
        drehe_andere(&mut a, i, winkel);
        // Verborgene Ebenen in dem Maßstab nachführen, in dem sie wieder erscheinen
        let gross = self.gross.take();
        let ort = |j: usize| self.soll(j).map(|s| self.auf_flaeche(j, &s, self.punkt.get()));
        let vor: [_; 3] = std::array::from_fn(ort);
        self.achsen.set(a);
        // Vergrößert soll der Punkt auf dem Bildschirm stehen bleiben, statt aus dem Bild zu wandern
        for (j, vor) in vor.into_iter().enumerate() {
            let f = &self.felder[j];
            if j != i
                && (f.zoom.get(), f.versatz.get()) != (1.0, (0.0, 0.0))
                && let (Some(a), Some(b)) = (vor, ort(j))
            {
                let (x, y) = f.versatz.get();
                f.versatz.set((x + a.0 - b.0, y + a.1 - b.1));
            }
        }
        self.gross.set(gross);
        self.rechne_alle();
        self.obj().queue_draw();
    }

    /// Schiebt die Ebene senkrecht zu sich um ganze Schichten der Aufnahme weiter
    /// Achse des Volumens, die der Blickrichtung dieser Ebene am nächsten liegt
    fn blaetterachse(&self, v: &Volumen, i: usize) -> usize {
        let n = self.normale(i);
        let neigung = v.gitter.achsen.map(|a| skalar(a, n).abs());
        (0..3).max_by(|a, b| neigung[*a].total_cmp(&neigung[*b])).unwrap_or(0)
    }

    fn blaettere(&self, i: usize, um: f64) {
        let Some(v) = self.volumen.borrow().clone() else { return };
        let n = self.normale(i);
        let schritt = self.schritt(&v, i);
        let p = self.punkt.get();
        // Wie in den gekoppelten Feldern: axial nach unten heißt fußwärts
        let um = if EBENEN[i] == Ebene::Axial { -um } else { um };
        self.setze_punkt(std::array::from_fn(|k| p[k] + n[k] * um * schritt));
    }

    fn zeigertext(&self) -> Option<String> {
        let m = self.maus.get()?;
        let i = self.feld_bei(m)?;
        let bild = self.felder[i].bild.borrow();
        let (s, werte) = bild.as_ref()?;
        let v = self.volumen.borrow();
        let v = v.as_ref()?;
        let (mut x, mut y) = self.im_bild(i, s, m);
        // Entlang der Aufnahme den Wert des nächsten echten Bildpunkts nennen, nicht einen dazwischen gerechneten
        let echt = echt(v, s);
        if echt {
            let ([a, b], _) = s.punkt_von(v.gitter.ort(v.gitter.index(s.ort_von(x, y)).map(f64::round)));
            (x, y) = (a, b);
        }
        let (x, y) = (x.round(), y.round());
        if x < 0.0 || y < 0.0 || x >= s.masse[0] as f64 || y >= s.masse[1] as f64 {
            return None;
        }
        let w = crate::mpr::messwert(v, Self::faktoren(v), s, werte, x as usize, y as usize)?;
        let w = Some(w as f64).filter(|w| w.is_finite())?;
        let t = if Self::faktoren(v).is_some() { format!("SUV {}", komma(w, 2)) } else { format!("{} {}", zahl(w), v.einheit) };
        Some(match (echt, s.dicke > 0.0) {
            (_, true) => t + " (dicke Schicht)",
            (true, _) => t,
            _ => t + " (interpoliert)",
        })
    }

    /// Always on screen while a visible plane shows finer transitions, or why there are none. Belongs to the image shown, not to
    /// the one being computed
    fn feintext(&self) -> Option<String> {
        let v = self.volumen.borrow();
        let v = v.as_ref()?;
        let sichtbar = self.felder.iter().zip(self.flaechen()).filter(|(_, f)| f.2 > 0.0);
        if sichtbar.into_iter().any(|(f, _)| f.bild.borrow().as_ref().is_some_and(|b| b.0.kubisch)) {
            return Some(format!("CT nur zur Ansicht zwischen den Schichten gerechnet (kubisch), Schichtabstand {} mm, Messwerte vom Original", komma(v.gitter.schritt[2], 1)));
        }
        let grund = feiner(v).err().filter(|_| self.fein.get() && !crate::ctbild::ist_pet(v))?;
        Some(grund.into())
    }

    fn zeichne(&self, s: &gtk::Snapshot) {
        let o = self.obj();
        let (w, h) = (o.width() as f64, o.height() as f64);
        s.append_color(&gdk::RGBA::BLACK, &graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
        let Some(q) = self.quelle.upgrade() else { return };
        let ganz = (0.0, 0.0, w, h);
        let weiss = gdk::RGBA::new(0.95, 0.95, 0.95, 1.0);
        let orange = gdk::RGBA::new(1.0, 0.7, 0.3, 1.0);
        if self.volumen.borrow().is_some() {
            for (i, f) in self.flaechen().into_iter().enumerate().filter(|(_, f)| f.2 > 0.0) {
                s.push_clip(&graphene::Rect::new(f.0 as f32, f.1 as f32, f.2 as f32, f.3 as f32));
                self.zeichne_feld(s, i, f, &q);
                s.pop();
            }
            let [a, b, _] = self.flaechen();
            for (x, y, br, ho) in [a, b].into_iter().filter(|_| self.gross.get().is_none()) {
                let r = if w >= h { (x + br, 0.0, 3.0, h) } else { (0.0, y + ho, w, 3.0) };
                s.append_color(&gdk::RGBA::new(0.3, 0.3, 0.3, 1.0), &graphene::Rect::new(r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32));
            }
            if q.beschriftung() {
                let mut links: Vec<String> = self.zeigertext().map(|t| t.replace(" (", "\n(")).into_iter().collect();
                // In eigener Zeile, sonst verdeckt es die Seitenangabe unten
                let zusatz = q.fenster_zusatz().trim();
                if let Some((f, _)) = self.grau.get() {
                    links.push(match q.hat_suv() {
                        true => format!("SUV {} bis {}\n{zusatz}", zahl(f.mitte - f.breite / 2.0), zahl(f.mitte + f.breite / 2.0)),
                        false => format!("Fenster {} / {}\n{zusatz}", zahl(f.mitte), zahl(f.breite)),
                    });
                }
                schrift(&*o, s, ganz, links.join("\n").trim_end(), 0.0, 1.0, &weiss);
                if let Some((f, dunkelt)) = self.grau.get() {
                    let einheit = self.volumen.borrow().as_ref().map(|v| if q.hat_suv() { "SUV".to_string() } else { v.einheit.clone() });
                    crate::ansicht::farbskala(&*o, s, self.flaechen()[self.gross.get().unwrap_or(0)], 20.0, f, q.farbe(), dunkelt, &einheit.unwrap_or_default(), crate::bild::Kennlinie::LinearExakt);
                }
            }
        }
        if let Some(m) = &*self.meldung.borrow() {
            schrift(&*o, s, ganz, m, 0.5, 0.5, &orange);
        }
        // Einschränkungen stehen immer da, auch ohne Beschriftung
        let mut zeilen = q.hinweise();
        if let Some(v) = &*self.volumen.borrow() {
            zeilen.extend(v.hinweise.iter().map(|h| h.to_string()));
        }
        zeilen.extend(self.volumen.borrow().as_ref().and_then(|v| fassungstext(v, q.fassung().fuer(v), self.gezeigte_fassung(q.fassung().fuer(v)), self.fassung_fehlt.get(), &*o)));
        zeilen.extend(self.feintext());
        let mut da = std::collections::HashSet::new();
        zeilen.retain(|z| da.insert(z.clone()));
        if q.werkzeug().misst() && !matches!(q.werkzeug(), Werkzeug::Kugel | Werkzeug::Messen) {
            zeilen.push(belegung::mit_taste("Diese Messung geht noch nur in der Einzelansicht", "mpr"));
        }
        if !zeilen.is_empty() {
            schrift(&*o, s, ganz, &zeilen.join("\n"), 0.5, 0.93, &orange);
        }
    }

    fn zeichne_feld(&self, s: &gtk::Snapshot, i: usize, flaeche: (f64, f64, f64, f64), q: &Ansicht) {
        let o = self.obj();
        let (e, feld) = (EBENEN[i], &self.felder[i]);
        let bild = feld.bild.borrow();
        let warten = feld.veraltet.get().is_some_and(|t| t.elapsed() >= GEDULD);
        let (Some((schnitt, werte)), Some((fenster, dunkelt))) = (bild.as_ref(), self.grau.get()) else {
            if warten {
                schrift(&*o, s, flaeche, &format!("{}\nrechnet …", name(e).0), 0.0, 0.0, &farbe(e));
            }
            return;
        };
        let (l, ob, je) = self.abbildung(i, schnitt);
        let weich = q.weich();
        let k = if weich { crate::farbe::feinheit(je * schnitt.punkt[0], schnitt.masse) } else { 1 };
        if feld.feinheit.replace(k) != k {
            feld.textur.replace(None);
        }
        let t = feld
            .textur
            .borrow_mut()
            .get_or_insert_with(|| {
                let [b, h] = schnitt.masse;
                let fein = crate::farbe::verfeinere(werte, [b, h], k);
                if q.farbe() != crate::farbe::Farbe::Grau {
                    let g = glib::Bytes::from_owned(crate::farbe::faerbe(&fein, fenster, dunkelt, q.farbe(), false));
                    return gdk::MemoryTexture::new((b * k) as i32, (h * k) as i32, gdk::MemoryFormat::R8g8b8a8, &g, b * k * 4).upcast();
                }
                let g = glib::Bytes::from_owned(grau(&fein, fenster, dunkelt));
                gdk::MemoryTexture::new((b * k) as i32, (h * k) as i32, gdk::MemoryFormat::G8, &g, b * k).upcast()
            })
            .clone();
        let (bw, bh) = (schnitt.masse[0] as f64 * schnitt.punkt[0] * je, schnitt.masse[1] as f64 * schnitt.punkt[1] * je);
        let filter = if je * schnitt.punkt[0] > 8.0 && !weich { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
        s.append_scaled_texture(&t, filter, &graphene::Rect::new(l as f32, ob as f32, bw as f32, bh as f32));

        // Linien der beiden anderen Ebenen, in der Mitte offen, damit sie den Befund nicht verdecken
        let (x, y) = self.auf_flaeche(i, schnitt, self.punkt.get());
        let (fx, fy, fw, fh) = flaeche;
        const LUECKE: f32 = 14.0;
        let weit = (fw + fh + x.abs() + y.abs()) as f32;
        // Mit Kantenglättung: Ein schmales gedrehtes Rechteck kann zwischen zwei Pixelreihen ganz verschwinden
        let strich = gsk::Stroke::new(1.5);
        for j in linien(i) {
            let f = farbe(EBENEN[j]);
            let (dx, dy) = self.linie(i, j);
            let (dx, dy) = (dx as f32, dy as f32);
            let w = gsk::PathBuilder::new();
            for r in [LUECKE, -LUECKE] {
                w.move_to(x as f32 + dx * r, y as f32 + dy * r);
                w.line_to(x as f32 + dx * weit * r.signum(), y as f32 + dy * weit * r.signum());
            }
            s.append_stroke(&w.to_path(), &strich, &gdk::RGBA::new(f.red(), f.green(), f.blue(), 0.7));
        }
        for (k, (gx, gy)) in self.griffe(i).into_iter().flatten().enumerate() {
            const R: f32 = 4.0;
            let kreis = gsk::RoundedRect::from_rect(graphene::Rect::new(gx as f32 - R, gy as f32 - R, 2.0 * R, 2.0 * R), R);
            s.push_rounded_clip(&kreis);
            s.append_color(&farbe(EBENEN[linien(i)[k / 2]]), kreis.bounds());
            s.pop();
        }

        self.zeichne_kugeln(s, i, flaeche, q);
        self.zeichne_strecken(s, i, flaeche, q);

        // Die Ebene steht immer da, denn davon hängt ab, was links und rechts ist
        let (art, grad, umgekehrt) = Ebene::naechste([schnitt.rechts, schnitt.unten]);
        let (titel, achse) = name(art);
        let schraeg = [schnitt.rechts, schnitt.unten] != e.achsen();
        let k = match art {
            Ebene::Axial => 2,
            Ebene::Koronar => 1,
            Ebene::Sagittal => 0,
        };
        let mut kopf = titel.to_string();
        if schraeg {
            kopf += &if grad < 0.5 { "\ngedreht".to_string() } else { format!("\nschräg {}°", komma(grad, 0)) };
        }
        // Gedreht kann ein Bild auch von der anderen Seite gezeigt sein oder auf dem Kopf stehen
        if umgekehrt {
            kopf += match art {
                Ebene::Axial => "\nvon oben gesehen",
                Ebene::Koronar => "\nvon hinten gesehen",
                Ebene::Sagittal => "\nvon rechts gesehen",
            };
        }
        if art != Ebene::Sagittal && schnitt.rechts[0] < -0.3 {
            kopf += "\nSeiten getauscht: L ist links";
        }
        if schnitt.dicke > 0.0 {
            let art = match schnitt.art {
                Art::Mittel => "Mittel",
                Art::Max => "MIP",
                Art::Min => "MinIP",
            };
            kopf += &format!("\n{} mm {art}", komma(schnitt.dicke, 0));
            if self.ragt_hinaus(schnitt) {
                kopf += " (Rand)";
            }
        }
        if q.beschriftung() && !schraeg {
            kopf += &format!("\n{achse} {} mm", komma(schnitt.ort[k], 1));
        }
        // Spitzen erscheinen dann etwas niedriger; das muss am Bild stehen, nicht nur am Zeiger
        if self.volumen.borrow().as_ref().is_some_and(|v| !echt(v, schnitt)) {
            kopf += "\ninterpoliert";
        }
        if warten {
            kopf += "\nrechnet …";
        }
        schrift(&*o, s, flaeche, &kopf, 0.0, 0.0, &farbe(e));
        if q.beschriftung() || schraeg {
            let gelb = gdk::RGBA::new(1.0, 0.85, 0.4, 1.0);
            let lage = Lage { ort: schnitt.ort, rechts: schnitt.rechts, unten: schnitt.unten };
            let [li, re, ob, un] = lage.raender();
            for (t, x, y) in [(li, 0.0, 0.5), (re, 1.0, 0.5), (ob, 0.5, 0.0), (un, 0.5, 1.0)] {
                schrift(&*o, s, flaeche, &t, x, y, &gelb);
            }
            // Patient und Serie oben rechts in der letzten Fläche, umbrochen statt abgeschnitten
            if i == self.gross.get().unwrap_or(2) && q.beschriftung() {
                let p = o.create_pango_layout(Some(&q.kopfzeilen().join("\n")));
                p.set_alignment(gtk::pango::Alignment::Right);
                p.set_width(((fw / 2.0 - 30.0).max(60.0) as i32) * gtk::pango::SCALE);
                p.set_wrap(gtk::pango::WrapMode::WordChar);
                let (tw, _) = p.pixel_size();
                p.set_width(tw * gtk::pango::SCALE);
                // Neben dem Titel nur, wenn beides Platz hat: Hinweise zu den Seiten dürfen nie verdeckt sein
                let (kw, kh) = o.create_pango_layout(Some(&kopf)).pixel_size();
                let tiefer = if (kw + tw) as f64 + 40.0 > fw { kh as f64 + 14.0 } else { 0.0 };
                schriftzug(s, &p, (fx + fw - 10.0 - tw as f64) as f32, (fy + 10.0 + tiefer) as f32, &gdk::RGBA::new(0.95, 0.95, 0.95, 1.0));
            }
        }
    }
}

impl MprAnsicht {
    /// Farbtabelle des Einzelbilds gilt auch hier
    pub fn farbe_geaendert(&self) {
        self.imp().felder.iter().for_each(|f| drop(f.textur.replace(None)));
        self.queue_draw();
    }

    pub fn neu(quelle: &Ansicht) -> Self {
        let o: Self = glib::Object::new();
        o.imp().quelle.set(Some(quelle));
        quelle.bei_aenderung(glib::clone!(#[weak] o, move || o.aktualisiere()));
        o
    }

    /// Einschalten lädt das Volumen; beim Ausschalten zeigt die Einzelansicht die Schicht am gewählten Punkt
    pub fn setze_an(&self, an: bool) {
        let i = self.imp();
        let Some(q) = i.quelle.upgrade() else { return };
        if i.an.replace(an) == an {
            return;
        }
        q.verlange_volumen(an);
        if an {
            i.gross.set(None);
            // In den Feldern können Kugeln dazugekommen sein
            q.kugeln_fertig();
            // Der Punkt beginnt auf der gerade gezeigten Schicht
            self.aktualisiere();
        } else {
            if i.volumen.borrow().is_some() {
                q.zeige_ort(i.punkt.get());
            }
            // Volumen und Bilder freigeben: Es können Gigabytes sein, und Patientendaten
            i.volumen.replace(None);
            i.besser.replace(None);
            i.wartet.take().into_iter().for_each(|w| w.abort());
            i.serie.replace(None);
            i.vergiss_bilder();
        }
    }

    /// Übernimmt Volumen, Fenster und Hinweise der Bildansicht
    fn aktualisiere(&self) {
        let i = self.imp();
        let Some(q) = i.quelle.upgrade().filter(|_| i.an.get()) else { return };
        let (neu, meldung) = match q.volumen() {
            Volumenstand::Da(v) if v.tier => (None, Some("MPR gibt es nur für Menschen, die Richtungen sind bei Tieren andere".into())),
            Volumenstand::Da(v) => (Some(v), None),
            Volumenstand::Laedt => (None, Some("Bilder werden geladen …".into())),
            Volumenstand::Fehler(e) => (None, Some(format!("MPR geht hier nicht: {e}"))),
        };
        i.meldung.replace(meldung);
        let gleich = match (&neu, &*i.volumen.borrow()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !gleich {
            i.vergiss_bilder();
            i.volumen.replace(neu.clone());
            // Eine gegriffene Kugel gehört zur alten Serie
            i.griff.set(None);
            i.strecke.set(None);
            i.besser.replace(None);
            i.wartet.take().into_iter().for_each(|w| w.abort());
            if let Some(v) = neu {
                // Dieselbe Serie, nur neu geladen (eigene PET-Angaben): Der Punkt bleibt
                let neu = q.gezeigte_serie();
                let alt = i.serie.replace(neu.clone());
                let bleibt = alt.zip(neu).is_some_and(|(a, b)| a.0.ptr_eq(&b.0) && a.1 == b.1);
                if !bleibt {
                    i.achsen.set(gerade_ebenen());
                }
                i.setze_punkt(if bleibt { i.punkt.get() } else { q.ort_der_mitte(&v) });
                if !bleibt {
                    i.ganz.set(true);
                    self.einpassen();
                }
                i.hole_fassung();
            }
        }
        let g = q.fenster_oder_tabelle().map(|f| (f, q.dunkelt()));
        if i.grau.replace(g) != g {
            i.felder.iter().for_each(|f| drop(f.textur.replace(None)));
        }
        self.queue_draw();
    }

    /// Die Ebene unter dem Zeiger allein zeigen, oder wieder alle
    pub fn wechsle_gross(&self) {
        let i = self.imp();
        let g = i.gross.get().unwrap_or(i.aktiv.get());
        let vor = i.einpassung(g);
        i.gross.set(if i.gross.get().is_some() { None } else { Some(g) });
        // Was in der Mitte steht, bleibt dort: Der Versatz wächst mit dem Bild
        if let (Some(a), Some(b)) = (vor, i.einpassung(g))
            && a > 0.0
            && b > 0.0
        {
            let (x, y) = i.felder[g].versatz.get();
            i.felder[g].versatz.set((x * b / a, y * b / a));
        }
        self.queue_draw();
    }

    /// Löscht Kugeln und Strecken, die in der Ebene unter dem Zeiger zu sehen sind
    pub fn loesche_messungen(&self) -> usize {
        let i = self.imp();
        i.loesche_messungen(i.maus.get().and_then(|m| i.feld_bei(m)).unwrap_or(i.aktiv.get()))
    }

    pub fn fassung_geaendert(&self) {
        self.imp().hole_fassung();
    }

    /// Finer transitions between thick CT slices. Err: why the volume shown is not suitable
    pub fn setze_fein(&self, an: bool) -> Result<(), &'static str> {
        let i = self.imp();
        if an && let Some(v) = &*i.volumen.borrow() {
            feiner(v)?;
        }
        i.fein.set(an);
        i.rechne_alle();
        self.queue_draw();
        Ok(())
    }

    /// Die Vorgabe für die Schichtdicke steht in den Einstellungen
    pub fn einstellungen_geaendert(&self) {
        self.imp().rechne_alle();
        self.queue_draw();
    }

    /// 0 mm ist ein dünner Schnitt, None die Vorgabe
    pub fn setze_dicke(&self, mm: Option<f64>) {
        self.imp().dicke.set(mm);
        self.imp().rechne_alle();
    }

    pub fn setze_art(&self, a: Art) {
        self.imp().art.set(a);
        self.imp().rechne_alle();
    }

    pub fn einpassen(&self) {
        let i = self.imp();
        // Schon eingepasst: Dann die ganze Aufnahme zeigen, auch was neben dem Körper liegt
        let schon = i.an.get() && i.felder.iter().all(|f| f.zoom.get() == 1.0 && f.versatz.get() == (0.0, 0.0));
        i.ganz.set(schon && !i.ganz.get());
        for f in &i.felder {
            f.zoom.set(1.0);
            f.versatz.set((0.0, 0.0));
        }
        self.queue_draw();
    }

    /// Stellt schräge Ebenen zurück auf axial, koronar und sagittal
    pub fn stelle_gerade(&self) {
        let i = self.imp();
        i.achsen.set(gerade_ebenen());
        i.setze_punkt(i.punkt.get());
    }

    /// Griffe zum Drehen in einer Ebene (0 axial, 1 koronar, 2 sagittal)
    pub fn griffe(&self, ebene: usize) -> Option<[Punkt; 4]> {
        self.imp().griffe(ebene)
    }

    pub fn zustand(&self) -> MprZustand {
        let i = self.imp();
        let fertig = (0..3).all(|k| {
            let soll = i.soll(k);
            soll.is_some() && i.felder[k].rechnet.get().is_none() && i.felder[k].bild.borrow().as_ref().map(|b| b.0) == soll
        });
        MprZustand {
            punkt: i.punkt.get(),
            achsen: i.achsen.get(),
            fertig,
            meldung: i.meldung.borrow().clone(),
            zeiger: i.zeigertext(),
            zoom: std::array::from_fn(|k| i.felder[k].zoom.get()),
            dicke: i.volumen.borrow().as_ref().map_or(0.0, |v| i.schichtdicke(v)),
            gross: i.gross.get(),
            fein: std::array::from_fn(|k| i.felder[k].bild.borrow().as_ref().is_some_and(|b| b.0.kubisch)),
            fassung: i.felder[1].bild.borrow().as_ref().map_or(0, |b| b.0.fassung),
        }
    }

    /// Stelle eines Orts im Patienten in einer Ebene (0 axial, 1 koronar, 2 sagittal)
    pub fn stelle(&self, ebene: usize, ort: V3) -> Option<Punkt> {
        let i = self.imp();
        Some(i.auf_flaeche(ebene, &i.soll(ebene)?, ort))
    }

    fn baue_bedienung(&self) {
        let tasten = gtk::EventControllerKey::new();
        let a = self.downgrade();
        tasten.connect_key_pressed(move |t, k, _, _| {
            if k == gdk::Key::Escape && let Some(a) = a.upgrade().filter(|a| a.imp().gross.get().is_some()) {
                a.wechsle_gross();
                return glib::Propagation::Stop;
            }
            let um = t.current_event().and_then(|e| e.downcast::<gdk::KeyEvent>().ok()).and_then(|e| belegung::blatt(&e));
            match a.upgrade().zip(um) {
                Some((a, um)) => {
                    a.imp().blaettere(a.imp().aktiv.get(), um as f64);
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
            let dy = if r.unit() == gdk::ScrollUnit::Surface { dy / 25.0 } else { dy };
            let fenstere = |dx, dy| i.quelle.upgrade().into_iter().for_each(|q| q.fenstere(dx, dy));
            match belegung::radzug(r.current_event_state()) {
                Rad::Zoomen => i.zoome(i.aktiv.get(), 1.15f64.powf(-dy), i.maus.get().unwrap_or_default()),
                Rad::Breite => fenstere(-dy * RADWEG, 0.0),
                Rad::Mitte => fenstere(0.0, dy * RADWEG),
                Rad::Nichts => {}
                art => {
                    let summe = i.rad.get() + dy;
                    i.rad.set(summe - summe.trunc());
                    if summe.trunc() != 0.0 {
                        i.blaettere(i.aktiv.get(), summe.trunc() * if art == Rad::Zehner { 10.0 } else { 1.0 });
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
            if let Some(f) = i.feld_bei((x, y)) {
                i.aktiv.set(f);
            }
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

        let klick = gtk::GestureClick::new();
        let a = self.downgrade();
        klick.connect_pressed(move |_, n, x, y| {
            let Some(a) = a.upgrade() else { return };
            let i = a.imp();
            i.doppelt.set(n == 2);
            if n == 1 {
                i.vorher.set(i.punkt.get());
            } else if let Some(f) = i.feld_bei((x, y)).filter(|_| n == 2) {
                // Der erste Klick hat den Punkt schon versetzt
                i.setze_punkt(i.vorher.get());
                i.aktiv.set(f);
                if belegung::doppelt_ist_feld() {
                    a.wechsle_gross();
                } else {
                    belegung::fuehre_aus(&a, &belegung::mit(|b| b.klick("doppelt")), |um| a.imp().blaettere(f, um as f64));
                }
            }
        });
        self.add_controller(klick);

        // Links: Klick setzt den Punkt, Ziehen an einer Linie verschiebt sie, sonst gilt das Werkzeug
        for (_, _, taste) in belegung::MAUSTASTEN {
            let z = gtk::GestureDrag::new();
            z.set_button(taste);
            let stand = std::rc::Rc::new(Cell::new((0usize, Ziehen::Nichts, (0.0, 0.0), false)));
            let (a, st) = (self.downgrade(), stand.clone());
            z.connect_drag_begin(move |g, x, y| {
                let Some(a) = a.upgrade() else { return };
                a.grab_focus();
                let i = a.imp();
                i.rad.set(0.0);
                let zug = belegung::zug(taste, g.current_event_state());
                let Some(f) = i.feld_bei((x, y)) else { return st.set((0, Ziehen::Nichts, (0.0, 0.0), true)) };
                let was = match zug {
                    Zug::Zoomen => Ziehen::Zoomen,
                    Zug::Verschieben => Ziehen::Verschieben,
                    Zug::Blaettern => Ziehen::Blaettern,
                    Zug::Fenstern | Zug::Grundbild => Ziehen::Fenstern,
                    Zug::Kugel => Ziehen::Kugel,
                    Zug::Messen => Ziehen::Strecke,
                    Zug::Nichts => Ziehen::Nichts,
                    Zug::Werkzeug => {
                        // Abstand zu jeder Linie, denn sie können schräg liegen
                        let nah = i.kreuz_auf_flaeche(f).map_or([false; 2], |(kx, ky)| {
                            linien(f).map(|j| {
                                let (dx, dy) = i.linie(f, j);
                                ((x - kx) * dy - (y - ky) * dx).abs() <= GREIFEN
                            })
                        });
                        let griff = i.griffe(f).is_some_and(|g| g.iter().any(|(gx, gy)| (x - gx).hypot(y - gy) <= GRIFF));
                        match i.quelle.upgrade().map(|q| q.werkzeug()) {
                            Some(Werkzeug::Blaettern) => Ziehen::Blaettern,
                            Some(Werkzeug::Kugel) => Ziehen::Kugel,
                            Some(Werkzeug::Messen) => Ziehen::Strecke,
                            _ if griff => Ziehen::Drehen,
                            _ if nah != [false; 2] => Ziehen::Kreuz(nah),
                            Some(Werkzeug::Verschieben) => Ziehen::Verschieben,
                            Some(Werkzeug::Fenstern) => Ziehen::Fenstern,
                            _ => Ziehen::Nichts,
                        }
                    }
                };
                match was {
                    Ziehen::Kugel => i.kugel_beginnt(f, (x, y)),
                    Ziehen::Strecke => i.strecke_beginnt(f, (x, y)),
                    _ => {}
                }
                st.set((f, was, (0.0, 0.0), false));
            });
            let (a, st) = (self.downgrade(), stand.clone());
            z.connect_drag_update(move |g, x, y| {
                // Eine echte Hand wackelt beim Doppelklick; das Kreuz soll dann stehen bleiben
                let Some(a) = a.upgrade().filter(|a| taste != gdk::BUTTON_PRIMARY || !a.imp().doppelt.get()) else { return };
                let i = a.imp();
                let (f, was, (vx, vy), weit) = st.get();
                let weit = weit || x.hypot(y) > 3.0;
                st.set((f, was, (x, y), weit));
                let (dx, dy) = (x - vx, y - vy);
                let start = g.start_point().unwrap_or_default();
                match was {
                    Ziehen::Nichts => {}
                    Ziehen::Kugel | Ziehen::Strecke if !weit => {}
                    Ziehen::Strecke => i.strecke_gezogen(f, (start.0 + x, start.1 + y)),
                    Ziehen::Kugel => i.kugel_gezogen(f, (start.0 + x, start.1 + y), (x, y)),
                    Ziehen::Zoomen => i.zoome(f, (-dy / 150.0).exp(), start),
                    Ziehen::Verschieben => {
                        let v = i.felder[f].versatz.get();
                        i.felder[f].versatz.set((v.0 + dx, v.1 + dy));
                        a.queue_draw();
                    }
                    Ziehen::Fenstern => {
                        if let Some(q) = i.quelle.upgrade() {
                            q.fenstere(dx, dy);
                        }
                    }
                    Ziehen::Blaettern if !weit => {}
                    Ziehen::Blaettern => {
                        let bilder = i.volumen.borrow().as_ref().map_or(1, |v| {
                            let a = i.blaetterachse(v, f);
                            ((v.masse[a] as f64 * v.gitter.schritt[a] / i.schritt(v, f)) as usize).max(1)
                        });
                        // Der Punkt rastet auf Schichten ein: Bruchteile sammeln, sonst würde jeder auf eine ganze gerundet
                        let summe = i.rad.get() + dy / crate::ansicht::ziehweg(bilder as f64, i.flaechen()[f].3);
                        i.rad.set(summe - summe.trunc());
                        if summe.trunc() != 0.0 {
                            i.blaettere(f, summe.trunc());
                        }
                    }
                    // Bis hierher könnte es noch ein Klick sein
                    Ziehen::Kreuz(_) if !weit => {}
                    Ziehen::Kreuz(welche) => i.punkt_nach(f, (start.0 + x, start.1 + y), welche),
                    Ziehen::Drehen => {
                        let Some((kx, ky)) = i.kreuz_auf_flaeche(f) else { return };
                        let winkel = |x: f64, y: f64| (start.1 + y - ky).atan2(start.0 + x - kx);
                        i.drehe(f, winkel(x, y) - winkel(vx, vy));
                    }
                }
            });
            let (a, st) = (self.downgrade(), stand);
            z.connect_drag_end(move |g, _, _| {
                let Some(a) = a.upgrade() else { return };
                let (f, was, _, weit) = st.get();
                a.imp().kugel_fertig();
                a.imp().strecke_fertig(f);
                // Neben der Aufnahme könnte eine gedrehte Ebene sie ganz verfehlen. Erst am Ende holen, sonst spränge
                // das Kreuz unter der Hand weg
                if matches!(was, Ziehen::Drehen) {
                    a.imp().setze_punkt(a.imp().punkt.get());
                }
                // Am Griff nie: Der Punkt spränge sonst beim feinen Drehen dorthin
                if !weit && belegung::klick(&a, taste, |um| a.imp().blaettere(a.imp().aktiv.get(), um as f64)) {
                    return;
                }
                if taste == gdk::BUTTON_PRIMARY && !weit && !matches!(was, Ziehen::Drehen) && !a.imp().doppelt.get() {
                    let p = g.start_point().unwrap_or_default();
                    if let Some(f) = a.imp().feld_bei(p) {
                        a.imp().klick(f, p);
                    }
                }
            });
            self.add_controller(z);
        }
    }
}

impl Innen {
    /// Reicht die dicke Schicht am gewählten Punkt über die Aufnahme hinaus?
    fn ragt_hinaus(&self, s: &Schnitt) -> bool {
        let v = self.volumen.borrow();
        let (Some(v), n) = (v.as_ref(), s.normale()) else { return false };
        let tief = s.punkt_von(self.punkt.get()).1;
        let p: V3 = std::array::from_fn(|k| self.punkt.get()[k] - n[k] * tief);
        [-0.5, 0.5].into_iter().any(|h| {
            let i = v.gitter.index(std::array::from_fn(|k| p[k] + n[k] * s.dicke * h));
            let innen = |k: usize| i[k] >= -0.5 - 1e-6 && i[k] <= v.masse[k] as f64 - 0.5 + 1e-6;
            !achse(v, n).map_or_else(|| (0..3).all(innen), innen)
        })
    }

    /// Setzt den Punkt auf die angeklickte Stelle des gezeigten Bildes, auch wenn schon ein anderes gerechnet wird
    fn klick(&self, i: usize, p: Punkt) {
        let Some(s) = self.felder[i].bild.borrow().as_ref().map(|b| b.0) else { return };
        let (x, y) = self.im_bild(i, &s, p);
        self.setze_punkt(s.ort_von(x, y));
    }

    /// Linien ziehen: Nur ihre Ebenen folgen dem Zeiger, jede senkrecht zu sich
    fn punkt_nach(&self, i: usize, p: Punkt, welche: [bool; 2]) {
        let Some(s) = self.soll(i) else { return };
        let (x, y) = self.im_bild(i, &s, p);
        let (ziel, mut punkt) = (s.ort_von(x, y), self.punkt.get());
        for (j, _) in linien(i).into_iter().zip(welche).filter(|x| x.1) {
            let n = self.normale(j);
            let d = skalar(ziel, n) - skalar(punkt, n);
            punkt = std::array::from_fn(|k| punkt[k] + n[k] * d);
        }
        self.setze_punkt(punkt);
    }

    /// Die Stelle unter dem Zeiger bleibt stehen
    fn zoome(&self, i: usize, faktor: f64, um: Punkt) {
        let f = &self.felder[i];
        let (x, y, w, h) = self.flaechen()[i];
        let neu = (f.zoom.get() * faktor).clamp(0.1, 60.0);
        let q = neu / f.zoom.get();
        let (mx, my) = (um.0 - x - w / 2.0, um.1 - y - h / 2.0);
        let (dx, dy) = f.versatz.get();
        f.zoom.set(neu);
        f.versatz.set(((dx - mx) * q + mx, (dy - my) * q + my));
        self.obj().queue_draw();
    }
}
