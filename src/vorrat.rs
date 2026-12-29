//! Volumen der ganzen Anwendung: Jede Serie liegt höchstens einmal im Speicher, egal wie viele Felder und Fenster sie
//! zeigen. Der Vorrat hält selbst nichts fest: Braucht niemand mehr ein Volumen, ist es weg.
use crate::eigene::Eigene;
use crate::modell::Serie;
use crate::volumen::Volumen;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

pub type Ergebnis = Result<Arc<Volumen>, String>;

/// Ein laufendes Laden und wer darauf wartet
#[derive(Default)]
struct Lauf {
    abbruch: Arc<AtomicBool>,
    wartende: Cell<usize>,
    fertig: RefCell<Vec<async_channel::Sender<Ergebnis>>>,
}

enum Stand {
    Laeuft(Rc<Lauf>),
    Da(Weak<Volumen>),
}

struct Eintrag {
    serien: Weak<Vec<Serie>>,
    nummer: usize,
    /// Andere Angaben ergeben andere SUV-Faktoren
    eigene: Eigene,
    stand: Stand,
}

thread_local! {
    static VORRAT: RefCell<Vec<Eintrag>> = const { RefCell::new(Vec::new()) };
}

/// Wartet der Letzte nicht mehr, endet auch das Laden
struct Warten(Rc<Lauf>);

impl Drop for Warten {
    fn drop(&mut self) {
        self.0.wartende.set(self.0.wartende.get() - 1);
        if self.0.wartende.get() == 0 {
            self.0.abbruch.store(true, Ordering::Relaxed);
        }
    }
}

fn brauchbar(s: &Stand) -> bool {
    match s {
        Stand::Laeuft(l) => !l.abbruch.load(Ordering::Relaxed),
        Stand::Da(v) => v.strong_count() > 0,
    }
}

/// Vergisst, was niemand mehr braucht, auch die eigenen Angaben zur Injektion
pub fn raeume() {
    VORRAT.with_borrow_mut(|v| v.retain(|e| brauchbar(&e.stand)));
}

/// Volumen einer Serie mit diesen eigenen Angaben; lädt nur, wenn es noch nicht da ist. Nur im Oberflächenfaden rufen.
/// Wird das Warten abgebrochen und wartet sonst niemand, endet das Laden.
pub async fn hole(serien: &Arc<Vec<Serie>>, nummer: usize, eigene: Eigene) -> Ergebnis {
    raeume();
    let (lauf, neu) = {
        let quelle = Arc::downgrade(serien);
        let vorhanden = VORRAT.with_borrow_mut(|v| {
            v.iter()
                .find(|e| e.serien.ptr_eq(&quelle) && e.nummer == nummer && e.eigene == eigene)
                .map(|e| match &e.stand {
                    Stand::Laeuft(l) => Err(l.clone()),
                    Stand::Da(v) => Ok(v.upgrade()),
                })
        });
        match vorhanden {
            Some(Ok(Some(v))) => return Ok(v),
            Some(Err(l)) => (l, false),
            _ => {
                let l = Rc::new(Lauf::default());
                VORRAT.with_borrow_mut(|v| v.push(Eintrag { serien: quelle, nummer, eigene, stand: Stand::Laeuft(l.clone()) }));
                (l, true)
            }
        }
    };
    let (s, r) = async_channel::bounded(1);
    lauf.fertig.borrow_mut().push(s);
    lauf.wartende.set(lauf.wartende.get() + 1);
    let _warten = Warten(lauf.clone());
    if neu {
        let mut serie = serien.get(nummer).cloned().ok_or("Serie fehlt")?;
        serie.eigene = eigene;
        glib::spawn_future_local(lade(lauf, serie));
    }
    r.recv().await.unwrap_or_else(|_| Err("Laden abgebrochen".into()))
}

async fn lade(lauf: Rc<Lauf>, serie: Serie) {
    let abbruch = lauf.abbruch.clone();
    let r = gio::spawn_blocking(move || Volumen::lade(&serie, &abbruch, |_, _| {})).await;
    let r: Ergebnis = match r {
        Ok(Ok(v)) => Ok(Arc::new(v)),
        Ok(Err(e)) => Err(format!("{e:#}")),
        Err(_) => Err("Bilddaten beschädigt".into()),
    };
    // Fehler nicht aufheben: Beim nächsten Mal kann die Datei wieder lesbar sein
    VORRAT.with_borrow_mut(|v| {
        let Some(i) = v.iter().position(|e| matches!(&e.stand, Stand::Laeuft(l) if Rc::ptr_eq(l, &lauf))) else { return };
        match &r {
            Ok(w) => v[i].stand = Stand::Da(Arc::downgrade(w)),
            Err(_) => drop(v.remove(i)),
        }
    });
    for s in lauf.fertig.take() {
        let _ = s.try_send(r.clone());
    }
}
