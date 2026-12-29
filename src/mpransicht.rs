//! Drei gekoppelte Schnittebenen (MPR). Volumen, Fenster, SUV, Werkzeug und Hinweise kommen aus der Bildansicht, damit
//! nichts doppelt im Speicher liegt oder auseinanderläuft.
use crate::ansicht::{Ansicht, Volumenstand, Werkzeug, komma, schrift, schriftzug, zahl};
use crate::bild::Fenster;
use crate::geometrie::{Lage, V3, skalar};
use crate::modell::Serie;
use crate::mpr::{Art, Ebene, Schnitt, achse, gerade, kreuzpunkt, raster, schneide};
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

fn name(e: Ebene) -> (&'static str, &'static str) {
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

/// Welche Ebenen die senkrechte und die waagerechte Linie zeigen
fn linien(e: Ebene) -> [Ebene; 2] {
    match e {
        Ebene::Axial => [Ebene::Sagittal, Ebene::Koronar],
        Ebene::Koronar => [Ebene::Sagittal, Ebene::Axial],
        Ebene::Sagittal => [Ebene::Koronar, Ebene::Axial],
    }
}

struct Feld {
    bild: RefCell<Option<(Schnitt, Vec<f32>)>>,
    textur: RefCell<Option<gdk::Texture>>,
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
        Feld { bild: RefCell::default(), textur: RefCell::default(), rechnet: Cell::default(), veraltet: Cell::default(), abbruch: RefCell::default(), zoom: Cell::new(1.0), versatz: Cell::default() }
    }
}

#[derive(Clone, Copy)]
enum Ziehen {
    Nichts,
    /// Senkrechte, waagerechte Linie
    Kreuz(bool, bool),
    Fenstern,
    Verschieben,
    Zoomen,
}

#[derive(Default)]
pub struct Innen {
    quelle: glib::WeakRef<Ansicht>,
    an: Cell<bool>,
    volumen: RefCell<Option<Arc<Volumen>>>,
    meldung: RefCell<Option<String>>,
    /// Gemeinsamer Punkt aller Ebenen im Patienten
    punkt: Cell<V3>,
    dicke: Cell<f64>,
    art: Cell<Art>,
    /// Serie, zu der der Punkt gehört
    serie: RefCell<Option<(Weak<Vec<Serie>>, usize)>>,
    felder: [Feld; 3],
    /// Fenster und Richtung, mit denen die Texturen gerechnet sind
    grau: Cell<Option<(Fenster, bool)>>,
    maus: Cell<Option<Punkt>>,
    aktiv: Cell<usize>,
    rad: Cell<f64>,
}

#[glib::object_subclass]
impl ObjectSubclass for Innen {
    const NAME: &'static str = "TomelaMprAnsicht";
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
    /// Alle Ebenen zeigen den gewählten Punkt
    pub fertig: bool,
    pub meldung: Option<String>,
    pub zeiger: Option<String>,
    pub zoom: [f64; 3],
    pub dicke: f64,
}

fn grau(werte: &[f32], f: Fenster, dunkelt: bool) -> Vec<u8> {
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
        let (lang, anteile) = (if w >= h { w } else { h }, [0.0, 0.4, 0.7, 1.0]);
        std::array::from_fn(|i| {
            let (a, b) = (anteile[i] * lang, anteile[i + 1] * lang - if i < 2 { 3.0 } else { 0.0 });
            if w >= h { (a, 0.0, b - a, h) } else { (0.0, a, w, b - a) }
        })
    }

    fn feld_bei(&self, p: Punkt) -> Option<usize> {
        self.flaechen().iter().position(|(x, y, w, h)| p.0 >= *x && p.0 < x + w && p.1 >= *y && p.1 < y + h)
    }

    /// Schnitt → Fläche: links, oben, Bildschirmpunkte je mm
    fn abbildung(&self, i: usize, s: &Schnitt) -> (f64, f64, f64) {
        let (x, y, w, h) = self.flaechen()[i];
        let (bw, bh) = (s.masse[0] as f64 * s.punkt[0], s.masse[1] as f64 * s.punkt[1]);
        let f = &self.felder[i];
        let q = (w / bw).min(h / bh) * f.zoom.get();
        let (dx, dy) = f.versatz.get();
        (x + (w - bw * q) / 2.0 + dx, y + (h - bh * q) / 2.0 + dy, q)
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

    fn soll(&self, i: usize) -> Option<Schnitt> {
        let v = self.volumen.borrow();
        let v = v.as_ref()?;
        let achsen = EBENEN[i].achsen();
        Some(Schnitt { dicke: self.dicke.get(), art: self.art.get(), ..Schnitt::durch(v, achsen, self.punkt.get(), raster(v, achsen)) })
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
            if (alt.dicke, alt.art) != (s.dicke, s.art) {
                feld.abbruch.borrow().store(true, Ordering::Relaxed);
            }
            return;
        }
        let Some(v) = self.volumen.borrow().clone() else { return };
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
        self.punkt.set(kreuzpunkt(&v, p));
        self.rechne_alle();
        self.obj().queue_draw();
    }

    /// Schiebt die Ebene senkrecht zu sich um ganze Schichten der Aufnahme weiter
    fn blaettere(&self, i: usize, um: f64) {
        let Some(v) = self.volumen.borrow().clone() else { return };
        let [r, u] = EBENEN[i].achsen();
        let n = crate::geometrie::kreuz(r, u);
        let neigung = v.gitter.achsen.map(|a| skalar(a, n).abs());
        let a = (0..3).max_by(|a, b| neigung[*a].total_cmp(&neigung[*b])).unwrap_or(0);
        let p = self.punkt.get();
        self.setze_punkt(std::array::from_fn(|k| p[k] + n[k] * um * v.gitter.schritt[a]));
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
        let echt = gerade(v, [s.rechts, s.unten]);
        if echt {
            let ([a, b], _) = s.punkt_von(v.gitter.ort(v.gitter.index(s.ort_von(x, y)).map(f64::round)));
            (x, y) = (a, b);
        }
        let (x, y) = (x.round(), y.round());
        if x < 0.0 || y < 0.0 || x >= s.masse[0] as f64 || y >= s.masse[1] as f64 {
            return None;
        }
        let w = Some(werte[y as usize * s.masse[0] + x as usize] as f64).filter(|w| w.is_finite())?;
        let t = if Self::faktoren(v).is_some() { format!("SUV {}", komma(w, 2)) } else { format!("{} {}", zahl(w), v.einheit) };
        Some(if echt { t } else { t + " (interpoliert)" })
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
            for (i, f) in self.flaechen().into_iter().enumerate() {
                s.push_clip(&graphene::Rect::new(f.0 as f32, f.1 as f32, f.2 as f32, f.3 as f32));
                self.zeichne_feld(s, i, f, &q);
                s.pop();
            }
            let [a, b, _] = self.flaechen();
            for (x, y, br, ho) in [a, b] {
                let r = if w >= h { (x + br, 0.0, 3.0, h) } else { (0.0, y + ho, w, 3.0) };
                s.append_color(&gdk::RGBA::new(0.3, 0.3, 0.3, 1.0), &graphene::Rect::new(r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32));
            }
            if q.beschriftung() {
                let mut links: Vec<String> = self.zeigertext().into_iter().collect();
                let zusatz = q.fenster_zusatz();
                if let Some((f, _)) = self.grau.get() {
                    links.push(match q.hat_suv() {
                        true => format!("SUV {} bis {}{zusatz}", zahl(f.mitte - f.breite / 2.0), zahl(f.mitte + f.breite / 2.0)),
                        false => format!("Fenster {} / {}{zusatz}", zahl(f.mitte), zahl(f.breite)),
                    });
                }
                schrift(&*o, s, ganz, &links.join("\n"), 0.0, 1.0, &weiss);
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
        if q.hat_kugeln() {
            zeilen.push("Messkugeln sind nur in der Einzelansicht zu sehen (R)".into());
        }
        let mut da = std::collections::HashSet::new();
        zeilen.retain(|z| da.insert(z.clone()));
        if matches!(q.werkzeug(), Werkzeug::Messen | Werkzeug::Kugel) {
            zeilen.push("Messen geht noch nur in der Einzelansicht (R)".into());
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
        let t = feld
            .textur
            .borrow_mut()
            .get_or_insert_with(|| {
                let [b, h] = schnitt.masse;
                let g = glib::Bytes::from_owned(grau(werte, fenster, dunkelt));
                gdk::MemoryTexture::new(b as i32, h as i32, gdk::MemoryFormat::G8, &g, b).upcast()
            })
            .clone();
        let (l, ob, je) = self.abbildung(i, schnitt);
        let (bw, bh) = (schnitt.masse[0] as f64 * schnitt.punkt[0] * je, schnitt.masse[1] as f64 * schnitt.punkt[1] * je);
        let filter = if je * schnitt.punkt[0] > 8.0 { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
        s.append_scaled_texture(&t, filter, &graphene::Rect::new(l as f32, ob as f32, bw as f32, bh as f32));

        // Linien der beiden anderen Ebenen, in der Mitte offen, damit sie den Befund nicht verdecken
        let (x, y) = self.auf_flaeche(i, schnitt, self.punkt.get());
        let (fx, fy, fw, fh) = flaeche;
        let [senkrecht, waagerecht] = linien(e).map(farbe);
        let strich = |x0: f64, y0: f64, b: f64, h: f64, f: &gdk::RGBA| {
            if b > 0.0 && h > 0.0 {
                let f = gdk::RGBA::new(f.red(), f.green(), f.blue(), 0.7);
                s.append_color(&f, &graphene::Rect::new(x0 as f32, y0 as f32, b as f32, h as f32));
            }
        };
        const LUECKE: f64 = 14.0;
        strich(x - 0.5, fy, 1.0, y - LUECKE - fy, &senkrecht);
        strich(x - 0.5, y + LUECKE, 1.0, fy + fh - y - LUECKE, &senkrecht);
        strich(fx, y - 0.5, x - LUECKE - fx, 1.0, &waagerecht);
        strich(x + LUECKE, y - 0.5, fx + fw - x - LUECKE, 1.0, &waagerecht);

        // Die Ebene steht immer da, denn davon hängt ab, was links und rechts ist
        let (titel, achse) = name(e);
        let k = match e {
            Ebene::Axial => 2,
            Ebene::Koronar => 1,
            Ebene::Sagittal => 0,
        };
        let mut kopf = titel.to_string();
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
        if q.beschriftung() {
            kopf += &format!("\n{achse} {} mm", komma(schnitt.ort[k], 1));
        }
        // Spitzen erscheinen dann etwas niedriger; das muss am Bild stehen, nicht nur am Zeiger
        if self.volumen.borrow().as_ref().is_some_and(|v| !gerade(v, [schnitt.rechts, schnitt.unten])) {
            kopf += "\ninterpoliert";
        }
        if warten {
            kopf += "\nrechnet …";
        }
        schrift(&*o, s, flaeche, &kopf, 0.0, 0.0, &farbe(e));
        if q.beschriftung() {
            let gelb = gdk::RGBA::new(1.0, 0.85, 0.4, 1.0);
            let lage = Lage { ort: schnitt.ort, rechts: schnitt.rechts, unten: schnitt.unten };
            let [li, re, ob, un] = lage.raender();
            for (t, x, y) in [(li, 0.0, 0.5), (re, 1.0, 0.5), (ob, 0.5, 0.0), (un, 0.5, 1.0)] {
                schrift(&*o, s, flaeche, &t, x, y, &gelb);
            }
            // Patient und Serie oben rechts in der letzten Fläche, umbrochen statt abgeschnitten
            if i == 2 {
                let p = o.create_pango_layout(Some(&q.kopfzeilen().join("\n")));
                p.set_alignment(gtk::pango::Alignment::Right);
                p.set_width(((fw / 2.0 - 30.0).max(60.0) as i32) * gtk::pango::SCALE);
                p.set_wrap(gtk::pango::WrapMode::WordChar);
                let (tw, _) = p.pixel_size();
                p.set_width(tw * gtk::pango::SCALE);
                schriftzug(s, &p, (fx + fw - 10.0 - tw as f64) as f32, (fy + 10.0) as f32, &gdk::RGBA::new(0.95, 0.95, 0.95, 1.0));
            }
        }
    }
}

impl MprAnsicht {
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
            // Der Punkt beginnt auf der gerade gezeigten Schicht
            self.aktualisiere();
        } else {
            if i.volumen.borrow().is_some() {
                q.zeige_ort(i.punkt.get());
            }
            // Volumen und Bilder freigeben: Es können Gigabytes sein, und Patientendaten
            i.volumen.replace(None);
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
            if let Some(v) = neu {
                // Dieselbe Serie, nur neu geladen (eigene PET-Angaben): Der Punkt bleibt
                let neu = q.gezeigte_serie();
                let alt = i.serie.replace(neu.clone());
                let bleibt = alt.zip(neu).is_some_and(|(a, b)| a.0.ptr_eq(&b.0) && a.1 == b.1);
                i.setze_punkt(if bleibt { i.punkt.get() } else { q.ort_der_mitte(&v) });
                if !bleibt {
                    self.einpassen();
                }
            }
        }
        let g = q.fenster_oder_tabelle().map(|f| (f, q.dunkelt()));
        if i.grau.replace(g) != g {
            i.felder.iter().for_each(|f| drop(f.textur.replace(None)));
        }
        self.queue_draw();
    }

    /// 0 mm ist ein dünner Schnitt
    pub fn setze_dicke(&self, mm: f64) {
        self.imp().dicke.set(mm);
        self.imp().rechne_alle();
    }

    pub fn setze_art(&self, a: Art) {
        self.imp().art.set(a);
        self.imp().rechne_alle();
    }

    pub fn einpassen(&self) {
        for f in &self.imp().felder {
            f.zoom.set(1.0);
            f.versatz.set((0.0, 0.0));
        }
        self.queue_draw();
    }

    pub fn zustand(&self) -> MprZustand {
        let i = self.imp();
        let fertig = (0..3).all(|k| {
            let soll = i.soll(k);
            soll.is_some() && i.felder[k].rechnet.get().is_none() && i.felder[k].bild.borrow().as_ref().map(|b| b.0) == soll
        });
        MprZustand {
            punkt: i.punkt.get(),
            fertig,
            meldung: i.meldung.borrow().clone(),
            zeiger: i.zeigertext(),
            zoom: std::array::from_fn(|k| i.felder[k].zoom.get()),
            dicke: i.dicke.get(),
        }
    }

    /// Stelle eines Orts im Patienten in einer Ebene (0 axial, 1 koronar, 2 sagittal)
    pub fn stelle(&self, ebene: usize, ort: V3) -> Option<Punkt> {
        let i = self.imp();
        Some(i.auf_flaeche(ebene, &i.soll(ebene)?, ort))
    }

    fn baue_bedienung(&self) {
        let tasten = gtk::ShortcutController::new();
        for (t, um) in [("Down|Right|KP_Down", 1.0), ("Up|Left|KP_Up", -1.0), ("Page_Down|space|KP_Page_Down", 10.0), ("Page_Up|BackSpace|KP_Page_Up", -10.0)] {
            let tun = gtk::CallbackAction::new(move |w, _| {
                if let Some(a) = w.downcast_ref::<MprAnsicht>() {
                    a.imp().blaettere(a.imp().aktiv.get(), um);
                }
                glib::Propagation::Stop
            });
            tasten.add_shortcut(gtk::Shortcut::new(Some(gtk::ShortcutTrigger::parse_string(t).expect("feste Tasten")), Some(tun)));
        }
        self.add_controller(tasten);

        let rad = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let a = self.downgrade();
        rad.connect_scroll(move |r, _, dy| {
            let Some(a) = a.upgrade() else { return glib::Propagation::Proceed };
            let i = a.imp();
            let dy = if r.unit() == gdk::ScrollUnit::Surface { dy / 25.0 } else { dy };
            if r.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                i.zoome(i.aktiv.get(), 1.15f64.powf(-dy), i.maus.get().unwrap_or_default());
            } else {
                let summe = i.rad.get() + dy;
                i.rad.set(summe - summe.trunc());
                if summe.trunc() != 0.0 {
                    i.blaettere(i.aktiv.get(), summe.trunc());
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

        // Links: Klick setzt den Punkt, Ziehen an einer Linie verschiebt sie, sonst gilt das Werkzeug
        for taste in [gdk::BUTTON_PRIMARY, gdk::BUTTON_MIDDLE, gdk::BUTTON_SECONDARY] {
            let z = gtk::GestureDrag::new();
            z.set_button(taste);
            let stand = std::rc::Rc::new(Cell::new((0usize, Ziehen::Nichts, (0.0, 0.0))));
            let (a, st) = (self.downgrade(), stand.clone());
            z.connect_drag_begin(move |_, x, y| {
                let Some(a) = a.upgrade() else { return };
                a.grab_focus();
                let i = a.imp();
                let Some(f) = i.feld_bei((x, y)) else { return st.set((0, Ziehen::Nichts, (0.0, 0.0))) };
                let was = match taste {
                    gdk::BUTTON_SECONDARY => Ziehen::Zoomen,
                    gdk::BUTTON_MIDDLE => Ziehen::Verschieben,
                    _ => {
                        let nah = i.felder[f].bild.borrow().as_ref().map_or((false, false), |(s, _)| {
                            let (kx, ky) = i.auf_flaeche(f, s, i.punkt.get());
                            ((x - kx).abs() <= GREIFEN, (y - ky).abs() <= GREIFEN)
                        });
                        match i.quelle.upgrade().map(|q| q.werkzeug()) {
                            _ if nah.0 || nah.1 => Ziehen::Kreuz(nah.0, nah.1),
                            Some(Werkzeug::Verschieben) => Ziehen::Verschieben,
                            Some(Werkzeug::Fenstern) => Ziehen::Fenstern,
                            _ => Ziehen::Nichts,
                        }
                    }
                };
                st.set((f, was, (0.0, 0.0)));
            });
            let (a, st) = (self.downgrade(), stand.clone());
            z.connect_drag_update(move |g, x, y| {
                let Some(a) = a.upgrade() else { return };
                let i = a.imp();
                let (f, was, (vx, vy)) = st.get();
                st.set((f, was, (x, y)));
                let (dx, dy) = (x - vx, y - vy);
                let start = g.start_point().unwrap_or_default();
                match was {
                    Ziehen::Nichts => {}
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
                    Ziehen::Kreuz(senkrecht, waagerecht) => i.punkt_nach(f, (start.0 + x, start.1 + y), senkrecht, waagerecht),
                }
            });
            let a = self.downgrade();
            z.connect_drag_end(move |g, dx, dy| {
                let Some(a) = a.upgrade() else { return };
                if taste == gdk::BUTTON_PRIMARY && dx.hypot(dy) <= 3.0 {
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

    /// Linien ziehen: Punkt in der Ebene versetzen, ihre Tiefe bleibt
    fn punkt_nach(&self, i: usize, p: Punkt, waagerecht: bool, senkrecht: bool) {
        let Some(s) = self.soll(i) else { return };
        let ([x, y], _) = s.punkt_von(self.punkt.get());
        let (nx, ny) = self.im_bild(i, &s, p);
        self.setze_punkt(s.ort_von(if waagerecht { nx } else { x }, if senkrecht { ny } else { y }));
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
