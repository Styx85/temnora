// Unter Windows kein zusätzliches Konsolenfenster öffnen
#![cfg_attr(windows, windows_subsystem = "windows")]

use adw::prelude::*;
use gtk::{gio, glib};
use temnora::hauptfenster::{APP_ID, Hauptfenster};
use temnora::zwischenspeicher;

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    app.connect_activate(|app| match app.active_window() {
        Some(f) => f.present(),
        None => Hauptfenster::neu(app).fenster().present(),
    });
    app.connect_open(|app, dateien, _| {
        let h = Hauptfenster::neu(app);
        h.fenster().present();
        h.lade(dateien.iter().filter_map(|f| f.path()).collect());
    });
    // Reste eines Absturzes enthalten Patientendaten: bei jedem Start entfernen, nicht erst beim nächsten PACS-Zugriff
    std::thread::spawn(|| zwischenspeicher::raeume_auf(&temnora::pacs::wurzel()));
    let ende = app.run();
    zwischenspeicher::beende();
    ende
}
