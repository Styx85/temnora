//! Verbesserte Fassungen eines CT für die Anzeige: je Volumen und Wahl nur einmal gerechnet, im Hintergrund.
//! Nur im Oberflächenfaden rufen. Messwerte kommen immer vom Original.
use crate::verbesserung::{Staerke, geeignet, schaerfe, verbessere};
use crate::volumen::Volumen;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fassung {
    pub glatt: Option<Staerke>,
    pub scharf: bool,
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
        glatt + if self.scharf { 3 } else { 0 }
    }

    pub fn aus_nummer(n: u8) -> Self {
        let glatt = [None, Some(Staerke::Leicht), Some(Staerke::Stark)][n as usize % 3];
        Fassung { glatt, scharf: n >= 3 }
    }

    /// Kennzeichnung im Bild. Vor dem Schärfen wird immer mindestens leicht geglättet.
    pub fn name(self) -> String {
        let glatt = match (self.glatt, self.scharf) {
            (Some(Staerke::Stark), _) => Some("stark rauschgemindert"),
            (Some(Staerke::Leicht), _) | (None, true) => Some("rauschgemindert"),
            _ => None,
        };
        glatt.into_iter().chain(self.scharf.then_some("Kanten angehoben")).collect::<Vec<_>>().join(", ")
    }
}

#[derive(Default)]
struct Lauf {
    abbruch: Arc<AtomicBool>,
    fertig: Arc<AtomicUsize>,
    hoerer: RefCell<Vec<async_channel::Sender<Option<Arc<Volumen>>>>>,
    wartende: Cell<usize>,
}

enum Stand {
    Laeuft(Rc<Lauf>),
    Da(Weak<Volumen>),
}

struct Eintrag {
    original: Weak<Volumen>,
    fassung: Fassung,
    stand: Stand,
}

thread_local! {
    static VORRAT: RefCell<Vec<Eintrag>> = const { RefCell::new(Vec::new()) };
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
    geeignet(&v.einheit, v.masse)
}

/// Fertige Schichten in Prozent, solange gerechnet wird
pub fn fortschritt(v: &Arc<Volumen>, f: Fassung) -> Option<usize> {
    VORRAT.with_borrow(|l| {
        l.iter().find(|e| e.fassung == f && std::ptr::eq(e.original.as_ptr(), Arc::as_ptr(v))).and_then(|e| match &e.stand {
            Stand::Laeuft(l) => Some(l.fertig.load(Ordering::Relaxed) * 100 / v.masse[2].max(1)),
            Stand::Da(_) => None,
        })
    })
}

/// Diese Fassung des Volumens; None, wenn sie nicht zustande kam
pub async fn hole(v: Arc<Volumen>, f: Fassung) -> Option<Arc<Volumen>> {
    if f.original() {
        return Some(v);
    }
    geht(&v).ok()?;
    let (lauf, neu) = VORRAT.with_borrow_mut(|l| {
        l.retain(|e| {
            e.original.strong_count() > 0
                && match &e.stand {
                    Stand::Da(w) => w.strong_count() > 0,
                    Stand::Laeuft(l) => !l.abbruch.load(Ordering::Relaxed),
                }
        });
        match l.iter().find(|e| e.fassung == f && std::ptr::eq(e.original.as_ptr(), Arc::as_ptr(&v))).map(|e| &e.stand) {
            Some(Stand::Da(w)) => (Err(w.upgrade()), false),
            Some(Stand::Laeuft(x)) => (Ok(x.clone()), false),
            None => {
                let x = Rc::new(Lauf::default());
                l.push(Eintrag { original: Arc::downgrade(&v), fassung: f, stand: Stand::Laeuft(x.clone()) });
                (Ok(x), true)
            }
        }
    });
    let lauf = match lauf {
        Ok(l) => l,
        Err(da) => return da,
    };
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
    let r = gio::spawn_blocking(move || {
        let glatt = verbessere(v.masse, v.gitter.schritt, &v.werte, f.glatt.unwrap_or(Staerke::Leicht), &ab, |n, _| fertig.store(n, Ordering::Relaxed))?;
        let werte = if f.scharf { schaerfe(v.masse, v.gitter.schritt, &v.werte, &glatt, &ab)? } else { glatt };
        Some(Arc::new(v.mit_werten(werte)))
    })
    .await
    .ok()
    .flatten();
    VORRAT.with_borrow_mut(|l| {
        let Some(i) = l.iter().position(|e| matches!(&e.stand, Stand::Laeuft(x) if Rc::ptr_eq(x, &lauf))) else { return };
        match &r {
            Some(v) => l[i].stand = Stand::Da(Arc::downgrade(v)),
            None => drop(l.remove(i)),
        }
    });
    for h in lauf.hoerer.take() {
        let _ = h.try_send(r.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jede_fassung_hat_ihre_nummer_und_kennzeichnung() {
        let alle: Vec<Fassung> = [None, Some(Staerke::Leicht), Some(Staerke::Stark)].into_iter().flat_map(|glatt| [false, true].map(|scharf| Fassung { glatt, scharf })).collect();
        let nummern: std::collections::HashSet<u8> = alle.iter().map(|f| f.nummer()).collect();
        assert_eq!(nummern.len(), 6);
        for f in alle {
            assert_eq!(f.original(), f.nummer() == 0);
            assert_eq!(Fassung::aus_nummer(f.nummer()), f);
            assert_eq!(f.original(), f.name().is_empty());
        }
    }
}
