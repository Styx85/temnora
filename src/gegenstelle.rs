//! Kleine nachgebaute DICOMweb-Gegenstelle für Tests, nur auf diesem Rechner erreichbar. Kein PACS:
//! Sie beantwortet genau die Anfragen, die Temnora stellt, und ersetzt keinen Test gegen einen echten Server.
use crate::tags;
use anyhow::Result;
use dicom_dictionary_std::tags as t;
use dicom_object::OpenFileOptions;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Stoerung {
    #[default]
    Keine,
    /// Liefert auf jede Bildanfrage das erste Bild
    FalschesBild,
    /// Bricht bei jedem zweiten Bild mitten in der Übertragung ab
    Abbruch,
    Fehler500,
    Weiterleitung,
    KeinDicomweb,
}

#[derive(Debug, Clone, Default)]
pub struct Verhalten {
    /// Benutzer und Kennwort
    pub anmeldung: Option<(String, String)>,
    /// Höchstzahl der Einträge je Antwort, unabhängig von „limit“
    pub hoechstens: Option<usize>,
    pub ohne_offset: bool,
    /// Verschweigt, wie viele Bilder es gibt
    pub ohne_zahlen: bool,
    /// Kennzeichnet Listen als unvollständig (Status 206)
    pub teilantwort: bool,
    pub stoerung: Stoerung,
}

struct Objekt {
    felder: BTreeMap<&'static str, String>,
    pfad: PathBuf,
}

pub struct Gegenstelle {
    pub adresse: String,
    /// Erste Zeile jeder Anfrage
    pub anfragen: Arc<Mutex<Vec<String>>>,
}

const FELDER: [(&str, dicom_core::Tag, &str); 9] = [
    ("StudyInstanceUID", t::STUDY_INSTANCE_UID, "UI"),
    ("SeriesInstanceUID", t::SERIES_INSTANCE_UID, "UI"),
    ("SOPInstanceUID", t::SOP_INSTANCE_UID, "UI"),
    ("PatientName", t::PATIENT_NAME, "PN"),
    ("PatientID", t::PATIENT_ID, "LO"),
    ("StudyDate", t::STUDY_DATE, "DA"),
    ("StudyDescription", t::STUDY_DESCRIPTION, "LO"),
    ("Modality", t::MODALITY, "CS"),
    ("PatientBirthDate", t::PATIENT_BIRTH_DATE, "DA"),
];

/// Bietet alle DICOM-Dateien des Ordners an. Läuft, bis das Programm endet.
pub fn starte(ordner: &Path, verhalten: Verhalten) -> Result<Gegenstelle> {
    let mut objekte = Vec::new();
    for e in walkdir::WalkDir::new(ordner).sort_by_file_name().into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()) {
        let Ok(o) = OpenFileOptions::new().read_until(t::PIXEL_DATA).open_file(e.path()) else { continue };
        let felder = FELDER.iter().map(|(n, tag, _)| (*n, tags::text(&o, *tag).unwrap_or_default())).collect();
        objekte.push(Objekt { felder, pfad: e.into_path() });
    }
    let l = TcpListener::bind("127.0.0.1:0")?;
    let adresse = format!("http://{}/dicom-web", l.local_addr()?);
    let anfragen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (objekte, log) = (Arc::new(objekte), anfragen.clone());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (o, v, log) = (objekte.clone(), verhalten.clone(), log.clone());
            std::thread::spawn(move || {
                let _ = bediene(s, &o, &v, &log);
            });
        }
    });
    Ok(Gegenstelle { adresse, anfragen })
}

fn entprozent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut a, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(z)) => (a.push(z), i += 3).1,
            (z, _) => (a.push(z), i += 1).1,
        }
    }
    String::from_utf8_lossy(&a).into_owned()
}

fn passt(o: &Objekt, name: &str, soll: &str) -> bool {
    let ist = o.felder.get(name).map_or("", |x| x.as_str());
    match name {
        "StudyDate" => match soll.split_once('-') {
            Some((a, b)) => (a.is_empty() || ist >= a) && (b.is_empty() || ist <= b),
            None => ist == soll,
        },
        "PatientName" => match soll.strip_suffix('*') {
            Some(a) => ist.to_lowercase().starts_with(&a.to_lowercase()),
            None => ist.eq_ignore_ascii_case(soll),
        },
        _ => ist == soll,
    }
}

fn als_json(o: &Objekt, zusatz: &[(dicom_core::Tag, Value)]) -> Value {
    let schluessel = |t: dicom_core::Tag| format!("{:04X}{:04X}", t.0, t.1);
    let mut m = serde_json::Map::new();
    for (n, tag, vr) in FELDER {
        let w = &o.felder[n];
        m.insert(
            schluessel(tag),
            match (w.is_empty(), vr) {
                (true, _) => json!({ "vr": vr }),
                (_, "PN") => json!({ "vr": vr, "Value": [{ "Alphabetic": w }] }),
                _ => json!({ "vr": vr, "Value": [w] }),
            },
        );
    }
    for (t, w) in zusatz.iter().filter(|z| !z.1.is_null()) {
        m.insert(schluessel(*t), json!({ "vr": "IS", "Value": w }));
    }
    Value::Object(m)
}

fn bediene(mut s: TcpStream, objekte: &[Objekt], v: &Verhalten, log: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut zeile = String::new();
    r.read_line(&mut zeile)?;
    let mut ausweis = String::new();
    loop {
        let mut k = String::new();
        if r.read_line(&mut k)? == 0 || k.trim().is_empty() {
            break;
        }
        if let Some((n, w)) = k.split_once(':')
            && n.eq_ignore_ascii_case("authorization")
        {
            ausweis = w.trim().to_string();
        }
    }
    log.lock().unwrap_or_else(|e| e.into_inner()).push(zeile.trim().to_string());
    let mut antworte = |status: &str, kopf: &str, d: &[u8]| -> std::io::Result<()> {
        write!(s, "HTTP/1.1 {status}\r\n{kopf}Content-Length: {}\r\nConnection: close\r\n\r\n", d.len())?;
        s.write_all(d)
    };
    let ziel = zeile.split(' ').nth(1).unwrap_or("");
    if !zeile.starts_with("GET ") {
        return antworte("405 Method Not Allowed", "", b"");
    }
    if let Some((b, k)) = &v.anmeldung
        && ausweis != format!("Basic {}", crate::dicomweb::base64(format!("{b}:{k}").as_bytes()))
    {
        return antworte("401 Unauthorized", "WWW-Authenticate: Basic realm=\"Test\"\r\n", b"");
    }
    match v.stoerung {
        Stoerung::Fehler500 => return antworte("500 Internal Server Error", "", b"kaputt"),
        Stoerung::Weiterleitung => return antworte("302 Found", "Location: http://127.0.0.1:1/\r\n", b""),
        Stoerung::KeinDicomweb => return antworte("200 OK", "Content-Type: text/html\r\n", b"<html></html>"),
        _ => {}
    }
    let (pfad, frage) = ziel.split_once('?').unwrap_or((ziel, ""));
    let teile: Vec<&str> = pfad.trim_start_matches("/dicom-web/").split('/').collect();
    let frage: Vec<(String, String)> = frage.split('&').filter_map(|p| p.split_once('=')).map(|(a, b)| (a.into(), entprozent(b))).collect();
    let zahl = |n: &str| frage.iter().find(|f| f.0 == n).and_then(|f| f.1.parse::<usize>().ok());
    let liste = |auswahl: Vec<&Objekt>, schluessel: &str, zusatz: &dyn Fn(&str) -> Vec<(dicom_core::Tag, Value)>| {
        let mut gesehen = Vec::new();
        for o in auswahl {
            if !gesehen.iter().any(|g: &&Objekt| g.felder[schluessel] == o.felder[schluessel]) {
                gesehen.push(o);
            }
        }
        let ab = if v.ohne_offset { 0 } else { zahl("offset").unwrap_or(0) };
        let n = zahl("limit").unwrap_or(usize::MAX).min(v.hoechstens.unwrap_or(usize::MAX));
        gesehen.into_iter().skip(ab).take(n).map(|o| als_json(o, &zusatz(&o.felder[schluessel]))).collect::<Vec<_>>()
    };
    let zaehle = |f: &str, w: &str| objekte.iter().filter(|o| o.felder[f] == w).count();
    let zahlwert = |n: usize| if v.ohne_zahlen { Value::Null } else { json!([n]) };
    let j = match teile[..] {
        ["studies"] => {
            let filter: Vec<_> = frage.iter().filter(|f| FELDER.iter().any(|x| x.0 == f.0)).collect();
            let a = objekte.iter().filter(|o| filter.iter().all(|(n, w)| passt(o, n, w))).collect();
            liste(a, "StudyInstanceUID", &|u| {
                let mut m: Vec<&str> = objekte.iter().filter(|o| o.felder["StudyInstanceUID"] == u).map(|o| o.felder["Modality"].as_str()).collect();
                m.sort_unstable();
                m.dedup();
                vec![(t::NUMBER_OF_STUDY_RELATED_INSTANCES, zahlwert(zaehle("StudyInstanceUID", u))), (t::MODALITIES_IN_STUDY, json!(m))]
            })
        }
        ["studies", st, "series"] => {
            let a = objekte.iter().filter(|o| o.felder["StudyInstanceUID"] == st).collect();
            liste(a, "SeriesInstanceUID", &|u| vec![(t::NUMBER_OF_SERIES_RELATED_INSTANCES, zahlwert(zaehle("SeriesInstanceUID", u)))])
        }
        ["studies", st, "series", se, "instances"] => {
            let a = objekte.iter().filter(|o| o.felder["StudyInstanceUID"] == st && o.felder["SeriesInstanceUID"] == se).collect();
            liste(a, "SOPInstanceUID", &|_| Vec::new())
        }
        ["studies", _, "series", _, "instances", ob] => {
            let Some(i) = objekte.iter().position(|o| o.felder["SOPInstanceUID"] == ob) else {
                return antworte("404 Not Found", "", b"");
            };
            let d = std::fs::read(&objekte[if v.stoerung == Stoerung::FalschesBild { 0 } else { i }].pfad)?;
            let mut k = b"\r\n--trenner-7\r\nContent-Type: application/dicom\r\n\r\n".to_vec();
            k.extend(&d);
            k.extend(b"\r\n--trenner-7--\r\n");
            let art = "Content-Type: multipart/related; type=\"application/dicom\"; boundary=trenner-7\r\n";
            if v.stoerung == Stoerung::Abbruch && i % 2 == 1 {
                write!(s, "HTTP/1.1 200 OK\r\n{art}Content-Length: {}\r\nConnection: close\r\n\r\n", k.len())?;
                return s.write_all(&k[..k.len() / 2]);
            }
            return antworte("200 OK", art, &k);
        }
        _ => return antworte("404 Not Found", "", b""),
    };
    if j.is_empty() {
        return antworte("204 No Content", "", b"");
    }
    let status = if v.teilantwort { "206 Partial Content" } else { "200 OK" };
    antworte(status, "Content-Type: application/dicom+json\r\n", Value::Array(j).to_string().as_bytes())
}
