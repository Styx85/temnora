//! Verbesserte Fassungen eines CT oder PET für die Anzeige: je Volumen und Wahl nur einmal gerechnet, im Hintergrund.
//! Fertige bleiben beim Original im Speicher: Aus- und wieder Einschalten rechnet nichts neu.
//! Nur im Oberflächenfaden rufen. Messwerte kommen immer vom Original.
use crate::petrauschen;
use crate::verbesserung::{Staerke, geeignet, glaette_schnell, schaerfe, verbessere};
use crate::volumen::Volumen;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fassung {
    pub glatt: Option<Staerke>,
    pub scharf: bool,
    /// Schnell und grob geglättet, bis die genaue Fassung da ist
    pub vorschau: bool,
}

impl Fassung {
    pub fn original(self) -> bool {
        self == Fassung::default()
    }

    /// Unterscheidet gerechnete Schnitte; 0 ist das Original
    pub fn nummer(self) -> u8 {
        let glatt = match self.glatt {
            None => 0,
            Some(Staerke::Leicht) => 1,
            Some(Staerke::Stark) => 2,
        };
        glatt + if self.scharf { 3 } else { 0 } + if self.vorschau { 6 } else { 0 }
    }

    pub fn aus_nummer(n: u8) -> Self {
        let glatt = [None, Some(Staerke::Leicht), Some(Staerke::Stark)][n as usize % 3];
        Fassung { glatt, scharf: n % 6 >= 3, vorschau: n >= 6 }
    }

    /// Kennzeichnung im Bild
    pub fn name(self) -> String {
        let glatt = self.glatt.map(|g| match g {
            Staerke::Leicht => "rauschgemindert",
            Staerke::Stark => "stark rauschgemindert",
        });
        glatt.into_iter().chain(self.scharf.then_some("Kanten angehoben")).collect::<Vec<_>>().join(", ")
    }
}

/// Was der Benutzer für CT und PET eingeschaltet hat, unabhängig voneinander; ab Werk nichts
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wunsch {
    pub ct: Fassung,
    pub pet: Option<Staerke>,
}

impl Wunsch {
    pub fn fuer(self, v: &Volumen) -> Fassung {
        if ist_pet(v) {
            Fassung { glatt: self.pet, ..Fassung::default() }
        } else if v.einheit == "HU" {
            self.ct
        } else {
            Fassung::default()
        }
    }
}

pub fn ist_pet(v: &Volumen) -> bool {
    v.suv.is_some()
}

/// Meldung, wenn die genaue Fassung die Vorschau ablöst
pub fn fertigtext(v: &Volumen, f: Fassung) -> String {
    format!("{} fertig gerechnet: {}", if ist_pet(v) { "PET" } else { "CT" }, f.name())
}

/// Fertige Fassungen eines Volumens, die zuletzt gebrauchte am Ende
pub type Verwahrt = Mutex<Vec<(Fassung, Arc<Volumen>)>>;

/// So viel verwahrt ein Volumen höchstens, reicht für vier Fassungen eines Ganzkörper-CT mit 380 Schichten zu 512 × 512.
/// Die letzte bleibt immer.
const HOECHSTENS: usize = 1600 << 20;
/// Alle Volumen zusammen
const INSGESAMT: usize = 2400 << 20;

/// Verwirft Fassungen der am längsten nicht gerechneten Volumen, bis alles zusammen passt; die des letzten bleiben
fn begrenze(l: &mut Vec<Weak<Volumen>>, v: &Arc<Volumen>, hoechstens: usize) {
    l.retain(|x| x.strong_count() > 0 && !std::ptr::eq(x.as_ptr(), Arc::as_ptr(v)));
    l.push(Arc::downgrade(v));
    let alle: Vec<_> = l.iter().filter_map(Weak::upgrade).collect();
    let belegt = |v: &Arc<Volumen>| v.fassungen.lock().unwrap_or_else(|e| e.into_inner()).len() * size_of_val(&v.werte[..]);
    let mut summe: usize = alle.iter().map(belegt).sum();
    for x in &alle[..alle.len() - 1] {
        while summe > hoechstens && belegt(x) > 0 {
            x.fassungen.lock().unwrap_or_else(|e| e.into_inner()).remove(0);
            summe -= size_of_val(&x.werte[..]);
        }
    }
}

fn verwahrt(v: &Volumen, f: Fassung) -> Option<Arc<Volumen>> {
    let mut l = v.fassungen.lock().unwrap_or_else(|e| e.into_inner());
    let x = l.iter().position(|e| e.0 == f).map(|i| l.remove(i))?;
    l.push(x.clone());
    Some(x.1)
}

fn verwahre(v: &Volumen, f: Fassung, neu: Arc<Volumen>, hoechstens: usize) {
    let mut l = v.fassungen.lock().unwrap_or_else(|e| e.into_inner());
    // Die genaue Fassung ersetzt ihre Vorschau
    l.retain(|e| e.0 != f && (f.vorschau || e.0 != Fassung { vorschau: true, ..f }));
    l.push((f, neu));
    let je = size_of_val(&v.werte[..]);
    while l.len() > 1 && l.len() * je > hoechstens {
        l.remove(0);
    }
}

#[derive(Default)]
struct Lauf {
    abbruch: Arc<AtomicBool>,
    fertig: Arc<AtomicUsize>,
    hoerer: RefCell<Vec<async_channel::Sender<Option<Arc<Volumen>>>>>,
    wartende: Cell<usize>,
}

/// Laufende Rechnung
struct Eintrag {
    original: Weak<Volumen>,
    fassung: Fassung,
    lauf: Rc<Lauf>,
}

thread_local! {
    static LAEUFE: RefCell<Vec<Eintrag>> = const { RefCell::new(Vec::new()) };
    /// Volumen mit verwahrten Fassungen, das zuletzt gerechnete am Ende
    static VERWAHRER: RefCell<Vec<Weak<Volumen>>> = const { RefCell::new(Vec::new()) };
}

/// Bricht die Rechnung ab, wenn niemand mehr wartet
struct Warten(Rc<Lauf>);

impl Drop for Warten {
    fn drop(&mut self) {
        self.0.wartende.set(self.0.wartende.get() - 1);
        if self.0.wartende.get() == 0 {
            self.0.abbruch.store(true, Ordering::Relaxed);
        }
    }
}

pub fn geht(v: &Volumen) -> Result<(), &'static str> {
    match &v.suv {
        Some(suv) => petrauschen::geeignet(suv, v.masse, v.gitter.schritt),
        None => geeignet(&v.einheit, v.masse),
    }
}

/// Fertige Schichten in Prozent, solange gerechnet wird
pub fn fortschritt(v: &Arc<Volumen>, f: Fassung) -> Option<usize> {
    LAEUFE.with_borrow(|l| {
        l.iter().find(|e| e.fassung == f && std::ptr::eq(e.original.as_ptr(), Arc::as_ptr(v))).map(|e| e.lauf.fertig.load(Ordering::Relaxed) * 100 / v.masse[2].max(1))
    })
}

/// Die Vorschau zu dieser Fassung, wenn sich das Warten auf die genaue sonst hinzöge: Nur das genaue Glätten dauert
pub fn vorschau(v: &Volumen, f: Fassung) -> Option<Fassung> {
    let schnell = f.glatt.is_none() || verwahrt(v, f).is_some() || verwahrt(v, Fassung { scharf: false, ..f }).is_some();
    (!schnell && geht(v).is_ok()).then_some(Fassung { vorschau: true, ..f })
}

/// Diese Fassung des Volumens; None, wenn sie nicht zustande kam
pub async fn hole(v: Arc<Volumen>, f: Fassung) -> Option<Arc<Volumen>> {
    if f.original() {
        return Some(v);
    }
    geht(&v).ok()?;
    if let Some(da) = verwahrt(&v, f) {
        return Some(da);
    }
    let (lauf, neu) = LAEUFE.with_borrow_mut(|l| {
        l.retain(|e| e.original.strong_count() > 0 && !e.lauf.abbruch.load(Ordering::Relaxed));
        match l.iter().find(|e| e.fassung == f && std::ptr::eq(e.original.as_ptr(), Arc::as_ptr(&v))) {
            Some(e) => (e.lauf.clone(), false),
            None => {
                let x = Rc::new(Lauf::default());
                l.push(Eintrag { original: Arc::downgrade(&v), fassung: f, lauf: x.clone() });
                (x, true)
            }
        }
    });
    let (s, r) = async_channel::bounded(1);
    lauf.hoerer.borrow_mut().push(s);
    lauf.wartende.set(lauf.wartende.get() + 1);
    let _warten = Warten(lauf.clone());
    if neu {
        glib::spawn_future_local(rechne(lauf, v, f));
    }
    r.recv().await.ok().flatten()
}

async fn rechne(lauf: Rc<Lauf>, v: Arc<Volumen>, f: Fassung) {
    let (ab, fertig) = (lauf.abbruch.clone(), lauf.fertig.clone());
    let w = v.clone();
    let r = gio::spawn_blocking(move || rechne_fassung(&w, f, &ab, |n| fertig.store(n, Ordering::Relaxed))).await.ok().flatten();
    VERWAHRER.with_borrow_mut(|l| begrenze(l, &v, INSGESAMT));
    drop(v);
    LAEUFE.with_borrow_mut(|l| l.retain(|e| !Rc::ptr_eq(&e.lauf, &lauf)));
    for h in lauf.hoerer.take() {
        let _ = h.try_send(r.clone());
    }
}

/// Gerechnet wird in SUV, weil jede Schicht ihren eigenen Faktor haben kann; das Ergebnis steht wieder in der Einheit der Datei
fn glaette_pet(v: &Volumen, f: Fassung, s: Staerke, ab: &AtomicBool, stand: impl Fn(usize) + Sync) -> Option<Vec<f32>> {
    let faktoren = v.suv.as_ref()?.as_ref().ok()?;
    let je = v.masse[0] * v.masse[1];
    let mal = |mut werte: Vec<f32>, um: fn(f64) -> f64| {
        werte.chunks_mut(je).zip(faktoren).for_each(|(w, f)| w.iter_mut().for_each(|w| *w = (*w as f64 * um(*f)) as f32));
        werte
    };
    let suv = mal(v.werte.clone(), |f| f);
    let art = match s {
        Staerke::Leicht => petrauschen::Art::LEICHT,
        Staerke::Stark => petrauschen::Art::STARK,
    };
    let neu = if f.vorschau { petrauschen::vorschau(v.masse, v.gitter.schritt, &suv, art, ab)? } else { petrauschen::verbessere(v.masse, v.gitter.schritt, &suv, art, ab, stand)? };
    Some(mal(neu, |f| 1.0 / f))
}

/// Geglättet wird nur, wenn gewünscht: Das dauert, das Anheben der Kanten allein kaum
fn rechne_fassung(v: &Volumen, f: Fassung, ab: &AtomicBool, stand: impl Fn(usize) + Sync) -> Option<Arc<Volumen>> {
    let nur_glatt = Fassung { scharf: false, ..f };
    let glatt = match f.glatt {
        None => None,
        Some(s) => Some(match verwahrt(v, nur_glatt) {
            Some(g) => g,
            None => {
                let werte = if ist_pet(v) { glaette_pet(v, f, s, ab, &stand)? } else if f.vorschau { glaette_schnell(v.masse, &v.werte, s, ab)? } else { verbessere(v.masse, v.gitter.schritt, &v.werte, s, ab, |n, _| stand(n))? };
                let g = Arc::new(v.mit_werten(werte));
                verwahre(v, nur_glatt, g.clone(), HOECHSTENS);
                g
            }
        }),
    };
    if !f.scharf {
        return glatt;
    }
    let vorher = glatt.as_ref().map_or(&v.werte, |g| &g.werte);
    let neu = Arc::new(v.mit_werten(schaerfe(v.masse, v.gitter.schritt, &v.werte, vorher, ab)?));
    verwahre(v, f, neu.clone(), HOECHSTENS);
    Some(neu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jede_fassung_hat_ihre_nummer_und_kennzeichnung() {
        let alle: Vec<Fassung> = [None, Some(Staerke::Leicht), Some(Staerke::Stark)].into_iter().flat_map(|glatt| [false, true].map(|scharf| Fassung { glatt, scharf, vorschau: false })).flat_map(|f| if f.glatt.is_some() { vec![f, Fassung { vorschau: true, ..f }] } else { vec![f] }).collect();
        let nummern: std::collections::HashSet<u8> = alle.iter().map(|f| f.nummer()).collect();
        assert_eq!(nummern.len(), 10);
        for f in alle {
            assert_eq!(f.original(), f.nummer() == 0);
            assert_eq!(Fassung::aus_nummer(f.nummer()), f);
            assert_eq!(f.original(), f.name().is_empty());
        }
    }

    /// Zwei Betten mit verschiedenen Faktoren, überall SUV 2: Die Bettgrenze darf nicht verschmieren
    #[test]
    fn pet_rechnet_in_suv_und_nur_auf_wunsch() {
        use crate::volumen::Gitter;
        let achsen = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let faktor = |z: usize| if z < 6 { 0.001 } else { 0.004 };
        let mut v = Volumen {
            masse: [24, 24, 12],
            werte: (0..24 * 24 * 12).map(|i| (2.0 / faktor(i / 576)) as f32).collect(),
            einheit: "Bq/ml".into(),
            gitter: Gitter { ort: [0.0; 3], achsen, schritt: [4.0, 4.0, 3.0] },
            bezug: "1".into(),
            bilder: (0..12).collect(),
            suv: Some(Ok((0..12).map(faktor).collect())),
            hinweise: Vec::new(),
            tier: false,
            koerper: None,
            fassungen: Default::default(),
        };
        let kanten = Fassung { scharf: true, ..Fassung::default() };
        assert!(Wunsch { ct: kanten, pet: None }.fuer(&v).original());
        let f = Wunsch { ct: kanten, pet: Some(Staerke::Stark) }.fuer(&v);
        assert_eq!(f, Fassung { glatt: Some(Staerke::Stark), scharf: false, vorschau: false });
        assert!(geht(&v).is_ok());
        for f in [vorschau(&v, f).expect("dauert"), f] {
            let g = rechne_fassung(&v, f, &AtomicBool::new(false), |_| ()).unwrap();
            assert!(g.werte.iter().enumerate().all(|(i, w)| (*w as f64 * faktor(i / 576) - 2.0).abs() < 1e-4), "{f:?}");
            assert_eq!(g.suv, v.suv);
        }
        v.suv = Some(Err("Gewicht fehlt".into()));
        assert!(geht(&v).is_err());
        v.suv = None;
        assert!(Wunsch { ct: kanten, pet: Some(Staerke::Stark) }.fuer(&v).original());
        v.einheit = "HU".into();
        assert_eq!(Wunsch { ct: kanten, pet: Some(Staerke::Stark) }.fuer(&v), kanten);
    }

    #[test]
    fn fertige_fassungen_bleiben_beim_original() {
        use crate::volumen::Gitter;
        let achsen = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let werte: Vec<f32> = (0..32 * 32 * 5).map(|i| if i % 32 < 16 { 40.0 } else { 700.0 } + (i * 7919 % 41) as f32 - 20.0).collect();
        let v = Volumen {
            masse: [32, 32, 5],
            werte,
            einheit: "HU".into(),
            gitter: Gitter { ort: [0.0; 3], achsen, schritt: [1.0, 1.0, 5.0] },
            bezug: "1".into(),
            bilder: (0..5).collect(),
            suv: None,
            hinweise: Vec::new(),
            tier: false,
            koerper: None,
            fassungen: Default::default(),
        };
        let (nie, leicht) = (AtomicBool::new(false), Some(Staerke::Leicht));
        let glatt_laeufe = AtomicUsize::new(0);
        let hole = |glatt, scharf| rechne_fassung(&v, Fassung { glatt, scharf, vorschau: false }, &nie, |n| {
            glatt_laeufe.fetch_max(n, Ordering::Relaxed);
        }).unwrap();
        // Nur Kanten: vom Original, ohne zu glätten
        let k = hole(None, true);
        assert_eq!(k.werte, schaerfe(v.masse, v.gitter.schritt, &v.werte, &v.werte, &nie).unwrap());
        assert_eq!(glatt_laeufe.load(Ordering::Relaxed), 0);
        // Vorschau nur, solange das genaue Glätten noch aussteht; danach ist sie weg
        let beides = Fassung { glatt: leicht, scharf: true, vorschau: false };
        let grob = vorschau(&v, beides).expect("dauert");
        assert!(vorschau(&v, Fassung { glatt: None, ..beides }).is_none());
        assert!(rechne_fassung(&v, grob, &nie, |_| ()).is_some() && verwahrt(&v, grob).is_some());
        // Beides: Die geglättete Zwischenstufe steht danach auch allein bereit
        let b = hole(leicht, true);
        let g = verwahrt(&v, Fassung { glatt: leicht, scharf: false, vorschau: false }).expect("Zwischenstufe da");
        assert_eq!(b.werte, schaerfe(v.masse, v.gitter.schritt, &v.werte, &g.werte, &nie).unwrap());
        assert!(Arc::ptr_eq(&b, &verwahrt(&v, Fassung { glatt: leicht, scharf: true, vorschau: false }).unwrap()) && v.fassungen.lock().unwrap().len() == 3);
        assert!(vorschau(&v, beides).is_none() && verwahrt(&v, grob).is_none());
        // Wird es zu viel, geht die am längsten nicht gebrauchte; die neue bleibt immer
        verwahrt(&v, Fassung { glatt: None, scharf: true, vorschau: false }).unwrap();
        let je = size_of_val(&v.werte[..]);
        verwahre(&v, Fassung { glatt: Some(Staerke::Stark), scharf: false, vorschau: false }, g.clone(), 2 * je);
        let da = |glatt, scharf| verwahrt(&v, Fassung { glatt, scharf, vorschau: false }).is_some();
        assert!(da(None, true) && da(Some(Staerke::Stark), false) && !da(leicht, true) && !da(leicht, false));
        verwahre(&v, Fassung { glatt: leicht, scharf: false, vorschau: false }, g.clone(), 0);
        assert!(da(leicht, false) && !da(None, true));
        // Mehrere Volumen: Zuerst geht, was zum älteren gehört, nie die Fassung des letzten
        let (a, b) = (Arc::new(v.mit_werten(v.werte.clone())), Arc::new(v.mit_werten(v.werte.clone())));
        let f = |glatt| Fassung { glatt, scharf: true, vorschau: false };
        verwahre(&a, f(None), g.clone(), HOECHSTENS);
        verwahre(&a, f(leicht), g.clone(), HOECHSTENS);
        verwahre(&b, f(None), g, HOECHSTENS);
        let mut l = Vec::new();
        begrenze(&mut l, &a, 2 * je);
        begrenze(&mut l, &b, 2 * je);
        assert!(verwahrt(&a, f(None)).is_none() && verwahrt(&a, f(leicht)).is_some() && verwahrt(&b, f(None)).is_some());
        begrenze(&mut l, &b, 0);
        assert!(verwahrt(&a, f(leicht)).is_none() && verwahrt(&b, f(None)).is_some());
    }
}
