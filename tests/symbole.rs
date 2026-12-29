//! Alle Symbole müssen eingebettet sein: Unter Windows und macOS gibt es kein Adwaita-Symbolthema.
use gtk::gio;

#[test]
fn alle_symbole_sind_eingebettet() {
    gio::resources_register_include!("tomela.gresource").unwrap();
    let mut anzahl = 0;
    for quelle in [include_str!("../src/hauptfenster.rs"), include_str!("../src/ansicht.rs"), include_str!("../src/pacs.rs")] {
        for name in quelle.split('"').filter(|t| t.ends_with("-symbolic") && !t.contains(char::is_whitespace)) {
            let pfad = format!("/io/github/Styx85/Tomela/icons/scalable/actions/{name}.svg");
            assert!(gio::resources_get_info(&pfad, gio::ResourceLookupFlags::NONE).is_ok(), "{name} fehlt");
            anzahl += 1;
        }
    }
    assert!(anzahl >= 10, "nur {anzahl} Symbole gefunden");
}
