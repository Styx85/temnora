//! `bildschirmfoto ORDNER ZIEL.png [Serie] [Breite]` – Fenster ohne Bedienung als Bild sichern.
use adw::prelude::*;
use gtk::{gio, glib};
use temnora::hauptfenster::Hauptfenster;
use std::time::Duration;

fn main() -> glib::ExitCode {
    let a: Vec<String> = std::env::args().collect();
    let app = adw::Application::builder().application_id("io.github.Styx85.TemnoraTest").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(move |app| {
        let h = Hauptfenster::neu(app);
        let f = h.fenster().clone();
        let breite = a.get(4).and_then(|x| x.parse().ok()).unwrap_or(1200);
        f.set_default_size(breite, 800);
        f.present();
        if a[1] != "-" {
            h.lade(vec![a[1].clone().into()]);
        }
        let (a, app) = (a.clone(), app.clone());
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_secs(3)).await;
            if let Some(n) = a.get(3).and_then(|x| x.parse().ok()) {
                h.ansicht().zeige_serie(n);
                glib::timeout_future(Duration::from_secs(1)).await;
            }
            h.ansicht().fuege_messung_hinzu(temnora::messen::Messung { form: temnora::messen::Form::Strecke, punkte: vec![(320.0, 215.0), (356.0, 245.0)] });
            glib::timeout_future(Duration::from_millis(500)).await;
            let p = gtk::WidgetPaintable::new(Some(&f));
            let (w, ho) = (f.width() as f64, f.height() as f64);
            let s = gtk::Snapshot::new();
            p.snapshot(&s, w, ho);
            if let (Some(n), Some(r)) = (s.to_node(), f.renderer()) {
                r.render_texture(n, None).save_to_png(&a[2]).expect("PNG schreiben");
            }
            app.quit();
        });
    });
    app.run_with_args::<&str>(&[])
}
