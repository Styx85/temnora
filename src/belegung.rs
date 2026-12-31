//! Belegung von Tasten und Maus und die Standardfenster darauf. Hier stehen alle Vorgaben; gespeichert wird nur, was der
//! Nutzer geändert hat. Gilt für das ganze Programm und nur im Oberflächenfaden.
use crate::anordnung;
use crate::bild::{CT_FENSTER, Fenster};
use crate::farbe::Farbe;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

/// So viele Schichten springt „zum Anfang“ und „zum Ende“; jede Ansicht hält an ihrem Rand
pub const GANZ: i64 = 1_000_000;

/// Was sich auf eine Taste legen lässt. Die Kennung ist der Name der Aktion ohne „win.“; `blatt::` gilt nur auf der Bildfläche.
#[derive(Debug, Clone, PartialEq)]
pub struct Befehl {
    pub id: String,
    pub bereich: &'static str,
    pub name: String,
    pub vorgabe: Vec<String>,
}

/// Was das Ziehen mit gehaltener Maustaste tut
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zug {
    Werkzeug,
    Fenstern,
    Grundbild,
    Blaettern,
    Verschieben,
    Zoomen,
    Messen,
    Kugel,
    Nichts,
}

impl Zug {
    pub const ALLE: [(&'static str, &'static str, Zug); 9] = [
        ("werkzeug", "Gewähltes Werkzeug", Zug::Werkzeug),
        ("fenstern", "Fenstern", Zug::Fenstern),
        ("grundbild", "CT der Fusion fenstern, MIP drehen", Zug::Grundbild),
        ("blaettern", "Blättern, MIP drehen", Zug::Blaettern),
        ("verschieben", "Verschieben", Zug::Verschieben),
        ("zoomen", "Zoomen", Zug::Zoomen),
        ("messen", "Strecke messen (Einzelbild)", Zug::Messen),
        ("kugel", "Messkugel (Einzelbild)", Zug::Kugel),
        ("nichts", "Nichts", Zug::Nichts),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rad {
    Blaettern,
    Zehner,
    Zoomen,
    Breite,
    Mitte,
    Nichts,
}

impl Rad {
    pub const ALLE: [(&'static str, &'static str, Rad); 6] = [
        ("blaettern", "Blättern", Rad::Blaettern),
        ("zehner", "Blättern in Zehnerschritten", Rad::Zehner),
        ("zoomen", "Zoomen", Rad::Zoomen),
        ("breite", "Fensterbreite, beim PET die obere Grenze", Rad::Breite),
        ("mitte", "Fenstermitte", Rad::Mitte),
        ("nichts", "Nichts", Rad::Nichts),
    ];
}

/// Maustasten mit GDK-Nummer; Zurück und Vor sitzen seitlich
pub const MAUSTASTEN: [(&str, &str, u32); 5] = [("links", "Linke Taste", 1), ("mitte", "Mittlere Taste", 2), ("rechts", "Rechte Taste", 3), ("zurueck", "Seitentaste zurück", 8), ("vor", "Seitentaste vor", 9)];
/// Dazu gehaltene Tasten
pub const DAZU: [(&str, &str); 5] = [("", "Ohne weitere Taste"), ("+strg", "Mit Strg"), ("+umschalt", "Mit Umschalt"), ("+strg+umschalt", "Mit Strg und Umschalt"), ("+alt", "Mit Alt")];
/// Klicks, denen sich ein Befehl geben lässt; der einfache Linksklick bleibt für Punkt und Beschriftungen
pub const KLICKS: [(&str, &str); 5] = [("doppelt", "Doppelklick links"), ("mitte", "Klick mit der mittleren Taste"), ("rechts", "Klick mit der rechten Taste"), ("zurueck", "Seitentaste zurück"), ("vor", "Seitentaste vor")];

const DOPPELT: &str = "feld-allein";

fn ziehen_vorgabe(k: &str) -> Zug {
    match k {
        "links" => Zug::Werkzeug,
        "links+strg" | "mitte" => Zug::Blaettern,
        "links+umschalt" => Zug::Grundbild,
        "mitte+strg" => Zug::Verschieben,
        "rechts" => Zug::Zoomen,
        _ => Zug::Nichts,
    }
}

fn rad_vorgabe(k: &str) -> Rad {
    match k {
        "" => Rad::Blaettern,
        "+strg" => Rad::Zoomen,
        "+umschalt" => Rad::Zehner,
        _ => Rad::Nichts,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CtFenster {
    pub id: String,
    pub name: String,
    pub fenster: Fenster,
}

/// Standardfenster auf einer Taste: eins für das CT, eins für das PET
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Platz {
    pub ct: Option<String>,
    pub pet: Option<Fenster>,
}

/// Plätze mit ihrer üblichen Taste
pub const PLAETZE: [(&str, &str); 17] = [
    ("vorgabe-1", "1"), ("vorgabe-2", "2"), ("vorgabe-3", "3"), ("vorgabe-4", "4"), ("vorgabe-5", "5"), ("vorgabe-6", "6"), ("vorgabe-7", "7"), ("vorgabe-8", "8"), ("vorgabe-9", "9"),
    ("schnell-1", "F5"), ("schnell-2", "F6"), ("schnell-3", "F7"), ("schnell-4", "F8"),
    ("weitere-1", ""), ("weitere-2", ""), ("weitere-3", ""), ("weitere-4", ""),
];

fn plaetze_vorgabe() -> BTreeMap<String, Platz> {
    let ziffern = [Some(5.0), Some(7.0), Some(10.0), Some(15.0), Some(20.0), None, None];
    let f = [("weichteil", 3.0), ("lunge", 5.0), ("knochen", 10.0), ("leber", 15.0)];
    PLAETZE
        .iter()
        .enumerate()
        .map(|(i, (id, _))| {
            let platz = match i {
                0..=6 => Platz { ct: Some(CT_FENSTER[i].0.into()), pet: ziffern[i].map(Fenster::bis) },
                9..=12 => Platz { ct: Some(f[i - 9].0.into()), pet: Some(Fenster::bis(f[i - 9].1)) },
                _ => Platz::default(),
            };
            (id.to_string(), platz)
        })
        .collect()
}

/// Womit eine Aufnahme beginnt
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    pub pet: Fenster,
    pub farbe_pet: Farbe,
    pub farbe_spect: Farbe,
    /// Zuletzt gewählte Farbe einer Herzaufnahme; None: noch keine gewählt, dann wie PET oder SPECT
    pub farbe_herz: Option<Farbe>,
    pub farbe_fusion: Farbe,
    pub deckkraft: f64,
    /// Schichtdicke der MPR beim CT in mm
    pub mpr_dicke: f64,
    /// Bilder je Sekunde beim Abspielen einer Serie, eins aus `FILM`
    pub film: f64,
}

pub const FILM: [f64; 9] = [1.0, 2.0, 5.0, 8.0, 10.0, 15.0, 20.0, 25.0, 30.0];

impl Default for Start {
    fn default() -> Self {
        Start { pet: Fenster::bis(5.0), farbe_pet: Farbe::Grau, farbe_spect: Farbe::Grau, farbe_herz: None, farbe_fusion: Farbe::Glut, deckkraft: 0.5, mpr_dicke: 3.0, film: 10.0 }
    }
}

impl Start {
    pub fn farbe(&self, s: &crate::modell::Serie) -> Farbe {
        match (s.modalitaet.as_str(), self.farbe_herz) {
            (_, Some(f)) if s.herz => f,
            ("PT", _) => self.farbe_pet,
            ("NM", _) => self.farbe_spect,
            _ => Farbe::Grau,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Belegung {
    pub start: Start,
    /// Nur Abweichungen
    tasten: BTreeMap<String, Vec<String>>,
    ziehen: BTreeMap<String, Zug>,
    rad: BTreeMap<String, Rad>,
    klick: BTreeMap<String, String>,
    pub ct: Vec<CtFenster>,
    pub pet: Vec<Fenster>,
    pub plaetze: BTreeMap<String, Platz>,
    /// Eigene Anordnungen
    pub eigene: Vec<anordnung::Eigene>,
    /// Kennung der Anordnung, mit der PET/CT oder CT beginnt; leer: Einzelbild
    pub beginn_petct: String,
    pub beginn_ct: String,
}

impl Default for Belegung {
    fn default() -> Self {
        Belegung {
            start: Start::default(),
            tasten: BTreeMap::new(),
            ziehen: BTreeMap::new(),
            rad: BTreeMap::new(),
            klick: BTreeMap::new(),
            ct: CT_FENSTER.iter().map(|(id, name, mitte, breite)| CtFenster { id: id.to_string(), name: name.to_string(), fenster: Fenster { mitte: *mitte, breite: *breite } }).collect(),
            pet: [2.5, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 15.0, 20.0, 30.0].map(Fenster::bis).to_vec(),
            plaetze: plaetze_vorgabe(),
            eigene: Vec::new(),
            beginn_petct: String::new(),
            beginn_ct: String::new(),
        }
    }
}

impl Belegung {
    /// Mitgelieferte und eigene
    pub fn anordnungen(&self) -> Vec<anordnung::Anordnung> {
        anordnung::vorgaben().into_iter().chain(self.eigene.iter().map(|e| e.anordnung())).collect()
    }

    pub fn loesche_anordnung(&mut self, id: &str) {
        self.eigene.retain(|e| e.id != id);
        let weg = format!("anordnung::{id}");
        self.tasten.remove(&weg);
        self.klick.retain(|_, x| *x != weg);
        for x in [&mut self.beginn_petct, &mut self.beginn_ct] {
            if x == id {
                x.clear();
            }
        }
    }

    pub fn befehle(&self) -> Vec<Befehl> {
        let mut v = Vec::new();
        let mut neu = |bereich: &'static str, id: &str, name: &str, tasten: &[&str]| v.push(Befehl { id: id.into(), bereich, name: name.into(), vorgabe: tasten.iter().map(|t| t.to_string()).collect() });
        let b = "Blättern";
        neu(b, "blatt::1", "Ein Bild weiter", &["Down", "Right", "KP_Down"]);
        neu(b, "blatt::-1", "Ein Bild zurück", &["Up", "Left", "KP_Up"]);
        neu(b, "blatt::10", "Zehn Bilder weiter", &["Page_Down", "space", "KP_Page_Down"]);
        neu(b, "blatt::-10", "Zehn Bilder zurück", &["Page_Up", "BackSpace", "KP_Page_Up"]);
        neu(b, &format!("blatt::{GANZ}"), "Zum letzten Bild", &["End", "KP_End"]);
        neu(b, &format!("blatt::-{GANZ}"), "Zum ersten Bild", &["Home", "KP_Home"]);
        let b = "Werkzeuge der linken Maustaste";
        neu(b, "werkzeug::fenstern", "Fenstern", &["w"]);
        neu(b, "werkzeug::blaettern", "Blättern", &["s"]);
        neu(b, "werkzeug::verschieben", "Verschieben", &["v"]);
        neu(b, "werkzeug::messen", "Strecke messen", &["m"]);
        neu(b, "werkzeug::ellipse", "Ellipse messen", &["o"]);
        neu(b, "werkzeug::rechteck", "Rechteck messen", &["q"]);
        neu(b, "werkzeug::winkel", "Winkel messen", &["<Shift>w"]);
        neu(b, "werkzeug::kugel", "Messkugel", &["k"]);
        let b = "Ansicht";
        neu(b, "einpassen", "Einpassen", &["f"]);
        neu(b, DOPPELT, "Feld allein zeigen und zurück, Einzelbild einpassen", &[]);
        neu(b, "vollbild", "Vollbild", &["F11"]);
        neu(b, "umkehren", "Umkehren", &["i"]);
        neu(b, "drehen::rechts", "Bild nach rechts drehen", &["<Control>r"]);
        neu(b, "drehen::links", "Bild nach links drehen", &["<Control><Shift>r"]);
        neu(b, "drehen::waagerecht", "Bild spiegeln: links und rechts", &["<Control>h"]);
        neu(b, "drehen::senkrecht", "Bild spiegeln: oben und unten", &["<Control><Shift>h"]);
        neu(b, "drehen::zurueck", "Bild wie aufgenommen zeigen", &["<Control>0"]);
        neu(b, "weich", "Weich vergrößern", &["n"]);
        neu(b, "beschriftung", "Beschriftung", &["t"]);
        neu(b, "patient", "Patientendaten im Bild", &["p"]);
        neu(b, "mip-film", "Film: Serie abspielen, MIP drehen", &["x"]);
        neu(b, "film-schneller", "Film schneller", &["period"]);
        neu(b, "film-langsamer", "Film langsamer", &["comma"]);
        neu(b, "leiste", "Serienliste", &["F9"]);
        neu(b, "messungen-loeschen", "Messungen im Bild löschen", &["Delete"]);
        neu(b, "messungen-zurueck", "Gelöschte Messungen zurückholen", &["<Control>z"]);
        let b = "Mehrere Felder";
        for a in self.anordnungen() {
            neu(b, &format!("anordnung::{}", a.id), &a.name, &if a.taste.is_empty() { vec![] } else { vec![a.taste.as_str()] });
        }
        neu(b, "kopplung", "Felder koppeln", &["g"]);
        neu(b, "kopplung-erzwingen", "Auch ohne gemeinsames Bezugssystem koppeln", &[]);
        neu(b, "deckkraft-mehr", "Überlagerung kräftiger", &["plus", "KP_Add"]);
        neu(b, "deckkraft-weniger", "Überlagerung schwächer", &["minus", "KP_Subtract"]);
        for d in [25, 50, 75, 100] {
            neu(b, &format!("deckkraft::{d}"), &format!("Deckkraft {d} %"), &[]);
        }
        let b = "Drei Ebenen (MPR)";
        neu(b, "mpr", "Drei Ebenen", &["r"]);
        neu(b, "mpr-gerade", "Ebenen gerade stellen", &["<Shift>r"]);
        neu(b, "mpr-dicke::vorgabe", "Schichtdicke nach Vorgabe", &[]);
        for mm in crate::hauptfenster::DICKEN {
            neu(b, &format!("mpr-dicke::{mm}"), &if mm == 0 { "Schichtdicke dünn".into() } else { format!("Schichtdicke {mm} mm") }, &[]);
        }
        for (id, name, _) in crate::hauptfenster::ARTEN {
            neu(b, &format!("mpr-art::{id}"), &format!("Dicke Schicht: {name}"), &[]);
        }
        let b = "CT-Bild verbessern";
        neu(b, "ct-glatt::leicht", "Rauschen leicht mindern, noch einmal: Original", &["e"]);
        neu(b, "ct-glatt::stark", "Rauschen stark mindern, noch einmal: Original", &["<Shift>e"]);
        neu(b, "ct-glatt::aus", "Rauschen wie aufgenommen", &[]);
        neu(b, "ct-scharf", "Kanten anheben", &["c"]);
        neu(b, "ct-fein", "Feinere Übergänge zwischen dicken Schichten (drei Ebenen)", &[]);
        let b = "PET-Rauschen mindern";
        neu(b, "pet-glatt::leicht", "Leicht mindern, noch einmal: Original", &["j"]);
        neu(b, "pet-glatt::stark", "Stark mindern, noch einmal: Original", &["<Shift>j"]);
        neu(b, "pet-glatt::aus", "Wie aufgenommen", &[]);
        let b = "Fenster";
        neu(b, "fenster-datei", "Vorgabe der Datei", &["0"]);
        neu(b, "fenster-grenzen", "Fenster von Hand", &["h"]);
        for (i, (id, taste)) in PLAETZE.iter().enumerate() {
            neu(b, id, &format!("Standardfenster {}", i + 1), &if taste.is_empty() { vec![] } else { vec![*taste] });
        }
        for f in &self.ct {
            neu(b, &format!("fenster-ct::{}", f.id), &format!("CT {}", f.name), &[]);
        }
        let b = "Farben";
        for (id, name, _) in Farbe::ALLE {
            neu(b, &format!("farbtabelle::{id}"), name, &[]);
        }
        let b = "Messkugel";
        for (id, name, _) in crate::hauptfenster::ABGRENZUNGEN {
            neu(b, &format!("abgrenzung::{id}"), name, &[]);
        }
        let b = "Dateien und Programm";
        neu(b, "oeffnen", "Ordner öffnen", &["<Control>o"]);
        neu(b, "dateien", "Dateien öffnen", &["<Control><Shift>o"]);
        neu(b, "pacs", "Aus PACS öffnen", &["<Control>p"]);
        neu(b, "pet-angaben", "Angaben zur PET-Serie", &["<Control>e"]);
        neu(b, "dicom-felder", "Alle DICOM-Felder des Bildes", &["<Control>i"]);
        neu(b, "pet-aufnahme", "Aufnahme der PET-Serie", &["<Control><Shift>e"]);
        neu(b, "einstellungen", "Einstellungen", &["<Control>comma"]);
        neu(b, "info", "Info zu Temnora", &[]);
        neu(b, "schliessen", "Fenster schließen", &["<Control>w"]);
        v
    }

    pub fn tasten(&self, b: &Befehl) -> Vec<String> {
        self.tasten.get(&b.id).cloned().unwrap_or_else(|| b.vorgabe.clone())
    }

    pub fn geaendert(&self, b: &Befehl) -> bool {
        self.tasten.contains_key(&b.id)
    }

    pub fn setze_tasten(&mut self, b: &Befehl, neu: Vec<String>) {
        if neu == b.vorgabe { self.tasten.remove(&b.id) } else { self.tasten.insert(b.id.clone(), neu) };
    }

    /// Welcher andere Befehl hat diese Taste?
    pub fn inhaber(&self, taste: &str, ausser: &str) -> Option<Befehl> {
        let t = lies(taste)?;
        self.befehle().into_iter().find(|b| b.id != ausser && self.tasten(b).iter().any(|x| lies(x) == Some(t)))
    }

    /// Gibt dem Befehl die Taste und nimmt sie allen anderen
    pub fn vergib(&mut self, b: &Befehl, taste: &str) {
        let Some(t) = lies(taste) else { return };
        // Inzwischen gelöscht: Dann verlöre der andere Befehl die Taste an niemanden
        if self.befehle().iter().all(|x| x.id != b.id) {
            return;
        }
        for x in self.befehle() {
            let alt = self.tasten(&x);
            let mut neu: Vec<String> = alt.iter().filter(|a| lies(a) != Some(t)).cloned().collect();
            if x.id == b.id {
                neu.push(taste.to_string());
            }
            if neu != alt {
                self.setze_tasten(&x, neu);
            }
        }
    }

    pub fn ziehen(&self, taste: usize, dazu: usize) -> Zug {
        let k = format!("{}{}", MAUSTASTEN[taste].0, DAZU[dazu].0);
        self.ziehen.get(&k).copied().unwrap_or_else(|| ziehen_vorgabe(&k))
    }

    pub fn setze_ziehen(&mut self, taste: usize, dazu: usize, z: Zug) {
        let k = format!("{}{}", MAUSTASTEN[taste].0, DAZU[dazu].0);
        if z == ziehen_vorgabe(&k) { self.ziehen.remove(&k) } else { self.ziehen.insert(k, z) };
    }

    pub fn rad(&self, dazu: usize) -> Rad {
        let k = DAZU[dazu].0;
        self.rad.get(k).copied().unwrap_or_else(|| rad_vorgabe(k))
    }

    pub fn setze_rad(&mut self, dazu: usize, r: Rad) {
        let k = DAZU[dazu].0;
        if r == rad_vorgabe(k) { self.rad.remove(k) } else { self.rad.insert(k.into(), r) };
    }

    /// Befehl eines Klicks; leer: keiner
    pub fn klick(&self, was: &str) -> String {
        self.klick.get(was).cloned().unwrap_or_else(|| if was == "doppelt" { DOPPELT.into() } else { String::new() })
    }

    pub fn setze_klick(&mut self, was: &str, id: &str) {
        self.klick.remove(was);
        if self.klick(was) != id {
            self.klick.insert(was.into(), id.into());
        }
    }

    pub fn loesche_ct(&mut self, id: &str) {
        self.ct.retain(|f| f.id != id);
        self.plaetze.values_mut().filter(|p| p.ct.as_deref() == Some(id)).for_each(|p| p.ct = None);
        let weg = format!("fenster-ct::{id}");
        self.tasten.remove(&weg);
        self.klick.retain(|_, x| *x != weg);
    }

    pub fn setze_maus_zurueck(&mut self) {
        self.ziehen.clear();
        self.rad.clear();
        self.klick.clear();
    }

    pub fn setze_tasten_zurueck(&mut self) {
        self.tasten.clear();
    }

    pub fn setze_fenster_zurueck(&mut self) {
        for f in std::mem::take(&mut self.ct).iter().filter(|f| CT_FENSTER.iter().all(|x| x.0 != f.id)) {
            self.loesche_ct(&f.id);
        }
        let neu = Belegung::default();
        (self.ct, self.pet, self.plaetze, self.start) = (neu.ct, neu.pet, neu.plaetze, neu.start);
    }

    pub fn text(&self) -> String {
        let d = glib::KeyFile::new();
        d.set_string("temnora", "art", "belegung");
        for (k, v) in &self.tasten {
            setze_liste(&d, "tasten", k, v);
        }
        for (k, v) in &self.ziehen {
            d.set_string("ziehen", k, name(&Zug::ALLE, *v));
        }
        for (k, v) in &self.rad {
            d.set_string("rad", &format!("rad{k}"), name(&Rad::ALLE, *v));
        }
        for (k, v) in &self.klick {
            d.set_string("klick", k, v);
        }
        let neu = Belegung::default();
        if self.ct != neu.ct {
            for (i, f) in self.ct.iter().enumerate() {
                setze_liste(&d, "ct", &format!("{i:03}"), &[f.id.clone(), f.name.clone(), f.fenster.mitte.to_string(), f.fenster.breite.to_string()]);
            }
        }
        let bereich = |f: &Fenster| format!("{} {}", f.unten(), f.oben());
        if self.pet != neu.pet {
            setze_liste(&d, "pet", "bereiche", &self.pet.iter().map(bereich).collect::<Vec<_>>());
        }
        for (k, p) in self.plaetze.iter().filter(|(k, p)| neu.plaetze.get(*k) != Some(p)) {
            setze_liste(&d, "plaetze", k, &[p.ct.clone().unwrap_or_default(), p.pet.as_ref().map(bereich).unwrap_or_default()]);
        }
        let (a, b) = (&self.start, &neu.start);
        if a.pet != b.pet {
            d.set_string("start", "pet", &bereich(&a.pet));
        }
        for (k, x, y) in [("farbe-pet", a.farbe_pet, b.farbe_pet), ("farbe-spect", a.farbe_spect, b.farbe_spect), ("farbe-fusion", a.farbe_fusion, b.farbe_fusion)] {
            if x != y {
                d.set_string("start", k, name(&Farbe::ALLE, x));
            }
        }
        if let Some(x) = a.farbe_herz {
            d.set_string("start", "farbe-herz", name(&Farbe::ALLE, x));
        }
        if a.deckkraft != b.deckkraft {
            d.set_double("start", "deckkraft", a.deckkraft);
        }
        if a.mpr_dicke != b.mpr_dicke {
            d.set_double("start", "mpr-dicke", a.mpr_dicke);
        }
        if a.film != b.film {
            d.set_double("start", "film", a.film);
        }
        for (i, e) in self.eigene.iter().enumerate() {
            setze_liste(&d, "anordnungen", &format!("{i:03}"), &e.liste());
        }
        for (k, x) in [("petct", &self.beginn_petct), ("ct", &self.beginn_ct)] {
            if !x.is_empty() {
                d.set_string("beginn", k, x);
            }
        }
        d.to_data().to_string()
    }

    /// Unbekanntes wird übergangen; eine Taste behält, wer sie in der Datei hat. None: keine Belegung von Temnora
    pub fn aus_text(text: &str) -> Option<Self> {
        let d = glib::KeyFile::new();
        d.load_from_data(text, glib::KeyFileFlags::NONE).ok()?;
        (d.string("temnora", "art").ok()? == "belegung").then_some(())?;
        let namen = |g: &str| d.keys(g).map(|k| k.iter().map(|k| k.to_string()).collect::<Vec<_>>()).unwrap_or_default();
        let liste = |g: &str, k: &str| d.string_list(g, k).map(|l| l.iter().map(|x| x.to_string()).collect::<Vec<_>>()).unwrap_or_default();
        let bereich = |s: &str| {
            let (a, b) = s.split_once(' ')?;
            gueltig(a.parse().ok()?, b.parse().ok()?)
        };
        let mut neu = Belegung::default();
        let ct: Vec<CtFenster> = namen("ct")
            .iter()
            .filter_map(|k| {
                let [id, name, mitte, breite] = <[String; 4]>::try_from(liste("ct", k)).ok()?;
                let (m, b): (f64, f64) = (mitte.parse().ok()?, breite.parse().ok()?);
                let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !name.trim().is_empty();
                gueltig(m - b / 2.0, m + b / 2.0).filter(|_| ok)?;
                Some(CtFenster { id, name, fenster: Fenster { mitte: m, breite: b } })
            })
            .collect();
        let mut gesehen = HashSet::new();
        let ct: Vec<CtFenster> = ct.into_iter().filter(|f| gesehen.insert(f.id.clone())).collect();
        if !ct.is_empty() {
            // Die mitgelieferten müssen da sein: Mit ihnen beginnen die Felder
            let fehlt = neu.ct.iter().filter(|f| ct.iter().all(|x| x.id != f.id)).cloned().collect::<Vec<_>>();
            neu.ct = ct.into_iter().chain(fehlt).collect();
        }
        let mut gesehen = HashSet::new();
        neu.eigene = namen("anordnungen").iter().filter_map(|k| anordnung::Eigene::aus_liste(&liste("anordnungen", k))).filter(|e| gesehen.insert(e.id.clone())).collect();
        let alle: Vec<String> = neu.anordnungen().into_iter().map(|a| a.id).collect();
        for (k, x) in [("petct", &mut neu.beginn_petct), ("ct", &mut neu.beginn_ct)] {
            if let Some(id) = d.string("beginn", k).ok().filter(|id| alle.iter().any(|a| a == id.as_str())) {
                *x = id.into();
            }
        }
        let pet: Vec<Fenster> = liste("pet", "bereiche").iter().filter_map(|s| bereich(s)).collect();
        if !pet.is_empty() {
            neu.pet = pet;
        }
        if let Some(f) = d.string("start", "pet").ok().and_then(|s| bereich(&s)) {
            neu.start.pet = f;
        }
        for (k, x) in [("farbe-pet", &mut neu.start.farbe_pet), ("farbe-spect", &mut neu.start.farbe_spect), ("farbe-fusion", &mut neu.start.farbe_fusion)] {
            if let Some(f) = d.string("start", k).ok().and_then(|s| Farbe::aus(&s)) {
                *x = f;
            }
        }
        neu.start.farbe_herz = d.string("start", "farbe-herz").ok().and_then(|s| Farbe::aus(&s));
        if let Ok(x) = d.double("start", "deckkraft") && (0.0..=1.0).contains(&x) {
            neu.start.deckkraft = x;
        }
        if let Ok(x) = d.double("start", "mpr-dicke") && (0.0..=80.0).contains(&x) {
            neu.start.mpr_dicke = x;
        }
        if let Ok(x) = d.double("start", "film") && FILM.contains(&x) {
            neu.start.film = x;
        }
        for k in namen("plaetze") {
            if let (Some(p), [ct, pet]) = (neu.plaetze.get_mut(&k), liste("plaetze", &k).as_slice()) {
                *p = Platz { ct: Some(ct.clone()), pet: bereich(pet) };
            }
        }
        let bekannt: HashSet<String> = neu.ct.iter().map(|f| f.id.clone()).collect();
        neu.plaetze.values_mut().for_each(|p| p.ct = p.ct.take().filter(|c| bekannt.contains(c)));
        for (t, _, _) in MAUSTASTEN {
            for (dazu, _) in DAZU {
                let k = format!("{t}{dazu}");
                if let Some(z) = d.string("ziehen", &k).ok().and_then(|s| wert(&Zug::ALLE, &s)) {
                    neu.ziehen.insert(k, z);
                }
            }
        }
        for (dazu, _) in DAZU {
            if let Some(r) = d.string("rad", &format!("rad{dazu}")).ok().and_then(|s| wert(&Rad::ALLE, &s)) {
                neu.rad.insert(dazu.into(), r);
            }
        }
        let befehle = neu.befehle();
        for (k, _) in KLICKS {
            if let Some(b) = d.string("klick", k).ok().filter(|s| s.is_empty() || befehle.iter().any(|b| b.id == s.as_str())) {
                neu.klick.insert(k.into(), b.into());
            }
        }
        let mut vergeben = HashSet::new();
        for b in &befehle {
            if namen("tasten").contains(&b.id) {
                let t = liste("tasten", &b.id).into_iter().filter(|t| lies(t).is_some_and(|x| erlaubt(x, &b.id).is_ok() && vergeben.insert(x))).collect();
                neu.tasten.insert(b.id.clone(), t);
            }
        }
        for b in befehle.iter().filter(|b| !namen("tasten").contains(&b.id)) {
            let frei: Vec<String> = b.vorgabe.iter().filter(|t| lies(t).is_none_or(|x| !vergeben.contains(&x))).cloned().collect();
            neu.setze_tasten(b, frei);
        }
        Some(neu)
    }
}

/// Liste so maskiert, wie `KeyFile::string_list` sie liest
fn setze_liste(d: &glib::KeyFile, gruppe: &str, k: &str, liste: &[String]) {
    let text: String = liste.iter().map(|x| x.replace('\\', "\\\\").replace(';', "\\;").replace('\n', "\\n").replace('\r', "\\r").replace(' ', "\\s") + ";").collect();
    d.set_value(gruppe, k, &text);
}

/// Ein Fenster braucht eine echte Breite
pub fn gueltig(von: f64, bis: f64) -> Option<Fenster> {
    (von.is_finite() && bis.is_finite() && bis - von >= 1e-6).then_some(Fenster { mitte: (von + bis) / 2.0, breite: bis - von })
}

fn name<T: PartialEq>(alle: &[(&'static str, &'static str, T)], x: T) -> &'static str {
    alle.iter().find(|a| a.2 == x).map_or("", |a| a.0)
}

fn wert<T: Copy>(alle: &[(&'static str, &'static str, T)], s: &str) -> Option<T> {
    alle.iter().find(|a| a.0 == s).map(|a| a.2)
}

pub type Taste = (gdk::Key, gdk::ModifierType);

pub fn lies(t: &str) -> Option<Taste> {
    // Selbst gelesen, denn `accelerator_parse` verlangt ein laufendes GTK
    let (mut rest, mut m) = (t, gdk::ModifierType::empty());
    while let Some((z, r)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
        m |= match z.to_ascii_lowercase().as_str() {
            "control" | "ctrl" | "primary" => gdk::ModifierType::CONTROL_MASK,
            "shift" => gdk::ModifierType::SHIFT_MASK,
            "alt" => gdk::ModifierType::ALT_MASK,
            "super" => gdk::ModifierType::SUPER_MASK,
            _ => return None,
        };
        rest = r;
    }
    gdk::Key::from_name(rest).map(|k| (k.to_lower(), m))
}

/// Wie die Taste im System heißt, etwa „Strg+O“
pub fn beschriftung(t: &str) -> String {
    lies(t).map(|(k, m)| gtk::accelerator_get_label(k, m).to_string()).unwrap_or_default()
}

/// Tasten, die Fenster, Menüs und Listen selbst brauchen
pub fn erlaubt((k, m): Taste, befehl: &str) -> Result<(), &'static str> {
    use gdk::Key;
    if [Key::Escape, Key::Tab, Key::ISO_Left_Tab, Key::KP_Tab, Key::F10, Key::Menu].contains(&k) {
        return Err("Diese Taste braucht das Programm selbst.");
    }
    let leer = (m & !gdk::ModifierType::SHIFT_MASK).is_empty();
    if leer && [Key::Return, Key::KP_Enter, Key::ISO_Enter].contains(&k) {
        return Err("Die Eingabetaste bestätigt Dialoge und bleibt frei.");
    }
    let wege = [Key::Up, Key::Down, Key::Left, Key::Right, Key::KP_Up, Key::KP_Down, Key::KP_Left, Key::KP_Right, Key::Page_Up, Key::Page_Down, Key::KP_Page_Up, Key::KP_Page_Down, Key::Home, Key::End, Key::KP_Home, Key::KP_End, Key::space, Key::BackSpace];
    if leer && wege.contains(&k) && !befehl.starts_with("blatt::") {
        return Err("Diese Taste bewegt sich auch in Listen; allein geht sie nur fürs Blättern, sonst mit Strg oder Alt.");
    }
    Ok(())
}

thread_local! {
    static LADEFEHLER: Cell<Option<String>> = const { Cell::new(None) };
    static RUHE: Cell<bool> = const { Cell::new(false) };
    static JETZT: RefCell<Belegung> = RefCell::new(if cfg!(test) { Belegung::default() } else { geladen() });
    static HOERER: RefCell<Vec<Box<dyn Fn() -> bool>>> = const { RefCell::new(Vec::new()) };
}

fn datei() -> PathBuf {
    glib::user_config_dir().join("temnora").join("belegung.ini")
}

/// Eine unlesbare Datei bleibt daneben liegen, sonst überschriebe sie die nächste Änderung
fn geladen() -> Belegung {
    let ist = datei();
    let text = match std::fs::read(&ist) {
        Err(_) => return Belegung::default(),
        Ok(b) => String::from_utf8(b).ok(),
    };
    text.and_then(|t| Belegung::aus_text(&t)).unwrap_or_else(|| {
        let weg = ist.with_extension("ini.unlesbar");
        let wohin = std::fs::rename(&ist, &weg).map_or_else(|e| format!("Beiseitelegen ging nicht: {e}"), |_| format!("Sie liegt jetzt unter {}", weg.display()));
        LADEFEHLER.set(Some(format!("Eigene Einstellungen nicht lesbar, es gelten die Vorgaben. {wohin}")));
        Belegung::default()
    })
}

/// Einmal nach dem Start: Was beim Lesen schiefging
pub fn ladefehler() -> Option<String> {
    mit(|_| ());
    LADEFEHLER.take()
}

/// Die geltende Belegung
pub fn mit<T>(f: impl FnOnce(&Belegung) -> T) -> T {
    JETZT.with_borrow(f)
}

/// Ändern, sichern und allen Fenstern sagen. Der Fehler nennt, warum es den Neustart nicht übersteht.
pub fn aendere(f: impl FnOnce(&mut Belegung)) -> Result<(), String> {
    let text = JETZT.with_borrow_mut(|b| {
        f(b);
        b.text()
    });
    // Erst daneben schreiben: Ein Absturz mittendrin soll die alte Belegung nicht kosten
    let (ziel, neben) = (datei(), datei().with_extension("neu"));
    let r = ziel.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&neben, text)).and_then(|_| std::fs::rename(&neben, &ziel));
    melde();
    r.map_err(|e| format!("Belegung nicht gespeichert: {e}"))
}

/// Nach jeder Farbwahl: Bei einer Herzaufnahme beginnt die nächste damit
pub fn merke_farbe(s: &crate::modell::Serie, f: Farbe) {
    if s.herz && mit(|b| b.start.farbe_herz) != Some(f) && let Err(e) = aendere(|b| b.start.farbe_herz = Some(f)) {
        glib::g_warning!("Temnora", "{e}");
    }
}

/// `f` liefert false, sobald niemand mehr zuhört
pub fn bei_aenderung(f: impl Fn() -> bool + 'static) {
    HOERER.with_borrow_mut(|h| h.push(Box::new(f)));
}

fn melde() {
    let alle = HOERER.take();
    let mut noch: Vec<_> = alle.into_iter().filter(|f| f()).collect();
    HOERER.with_borrow_mut(|h| h.append(&mut noch));
}

/// Alle Tasten der Aktionen stilllegen, solange eine neue Taste gedrückt werden soll
pub fn ruhe(app: &impl IsA<gtk::Application>, an: bool) {
    RUHE.set(an);
    wende_an(app);
}

pub fn wende_an(app: &impl IsA<gtk::Application>) {
    let ruhe = RUHE.get();
    mit(|b| {
        for x in b.befehle().iter().filter(|x| !x.id.starts_with("blatt::")) {
            let t = if ruhe { Vec::new() } else { b.tasten(x) };
            app.set_accels_for_action(&format!("win.{}", x.id), &t.iter().map(String::as_str).collect::<Vec<_>>());
        }
    });
}

/// „Text (Taste)“ mit der ersten geltenden Taste
pub fn mit_taste(text: &str, id: &str) -> String {
    match taste_von(id) {
        Some(t) => format!("{text} ({t})"),
        None => text.into(),
    }
}

pub fn taste_von(id: &str) -> Option<String> {
    mit(|b| b.befehle().iter().find(|x| x.id == id).and_then(|x| b.tasten(x).first().map(|t| beschriftung(t))))
}

/// Um wie viele Bilder diese Taste blättert
pub fn blatt(e: &gdk::KeyEvent) -> Option<i64> {
    mit(|b| {
        let blaettern = b.befehle().into_iter().filter(|x| x.id.starts_with("blatt::"));
        blaettern.filter(|x| b.tasten(x).iter().filter_map(|t| lies(t)).any(|(k, m)| e.matches(k, m) == gdk::KeyMatch::Exact)).find_map(|x| x.id["blatt::".len()..].parse().ok())
    })
}

/// Platz in `DAZU`; None bei einer Verbindung, die es dort nicht gibt
fn dazu(m: gdk::ModifierType) -> Option<usize> {
    use gdk::ModifierType as M;
    let m = m & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
    [M::empty(), M::CONTROL_MASK, M::SHIFT_MASK, M::CONTROL_MASK | M::SHIFT_MASK, M::ALT_MASK].iter().position(|x| *x == m)
}

pub fn zug(taste: u32, m: gdk::ModifierType) -> Zug {
    let t = MAUSTASTEN.iter().position(|x| x.2 == taste);
    t.zip(dazu(m)).map_or(Zug::Nichts, |(t, d)| mit(|b| b.ziehen(t, d)))
}

pub fn radzug(m: gdk::ModifierType) -> Rad {
    dazu(m).map_or(Rad::Nichts, |d| mit(|b| b.rad(d)))
}

/// Klick ohne Ziehen mit einer anderen als der linken Taste; true, wenn ihm etwas zugeordnet ist
pub fn klick(w: &impl IsA<gtk::Widget>, taste: u32, blaettere: impl FnOnce(i64)) -> bool {
    let id = MAUSTASTEN.iter().filter(|t| t.2 == taste && taste != 1).map(|t| mit(|b| b.klick(t.0))).next().unwrap_or_default();
    fuehre_aus(w, &id, blaettere)
}

pub fn fuehre_aus(w: &impl IsA<gtk::Widget>, id: &str, blaettere: impl FnOnce(i64)) -> bool {
    if id.is_empty() {
        return false;
    }
    if let Some(n) = id.strip_prefix("blatt::") {
        if let Ok(n) = n.parse() {
            blaettere(n);
        }
        return true;
    }
    let (name, ziel) = id.split_once("::").map_or((id, None), |(n, z)| (n, Some(z.to_variant())));
    let _ = w.activate_action(&format!("win.{name}"), ziel.as_ref());
    true
}

/// Ist der Doppelklick so belegt wie ab Werk?
pub fn doppelt_ist_feld() -> bool {
    mit(|b| b.klick("doppelt") == DOPPELT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vorgaben_sind_gueltig_und_eindeutig() {
        let b = Belegung::default();
        let mut tasten = HashSet::new();
        let mut ids = HashSet::new();
        for x in b.befehle() {
            assert!(ids.insert(x.id.clone()), "{} doppelt", x.id);
            for t in &x.vorgabe {
                let k = lies(t).unwrap_or_else(|| panic!("{t} ist keine Taste"));
                assert!(tasten.insert(k), "{t} doppelt vergeben");
                assert!(erlaubt(k, &x.id).is_ok(), "{t}");
            }
        }
        assert_eq!(b.plaetze.len(), PLAETZE.len());
        assert!(PLAETZE.iter().all(|p| ids.contains(p.0)));
    }

    #[test]
    fn sichern_und_laden_ergibt_dasselbe() {
        let mut b = Belegung::default();
        assert_eq!(Belegung::aus_text(&b.text()), Some(b.clone()));
        let finde = |b: &Belegung, id: &str| b.befehle().into_iter().find(|x| x.id == id).unwrap();
        // „f“ gehörte zum Einpassen
        assert_eq!(b.inhaber("f", "mpr").unwrap().id, "einpassen");
        let x = finde(&b, "fenster-ct::lunge");
        b.vergib(&x, "f");
        assert!(b.tasten(&finde(&b, "einpassen")).is_empty() && b.inhaber("F", "mpr").unwrap().id == "fenster-ct::lunge");
        b.setze_ziehen(1, 0, Zug::Zoomen);
        b.setze_rad(4, Rad::Breite);
        b.setze_klick("doppelt", "");
        b.setze_klick("vor", "blatt::10");
        b.ct.push(CtFenster { id: "eigen-1".into(), name: "Felsenbein; fein".into(), fenster: Fenster { mitte: 600.0, breite: 4000.5 } });
        b.pet.push(Fenster { mitte: 3.0, breite: 4.0 });
        b.plaetze.insert("vorgabe-8".into(), Platz { ct: Some("eigen-1".into()), pet: gueltig(1.0, 5.0) });
        b.start = Start { pet: Fenster::bis(7.0), farbe_pet: Farbe::Glut, farbe_spect: Farbe::RegenbogenRot, farbe_herz: Some(Farbe::Regenbogen), farbe_fusion: Farbe::Stahl, deckkraft: 0.75, mpr_dicke: 5.0, film: 25.0 };
        let f = anordnung::Eigene { id: "eigen-3".into(), name: "Meine; erste".into(), raster: 1, felder: vec![(anordnung::Rolle::Pet, crate::mpr::Ebene::Koronar), (anordnung::Rolle::Fusion, crate::mpr::Ebene::Axial)] };
        b.eigene.push(f);
        b.beginn_petct = "eigen-3".into();
        let x = finde(&b, "anordnung::eigen-3");
        b.vergib(&x, "u");
        let neu = Belegung::aus_text(&b.text()).unwrap();
        assert_eq!(neu, b);
        assert_eq!((neu.ziehen(1, 0), neu.rad(4), neu.klick("doppelt"), neu.klick("vor")), (Zug::Zoomen, Rad::Breite, String::new(), "blatt::10".into()));
        // Ein gelöschtes Fenster hinterlässt keine Verweise
        b.loesche_ct("eigen-1");
        assert_eq!(b.plaetze["vorgabe-8"].ct, None);
        // Auch eine gelöschte Anordnung, und niemand kann ihr noch eine Taste geben
        b.loesche_anordnung("eigen-3");
        assert_eq!(b.beginn_petct, "");
        b.vergib(&x, "g");
        assert_eq!(b.inhaber("g", "").unwrap().id, "kopplung");
        // Zurück auf die Vorgabe speichert nichts mehr
        b.setze_tasten_zurueck();
        b.setze_maus_zurueck();
        b.setze_fenster_zurueck();
        assert_eq!(b, Belegung::default());
    }

    #[test]
    fn fremde_oder_kaputte_dateien_schaden_nicht() {
        assert_eq!(Belegung::aus_text(""), None);
        assert_eq!(Belegung::aus_text("[server]\nadresse=x\n"), None);
        let t = "[temnora]\nart=belegung\n[tasten]\ngibtesnicht=f;\nmpr=f;quatsch;Escape;\numkehren=f;Down;\n[ziehen]\nlinks=fliegen\nmitte=zoomen\n[klick]\nvor=boese\n[ct]\n000=x;X;40;0;\n001=y;Y;nan;5;\n[plaetze]\nvorgabe-1=weg;5 5;\nneu=a;b;\n";
        let b = Belegung::aus_text(t).unwrap();
        let von = |id: &str| b.tasten(&b.befehle().into_iter().find(|x| x.id == id).unwrap());
        // Die Taste hat, wer zuerst kommt; nie zwei. Wer sie als Vorgabe hatte, verliert sie
        assert_eq!((von("umkehren"), von("mpr"), von("einpassen")), (vec!["f".to_string()], vec![], vec![]));
        assert_eq!((b.ziehen(0, 0), b.ziehen(1, 0), b.klick("vor")), (Zug::Werkzeug, Zug::Zoomen, String::new()));
        assert_eq!(b.ct, Belegung::default().ct);
        // Fehlen mitgelieferte Fenster, kommen sie dazu: Sonst blieben CT-Felder schwarz
        let b2 = Belegung::aus_text("[temnora]\nart=belegung\n[ct]\n000=eigen-1;X;40;80;\n").unwrap();
        assert_eq!((b2.ct.len(), b2.ct[0].id.as_str()), (Belegung::default().ct.len() + 1, "eigen-1"));
        assert_eq!(b.plaetze["vorgabe-1"], Platz::default());
    }

    #[test]
    fn nur_genau_diese_zusatztasten() {
        use gdk::ModifierType as M;
        assert_eq!([M::empty(), M::CONTROL_MASK, M::LOCK_MASK, M::ALT_MASK, M::ALT_MASK | M::SHIFT_MASK].map(dazu), [Some(0), Some(1), Some(0), Some(4), None]);
    }
}
