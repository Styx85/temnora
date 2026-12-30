//! Jede Serie liegt nur einmal im Speicher, und nichts bleibt unnötig liegen.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use temnora::eigene::Eigene;
use temnora::modell::{Serie, lies_pfade};
use temnora::testdaten::Raster;
use temnora::vorrat::hole;

fn serien(name: &str) -> Arc<Vec<Serie>> {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("vorrat-{name}"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    let r = Raster {
        serie: 1,
        modalitaet: "CT",
        masse: [32, 32, 20],
        ort: [0.0; 3],
        achsen: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        schritt: [2.0, 2.0, 3.0],
    };
    r.schreibe(&p, |_| 1.0, |p| p[2], |_, _| {}).unwrap();
    Arc::new(lies_pfade(&[p], &AtomicBool::new(false), |_, _| {}).0)
}

/// Alles in einem Test: Der Vorrat gehört zu einem Faden mit eigener Ereignisschleife
#[test]
fn nur_einmal_im_speicher() {
    let k = gtk::glib::MainContext::default();
    let s = serien("a");
    k.block_on(async {
        // Zwei Felder fragen, während noch geladen wird: beide bekommen dasselbe
        let t = s.clone();
        let zweiter = gtk::glib::spawn_future_local(async move { hole(&t, 0, Eigene::default()).await });
        let a = hole(&s, 0, Eigene::default()).await.unwrap();
        let b = zweiter.await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(Arc::ptr_eq(&a, &hole(&s, 0, Eigene::default()).await.unwrap()));

        // Andere Angaben und andere Serienlisten sind nie dasselbe Volumen
        let anders = Eigene { gewicht: Some(70.0), ..Default::default() };
        assert!(!Arc::ptr_eq(&a, &hole(&s, 0, anders).await.unwrap()));
        assert!(!Arc::ptr_eq(&a, &hole(&serien("b"), 0, Eigene::default()).await.unwrap()));

        // Niemand braucht es mehr: weg
        let schwach = Arc::downgrade(&a);
        drop((a, b));
        assert!(schwach.upgrade().is_none());

        // Einer von zweien gibt auf: Der andere bekommt sein Volumen trotzdem
        let t = s.clone();
        let erster = gtk::glib::spawn_future_local(async move { hole(&t, 0, Eigene::default()).await.is_ok() });
        let t = s.clone();
        let bleibt = gtk::glib::spawn_future_local(async move { hole(&t, 0, Eigene::default()).await.is_ok() });
        gtk::glib::timeout_future(std::time::Duration::from_millis(1)).await;
        erster.abort();
        assert!(bleibt.await.unwrap());

        // Alle geben auf, dann fragt wieder jemand: neu laden statt einen Abbruch melden
        let t = s.clone();
        let weg = gtk::glib::spawn_future_local(async move { hole(&t, 0, Eigene::default()).await.is_ok() });
        gtk::glib::timeout_future(std::time::Duration::from_millis(1)).await;
        weg.abort();
        assert!(hole(&s, 0, Eigene::default()).await.is_ok());
        assert!(hole(&s, 7, Eigene::default()).await.is_err());
        assert!(hole(&s, 7, Eigene::default()).await.is_err());
    });
}
