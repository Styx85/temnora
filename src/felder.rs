//! Mehrere Felder im Gleichlauf: verschiedene Serien oder dieselbe in verschiedenen Fenstern. Gekoppelt wird nach dem Ort
//! im Patienten in mm, nie nach der Bildnummer.
use crate::anordnung::{Feldplan, Rolle, lungenserie};
use crate::ansicht::{Ansicht, GEAENDERT, PET_FENSTER, Werkzeug, komma, schrift, zahl};
use crate::bild::Fenster;
use crate::eigene::Eigene;
use crate::geometrie::{Lage, V3, kreuz, skalar};
use crate::modell::Serie;
use crate::mpr::{Schnitt, achse, echt, gerade, raster, schneide, spanne};
use crate::mpransicht::{grau, name};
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

struct Feld {
    plan: Feldplan,
    serie: Cell<usize>,
    /// Eigene PET-Angaben, mit denen das Volumen geladen ist
    eigene: Cell<Eigene>,
    laden: RefCell<Laden>,
    wartet: RefCell<Option<glib::JoinHandle<()>>>,
    blick: Cell<Blick>,
    /// Nur die Schicht ist bekannt; das Kreuz kommt in die Bildmitte, sobald das Volumen da ist
    mittig: Cell<bool>,
    /// Vom Benutzer eingestellt; None: Vorgabe der Rolle
    fenster: Cell<Option<Fenster>>,
    /// Aus dem Inhalt, wenn es keine Vorgabe gibt
    berechnet: Cell<Option<Fenster>>,
    umkehren: Cell<Option<bool>>,
    /// Hatte das zuletzt geladene Volumen dieser Serie einen SUV?
    hat_suv: Cell<Option<bool>>,
    bild: RefCell<Option<(Schnitt, Vec<f32>)>>,
    textur: RefCell<Option<gdk::Texture>>,
}

impl Feld {
    fn volumen(&self) -> Option<Arc<Volumen>> {
        match &*self.laden.borrow() {
            Laden::Da(v) => Some(v.clone()),
            _ => None,
        }
    }
}

impl Drop for Feld {
    fn drop(&mut self) {
        if let Some(w) = self.wartet.take() {
            w.abort();
        }
    }
}

#[derive(Clone, Copy)]
enum Ziehen {
    Nichts,
    Fenstern,
    Verschieben,
    Zoomen,
}

#[derive(Default)]
pub struct Innen {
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
    /// Auch ohne gemeinsames Bezugssystem koppeln
    erzwungen: Cell<bool>,
    rechnet: Cell<bool>,
    dauer: Cell<Duration>,
}

#[glib::object_subclass]
impl ObjectSubclass for Innen {
    const NAME: &'static str = "TomelaFelder";
    type Type = Felder;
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
    pub fenster: Option<Fenster>,
    pub je_mm: f64,
    pub hinweise: Vec<String>,
    pub gekoppelt: bool,
}

/// Haben beide Serien dasselbe, bekannte Bezugssystem? Zwei Patienten nie, auch nicht bei gleicher Kennung.
fn gleicher_bezug(serien: &[Serie], a: usize, b: usize) -> bool {
    let bezug = |i: usize| serien.get(i).map(|s| s.bezug.as_str()).filter(|b| !b.is_empty());
    let person = |i: usize| serien.get(i).map(|s| (&s.patient_id, &s.patient));
    a == b || (person(a) == person(b) && bezug(a).is_some_and(|x| bezug(b) == Some(x)))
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
        None => {
            let (s, d) = (spanne(v, n), skalar(punkt, n));
            if d < s.0 || d > s.1 {
                return None;
            }
            punkt
        }
    };
    Some(Schnitt::durch(v, achsen, ort, raster(v, achsen)))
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
        let (w, h) = (self.obj().width() as f64, self.obj().height() as f64);
        let f = self.felder.borrow();
        let Some([x, y, b, t]) = f.get(i).map(|f| f.plan.platz) else { return (0.0, 0.0, 1.0, 1.0) };
        let (x, y, b, t) = if w >= h { (x * w, y * h, b * w, t * h) } else { (y * w, x * h, t * w, b * h) };
        let rand = |ende: f64, ganz: f64| if ende < ganz - 0.5 { 3.0 } else { 0.0 };
        (x, y, (b - rand(x + b, w)).max(1.0), (t - rand(y + t, h)).max(1.0))
    }

    fn feld_bei(&self, p: Punkt) -> Option<usize> {
        (0..self.felder.borrow().len()).find(|i| {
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
        } else if self.erzwungen.get() {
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
            felder[j].blick.set(b);
            felder[j].mittig.set(felder[i].mittig.get());
        }
        drop(felder);
        self.rechne();
        self.obj().queue_draw();
    }

    /// Mitte des Bildausschnitts und Bildschirmpunkte je mm. Eingepasst wird so, dass jede Serie der Gruppe in ihr Feld passt.
    fn ausschnitt(&self, i: usize) -> Option<(V3, f64)> {
        let b = self.blick(i)?;
        let gruppe = self.gruppe(i);
        let felder = self.felder.borrow();
        let volumen: Vec<(usize, Arc<Volumen>)> = gruppe.iter().filter_map(|j| Some((*j, felder[*j].volumen()?))).collect();
        let (_, erstes) = volumen.first()?;
        let mitte = erstes.gitter.ort(erstes.masse.map(|n| (n as f64 - 1.0) / 2.0));
        let passt = volumen
            .iter()
            .map(|(j, v)| {
                let (_, _, w, h) = self.flaeche(*j);
                let halb = |a: V3| {
                    let (s, m) = (spanne(v, a), skalar(mitte, a));
                    (s.1 - m).max(m - s.0).max(1e-3)
                };
                let [r, u] = felder[*j].plan.ebene.achsen();
                (w / 2.0 / halb(r)).min(h / 2.0 / halb(u))
            })
            .fold(f64::INFINITY, f64::min);
        Some((b.mitte.unwrap_or(mitte), passt * b.zoom))
    }

    fn auf_flaeche(&self, i: usize, ort: V3) -> Option<Punkt> {
        let (mitte, je) = self.ausschnitt(i)?;
        let [r, u] = self.felder.borrow().get(i)?.plan.ebene.achsen();
        let (x, y, w, h) = self.flaeche(i);
        let d: V3 = std::array::from_fn(|k| ort[k] - mitte[k]);
        Some((x + w / 2.0 + skalar(d, r) * je, y + h / 2.0 + skalar(d, u) * je))
    }

    /// Ort unter einer Stelle der Fläche, in der Tiefe des gewählten Punkts
    fn ort_bei(&self, i: usize, p: Punkt) -> Option<V3> {
        let (mitte, je) = self.ausschnitt(i)?;
        let [r, u] = self.felder.borrow().get(i)?.plan.ebene.achsen();
        let n = kreuz(r, u);
        let (x, y, w, h) = self.flaeche(i);
        let (a, b) = ((p.0 - x - w / 2.0) / je, (p.1 - y - h / 2.0) / je);
        let punkt = self.blick(i)?.punkt;
        let tief = skalar(punkt, n) - skalar(mitte, n);
        Some(std::array::from_fn(|k| mitte[k] + r[k] * a + u[k] * b + n[k] * tief))
    }

    fn soll(&self, i: usize) -> Option<(Arc<Volumen>, Schnitt)> {
        let f = self.felder.borrow();
        let f = f.get(i)?;
        let v = f.volumen()?;
        let s = schnitt_bei(&v, f.plan.ebene.achsen(), f.blick.get().punkt)?;
        Some((v, s))
    }

    /// Rechnet alle geänderten Felder und zeigt sie erst zusammen: Keines läuft den anderen nach
    fn rechne(&self) {
        if self.rechnet.get() {
            return;
        }
        let n = self.felder.borrow().len();
        let soll: Vec<_> = (0..n).map(|i| self.soll(i)).collect();
        let ist = |i: usize| self.felder.borrow()[i].bild.borrow().as_ref().map(|b| b.0);
        if (0..n).all(|i| soll[i].as_ref().map(|s| s.1) == ist(i)) {
            return;
        }
        let auftrag: Vec<_> = (0..n).map(|i| soll[i].clone().filter(|s| Some(s.1) != ist(i))).collect();
        let leer: Vec<bool> = soll.iter().map(Option::is_none).collect();
        self.rechnet.set(true);
        let (stand, beginn, schwach) = (self.stand.get(), Instant::now(), self.obj().downgrade());
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                let nie = AtomicBool::new(false);
                auftrag.into_iter().map(|a| a.and_then(|(v, s)| Some((s, schneide(&v, suv(&v), &s, &nie)?)))).collect::<Vec<_>>()
            })
            .await;
            let Some(o) = schwach.upgrade() else { return };
            let ich = o.imp();
            ich.rechnet.set(false);
            if ich.stand.get() == stand {
                let felder = ich.felder.borrow();
                match r {
                    Ok(bilder) => {
                        for (i, b) in bilder.into_iter().enumerate().filter(|(i, b)| b.is_some() || leer[*i]) {
                            felder[i].bild.replace(b);
                            felder[i].textur.replace(None);
                        }
                    }
                    Err(_) => felder.iter().for_each(|f| {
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
    fn lade(&self, i: usize) {
        self.stand.set(self.stand.get() + 1);
        let felder = self.felder.borrow();
        let f = &felder[i];
        let (serien, serie) = (self.serien.borrow().clone(), f.serie.get());
        let eigene = self.quelle.upgrade().map(|q| q.eigene_von(serie)).unwrap_or_default();
        f.eigene.set(eigene);
        f.laden.replace(Laden::Laeuft);
        f.bild.replace(None);
        f.textur.replace(None);
        let schwach = self.obj().downgrade();
        let wartet = glib::spawn_future_local(async move {
            let r = crate::vorrat::hole(&serien, serie, eigene).await;
            let Some(o) = schwach.upgrade() else { return };
            let ich = o.imp();
            {
                let felder = ich.felder.borrow();
                let f = &felder[i];
                f.wartet.take();
                f.laden.replace(match r {
                    // Richtungen bedeuten bei Tieren etwas anderes, eine Kopplung nach Ort wäre irreführend
                    Ok(v) if v.tier => Laden::Fehler("Mehrere Felder gibt es nur für Menschen, die Richtungen sind bei Tieren andere".into()),
                    Ok(v) => {
                        if f.mittig.get() {
                            let [r, u] = f.plan.ebene.achsen();
                            let (m, mut b) = (v.gitter.ort(v.masse.map(|n| (n as f64 - 1.0) / 2.0)), f.blick.get());
                            let weg = skalar(b.punkt, kreuz(r, u)) - skalar(m, kreuz(r, u));
                            b.punkt = std::array::from_fn(|k| m[k] + kreuz(r, u)[k] * weg);
                            // Für alle, die mitlaufen: Ihre Bildfelder können andere Mitten haben
                            for j in ich.gruppe(i).into_iter().filter(|j| felder[*j].mittig.take()) {
                                felder[j].blick.set(b);
                            }
                        }
                        // Ein Fenster in SUV gilt nicht für Bq/ml und umgekehrt
                        let suv = suv(&v).is_some();
                        if f.hat_suv.replace(Some(suv)).is_some_and(|alt| alt != suv) {
                            f.fenster.set(None);
                            f.umkehren.set(None);
                        }
                        f.berechnet.set(fenster_aus(&v));
                        Laden::Da(v)
                    }
                    Err(e) => Laden::Fehler(e),
                });
            }
            ich.rechne();
            o.queue_draw();
        });
        if let Some(alt) = f.wartet.replace(Some(wartet)) {
            alt.abort();
        }
    }

    /// Geltendes Fenster und woher es kommt
    fn fenster(&self, i: usize) -> Option<(Fenster, &'static str)> {
        let f = self.felder.borrow();
        let f = f.get(i)?;
        if let Some(x) = f.fenster.get() {
            return Some((x, ""));
        }
        let ct = self.serien.borrow().get(f.serie.get())?.modalitaet == "CT";
        if ct {
            return f.plan.rolle.fenster().or(Rolle::Weichteil.fenster()).map(|x| (x, ""));
        }
        if suv(&*f.volumen()?).is_some() {
            return Some((PET_FENSTER, ""));
        }
        Some((f.berechnet.get()?, " (berechnet)"))
    }

    fn dunkelt(&self, f: &Feld) -> bool {
        f.umkehren.get().unwrap_or_else(|| f.volumen().is_some_and(|v| suv(&v).is_some()))
    }

    /// Wert dieses Feldes an einem Ort seiner gezeigten Schicht
    fn wert(&self, i: usize, ort: V3) -> Option<String> {
        let felder = self.felder.borrow();
        let f = felder.get(i)?;
        let (v, bild) = (f.volumen()?, f.bild.borrow());
        let (s, werte) = bild.as_ref()?;
        let (mut p, _) = s.punkt_von(ort);
        // Entlang der Aufnahme den nächsten echten Bildpunkt nennen
        let echt = echt(&v, s);
        if echt {
            p = s.punkt_von(v.gitter.ort(v.gitter.index(s.ort_von(p[0], p[1])).map(f64::round))).0;
        }
        let (x, y) = (p[0].round(), p[1].round());
        if x < 0.0 || y < 0.0 || x >= s.masse[0] as f64 || y >= s.masse[1] as f64 {
            return None;
        }
        let w = Some(werte[y as usize * s.masse[0] + x as usize] as f64).filter(|w| w.is_finite())?;
        let t = if suv(&v).is_some() { format!("SUV {}", komma(w, 2)) } else { format!("{} {}", zahl(w), v.einheit) };
        Some(if echt { t } else { t + "\n(interpoliert)" })
    }

    /// Ort unter dem Zeiger und das Feld, in dem er steht
    fn zeiger(&self) -> Option<(usize, V3)> {
        let m = self.maus.get()?;
        let i = self.feld_bei(m)?;
        Some((i, self.ort_bei(i, m)?))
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
                if schnitt_bei(v, f.plan.ebene.achsen(), f.blick.get().punkt).is_none() {
                    z.push("Diese Serie hat hier keine Schicht".into());
                }
                z.extend(v.hinweise.iter().map(|h| h.to_string()));
                if let Some(Err(e)) = &v.suv {
                    z.push(format!("Kein SUV: {e}"));
                }
            }
        }
        if f.eigene.get().aendert_suv() {
            z.push(GEAENDERT.into());
        }
        let von = |f: &Feld| serien.get(f.serie.get());
        if let (Some(a), Some(b)) = (von(f), von(&felder[0])) {
            if (&a.patient, &a.patient_id) != (&b.patient, &b.patient_id) {
                z.push("Anderer Patient als im ersten Feld".into());
            } else if a.studie_uid != b.studie_uid {
                z.push(format!("Andere Untersuchung als im ersten Feld ({})", if a.datum.is_empty() { "ohne Datum" } else { &a.datum }));
            }
        }
        let andere = |k: Kopplung| (0..felder.len()).any(|j| self.kopplung(i, j) == k);
        if andere(Kopplung::Erzwungen) {
            z.push("Von Hand gekoppelt, gleiche Lage ist nicht gesichert".into());
        } else if andere(Kopplung::Fremd) {
            let unbekannt = von(f).is_some_and(|s| s.bezug.is_empty());
            z.push(if unbekannt { "Bezugssystem unbekannt, läuft nicht mit" } else { "Kein gemeinsames Bezugssystem, läuft nicht mit" }.into());
        }
        if i == 0 {
            if let Some(q) = self.quelle.upgrade() {
                z.extend(q.warnung());
                if q.hat_kugeln() {
                    z.push("Messkugeln sind nur in der Einzelansicht zu sehen".into());
                }
                if matches!(q.werkzeug(), Werkzeug::Messen | Werkzeug::Kugel) {
                    z.push("Messen geht noch nur in der Einzelansicht".into());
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
        for i in 0..self.felder.borrow().len() {
            let (x, y, b, t) = self.flaeche(i);
            let r = graphene::Rect::new(x as f32, y as f32, b as f32, t as f32);
            s.push_clip(&r);
            s.append_color(&gdk::RGBA::BLACK, &r);
            self.zeichne_feld(s, i, zeiger);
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
        let fenster = self.fenster(i);
        if let (Some((schnitt, werte)), Some((fe, _)), Some((_, je))) = (bild.as_ref(), fenster, self.ausschnitt(i)) {
            let t = f
                .textur
                .borrow_mut()
                .get_or_insert_with(|| {
                    let [b, h] = schnitt.masse;
                    let g = glib::Bytes::from_owned(grau(werte, fe, self.dunkelt(f)));
                    gdk::MemoryTexture::new(b as i32, h as i32, gdk::MemoryFormat::G8, &g, b).upcast()
                })
                .clone();
            // Lage aus dem Ort im Patienten: So liegen verschieden große Bildfelder richtig zueinander
            if let Some((l, ob)) = self.auf_flaeche(i, schnitt.ort_von(-0.5, -0.5)) {
                let (bw, bh) = (schnitt.masse[0] as f64 * schnitt.punkt[0] * je, schnitt.masse[1] as f64 * schnitt.punkt[1] * je);
                let filter = if je * schnitt.punkt[0] > 8.0 { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
                s.append_scaled_texture(&t, filter, &graphene::Rect::new(l as f32, ob as f32, bw as f32, bh as f32));
            }
        }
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
        if let Some((j, ort)) = hier.filter(|z| z.0 != i && bild.is_some()) {
            debug_assert_ne!(i, j);
            kreuz_an(ort, 0.0, 6.0, &gelb);
        }

        let serien = self.serien.borrow();
        let Some(serie) = serien.get(f.serie.get()) else { return };
        // Name der Rolle nur, wenn die Serie auch dazu passt
        // und ihr Fenster nicht verstellt ist
        let passt = serie.modalitaet == f.plan.rolle.modalitaet() && (serie.modalitaet != "CT" || f.fenster.get().is_none());
        let rolle = if passt { f.plan.rolle.name() } else { &serie.modalitaet };
        let mut kopf = rolle.to_string();
        let [r, u] = f.plan.ebene.achsen();
        let (titel, buchstabe) = name(f.plan.ebene);
        if let Some((schnitt, _)) = bild.as_ref() {
            kopf += &format!("\n{titel}, {buchstabe} {} mm", komma(skalar(schnitt.ort, kreuz(r, u)), 1));
            if f.volumen().is_some_and(|v| !echt(&v, schnitt)) {
                kopf += "\ninterpoliert";
            }
        }
        if q.beschriftung() {
            kopf += &format!("\n{}", if serie.name.is_empty() { "Ohne Bezeichnung" } else { &serie.name });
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
        if q.patient_zeigen() && (i == 0 || q.beschriftung()) {
            let person: Vec<&str> = [&serie.patient, &serie.patient_id, &serie.datum].into_iter().map(String::as_str).filter(|x| !x.is_empty()).collect();
            if !person.is_empty() {
                rechts(&person.join("\n"), &weiss);
            }
        }

        // Messwert und Fenster mit Einheit
        let mut unten: Vec<String> = hier.and_then(|(_, ort)| self.wert(i, ort)).into_iter().collect();
        if let Some((fe, zusatz)) = fenster {
            let v = f.volumen();
            unten.push(match v.as_deref() {
                Some(v) if suv(v).is_some() => format!("SUV {} bis {}{zusatz}", zahl(fe.mitte - fe.breite / 2.0), zahl(fe.mitte + fe.breite / 2.0)),
                Some(v) => format!("Fenster {} / {} {}{zusatz}", zahl(fe.mitte), zahl(fe.breite), v.einheit),
                None => String::new(),
            });
        }
        schrift(&*o, s, flaeche, unten.join("\n").trim_end(), 0.0, 1.0, &weiss);
        if q.beschriftung() && bild.is_some() {
            let lage = Lage { ort: [0.0; 3], rechts: r, unten: u };
            let [li, re, ob, un] = lage.raender();
            // Oben und unten steht Text in den Ecken; diese beiden liegen deshalb etwas tiefer und höher
            for (t, x, y) in [(li, 0.0, 0.5), (re, 1.0, 0.5), (ob, 0.5, 0.16), (un, 0.5, 0.88)] {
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
        let Some(mut b) = self.blick(i) else { return };
        let gruppe = self.gruppe(i);
        let felder = self.felder.borrow();
        let Some(v) = felder[i].volumen() else { return };
        let [r, u] = felder[i].plan.ebene.achsen();
        let n = kreuz(r, u);
        let schritt = schichtabstand(&v, n);
        // Von der Mitte der gezeigten Schicht aus, damit nie eine übersprungen wird
        let von = schnitt_bei(&v, [r, u], b.punkt).map_or(skalar(b.punkt, n), |s| skalar(s.ort, n));
        // Bis zum Ende der längsten Serie der Gruppe, denn dort zeigt noch ein anderes Feld etwas
        let grenzen = gruppe.iter().filter_map(|j| felder[*j].volumen()).map(|v| (spanne(&v, n), schichtabstand(&v, n) / 2.0));
        let (a, z) = grenzen.fold((f64::INFINITY, f64::NEG_INFINITY), |g, (s, h)| (g.0.min(s.0 + h), g.1.max(s.1 - h)));
        // Im Bild nach unten heißt auf axialen Bildern fußwärts
        let ziel = (von - um * schritt).clamp(a.min(z), z.max(a));
        let d = ziel - skalar(b.punkt, n);
        b.punkt = std::array::from_fn(|k| b.punkt[k] + n[k] * d);
        drop(felder);
        self.schaue(i, b);
    }

    fn klick(&self, i: usize, p: Punkt) {
        if let (Some(mut b), Some(ort)) = (self.blick(i), self.ort_bei(i, p)) {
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
        let [r, u] = self.felder.borrow()[i].plan.ebene.achsen();
        b.mitte = Some(std::array::from_fn(|k| mitte[k] - (r[k] * dx + u[k] * dy) / je));
        self.schaue(i, b);
    }

    fn fenstere(&self, i: usize, dx: f64, dy: f64) {
        let Some((f, _)) = self.fenster(i) else { return };
        let felder = self.felder.borrow();
        let richtung = if self.dunkelt(&felder[i]) { -1.0 } else { 1.0 };
        // Wie im Einzelbild
        let breite = (f.breite * (dx / 250.0).exp()).clamp(1e-6, 1e9);
        felder[i].fenster.set(Some(Fenster { breite, mitte: f.mitte + dy * f.breite / 400.0 * richtung }));
        felder[i].textur.replace(None);
        self.obj().queue_draw();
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
            serie: Cell::new(*s),
            eigene: Cell::default(),
            laden: RefCell::default(),
            wartet: RefCell::default(),
            blick: Cell::new(blick(*s).0),
            mittig: Cell::new(blick(*s).1),
            fenster: Cell::default(),
            berechnet: Cell::default(),
            umkehren: Cell::default(),
            hat_suv: Cell::default(),
            bild: RefCell::default(),
            textur: RefCell::default(),
        });
        let felder: Vec<_> = felder.collect();
        drop(i.felder.replace(felder));
        i.serien.replace(serien);
        i.aktiv.set(0);
        i.getrennt.set(false);
        i.erzwungen.set(false);
        i.stand.set(i.stand.get() + 1);
        (0..belegung.len()).for_each(|k| i.lade(k));
        self.queue_draw();
    }

    /// Alles freigeben: Es können Gigabytes sein, und Patientendaten
    pub fn leere(&self) {
        let i = self.imp();
        i.stand.set(i.stand.get() + 1);
        drop(i.felder.take());
        i.serien.take();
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
        let neu: Vec<usize> = i.felder.borrow().iter().enumerate().filter(|(_, f)| f.eigene.get() != q.eigene_von(f.serie.get())).map(|x| x.0).collect();
        neu.into_iter().for_each(|k| i.lade(k));
        self.queue_draw();
    }

    /// Hängt eine andere Serie in ein Feld
    pub fn setze_serie(&self, feld: usize, serie: usize) {
        let i = self.imp();
        if feld >= i.felder.borrow().len() || i.felder.borrow()[feld].serie.get() == serie || serie >= i.serien.borrow().len() {
            return;
        }
        {
            let f = &i.felder.borrow()[feld];
            f.serie.set(serie);
            f.fenster.set(None);
            f.umkehren.set(None);
            f.hat_suv.set(None);
            f.berechnet.set(None);
        }
        // Läuft es mit, übernimmt es den Blick der anderen; sonst beginnt es in der Mitte seiner Serie
        let andere = i.gruppe(feld).into_iter().find(|j| *j != feld).and_then(|j| Some((i.blick(j)?, i.felder.borrow()[j].mittig.get())));
        let eigener = mittlere_schicht(&i.serien.borrow()[serie]).map(|punkt| Blick { punkt, mitte: None, zoom: 1.0 });
        if let Some((b, mittig)) = andere.or(eigener.map(|b| (b, true))) {
            i.felder.borrow()[feld].blick.set(b);
            i.felder.borrow()[feld].mittig.set(mittig);
        }
        i.lade(feld);
        self.queue_draw();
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
        }
    }

    /// Fenster des aktiven Feldes, wenn es zu seiner Serie passt
    pub fn setze_fenster(&self, modalitaet: &str, f: Fenster) {
        let i = self.imp();
        let k = i.ziel();
        let felder = i.felder.borrow();
        let Some(feld) = felder.get(k) else { return };
        let passt = i.serien.borrow().get(feld.serie.get()).is_some_and(|s| s.modalitaet == modalitaet);
        // Ohne SUV wären es Bq/ml
        if passt && (modalitaet != "PT" || feld.volumen().is_some_and(|v| suv(&v).is_some())) {
            feld.fenster.set(Some(f));
            feld.textur.replace(None);
            self.queue_draw();
        }
    }

    pub fn fenster_vorgabe(&self) {
        let i = self.imp();
        if let Some(f) = i.felder.borrow().get(i.ziel()) {
            f.fenster.set(None);
            f.textur.replace(None);
            self.queue_draw();
        }
    }

    pub fn umkehren(&self) {
        let i = self.imp();
        if let Some(f) = i.felder.borrow().get(i.ziel()) {
            // Vor dem Laden ist die Vorgabe noch unbekannt
            if f.volumen().is_none() {
                return;
            }
            f.umkehren.set(Some(!i.dunkelt(f)));
            f.textur.replace(None);
            self.queue_draw();
        }
    }

    pub fn einpassen(&self) {
        let i = self.imp();
        let k = i.ziel();
        if let Some(b) = i.blick(k) {
            i.schaue(k, Blick { mitte: None, zoom: 1.0, ..b });
        }
    }

    pub fn zustand(&self) -> Vec<Feldzustand> {
        let i = self.imp();
        let zeiger = i.zeiger();
        (0..i.felder.borrow().len())
            .map(|k| {
                let f = &i.felder.borrow()[k];
                let [r, u] = f.plan.ebene.achsen();
                Feldzustand {
                    serie: f.serie.get(),
                    blick: f.blick.get(),
                    tiefe: f.bild.borrow().as_ref().map(|b| skalar(b.0.ort, kreuz(r, u))),
                    wert: zeiger.filter(|(j, _)| i.gruppe(*j).contains(&k)).and_then(|(_, ort)| i.wert(k, ort)),
                    fenster: i.fenster(k).map(|x| x.0),
                    je_mm: i.ausschnitt(k).map_or(0.0, |a| a.1),
                    hinweise: i.hinweise(k),
                    gekoppelt: i.gruppe(k).len() > 1,
                }
            })
            .collect()
    }

    /// Blättert von einem Feld aus, wie mit dem Mausrad über ihm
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
                !matches!(&*f.laden.borrow(), Laden::Laeuft) && i.soll(k).map(|s| s.1) == f.bild.borrow().as_ref().map(|b| b.0)
            })
    }

    /// Dauer der letzten gemeinsamen Rechnung
    pub fn dauer(&self) -> Duration {
        self.imp().dauer.get()
    }

    /// Zahl der verschiedenen Volumen im Speicher
    pub fn volumen(&self) -> Vec<Weak<Volumen>> {
        let mut v: Vec<Weak<Volumen>> = Vec::new();
        for w in self.imp().felder.borrow().iter().filter_map(|f| f.volumen()) {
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
        let tasten = gtk::ShortcutController::new();
        for (t, um) in [("Down|Right|KP_Down", 1.0), ("Up|Left|KP_Up", -1.0), ("Page_Down|space|KP_Page_Down", 10.0), ("Page_Up|BackSpace|KP_Page_Up", -10.0)] {
            let tun = gtk::CallbackAction::new(move |w, _| {
                if let Some(a) = w.downcast_ref::<Felder>() {
                    a.imp().blaettere(a.imp().ziel(), um);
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
            let feld = i.ziel();
            i.aktiv.set(feld);
            if r.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                i.zoome(feld, 1.15f64.powf(-dy), i.maus.get().unwrap_or_default());
            } else {
                let summe = i.rad.get() + dy;
                i.rad.set(summe - summe.trunc());
                if summe.trunc() != 0.0 {
                    i.blaettere(feld, summe.trunc());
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

        for taste in [gdk::BUTTON_PRIMARY, gdk::BUTTON_MIDDLE, gdk::BUTTON_SECONDARY] {
            let z = gtk::GestureDrag::new();
            z.set_button(taste);
            let stand = std::rc::Rc::new(Cell::new((0usize, Ziehen::Nichts, (0.0, 0.0), true)));
            let (a, st) = (self.downgrade(), stand.clone());
            z.connect_drag_begin(move |_, x, y| {
                let Some(a) = a.upgrade() else { return };
                a.grab_focus();
                let i = a.imp();
                let Some(f) = i.feld_bei((x, y)) else { return st.set((0, Ziehen::Nichts, (0.0, 0.0), true)) };
                i.aktiv.set(f);
                let was = match (taste, i.quelle.upgrade().map(|q| q.werkzeug())) {
                    (gdk::BUTTON_SECONDARY, _) => Ziehen::Zoomen,
                    (gdk::BUTTON_MIDDLE, _) | (_, Some(Werkzeug::Verschieben)) => Ziehen::Verschieben,
                    (_, Some(Werkzeug::Fenstern)) => Ziehen::Fenstern,
                    _ => Ziehen::Nichts,
                };
                st.set((f, was, (0.0, 0.0), false));
            });
            let (a, st) = (self.downgrade(), stand.clone());
            z.connect_drag_update(move |g, x, y| {
                let Some(a) = a.upgrade() else { return };
                let i = a.imp();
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
                    Ziehen::Fenstern => i.fenstere(f, dx, dy),
                }
            });
            let a = self.downgrade();
            z.connect_drag_end(move |g, _, _| {
                let Some(a) = a.upgrade() else { return };
                let (f, _, _, weit) = stand.get();
                if taste == gdk::BUTTON_PRIMARY && !weit {
                    a.imp().klick(f, g.start_point().unwrap_or_default());
                }
            });
            self.add_controller(z);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpr::Ebene;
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
            tier: false,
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
