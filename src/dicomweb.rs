//! Studien aus einem PACS suchen (QIDO-RS) und laden (WADO-RS), PS3.18. Nur lesend: es gibt nur GET-Anfragen.
use anyhow::{Context, Result, bail, ensure};
use dicom_dictionary_std::tags as t;
use dicom_object::OpenFileOptions;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

/// Mehr Treffer werden nicht geladen, sondern gemeldet
pub const HOECHSTENS: usize = 200;
/// Größtes einzelnes Objekt und größte Studie
const GRENZE: u64 = 4 << 30;
const GRENZE_STUDIE: usize = 64 << 30;
const ABGEBROCHEN: &str = "Abgebrochen";

pub struct Klient {
    agent: ureq::Agent,
    basis: String,
    anmeldung: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Suche {
    /// Teil des Namens, beginnt am Anfang („Must“ findet „Muster^Erika“)
    pub name: String,
    pub patient_id: String,
    /// „20261229“ oder Bereich „20260101-20261231“
    pub datum: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Studie {
    pub uid: String,
    pub patient: String,
    pub patient_id: String,
    pub geburt: String,
    pub datum: String,
    pub beschreibung: String,
    pub modalitaeten: String,
    pub bilder: Option<usize>,
}

pub struct Treffer {
    pub studien: Vec<Studie>,
    /// Es gibt mehr, als geladen wurde, oder es kann mehr geben
    pub gekuerzt: bool,
}

#[derive(Debug, Default)]
pub struct Geladen {
    pub dateien: Vec<PathBuf>,
    /// Zahl der Objekte, die nicht oder nicht richtig ankamen
    pub fehlend: usize,
    /// Der Server nennt keine Sollzahl: Ob alles da ist, weiß niemand
    pub ungeprueft: bool,
    pub erster_fehler: Option<String>,
}

/// Nur gültige UIDs (PS3.5 9.1) kommen in Adressen und Dateinamen.
fn uid(s: &str) -> Result<&str> {
    ensure!(!s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'), "Ungültige Kennung vom Server");
    ensure!(!s.starts_with('.') && !s.ends_with('.') && !s.contains(".."), "Ungültige Kennung vom Server");
    Ok(s)
}

fn prozent(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~*".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

pub fn base64(d: &[u8]) -> String {
    const Z: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut a = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            a.push(if i <= c.len() { Z[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    a
}

/// Läuft die Verbindung nur innerhalb dieses Rechners?
fn ist_lokal(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let name = if let Some(v6) = host.strip_prefix('[') { v6.split(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    name == "localhost" || name == "::1" || name.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_loopback())
}

impl Klient {
    /// `basis` ist die DICOMweb-Adresse, z. B. `https://pacs.example/dicom-web`.
    /// Ein Kennwort geht nur verschlüsselt über das Netz, außer `unverschluesselt` erlaubt es ausdrücklich.
    pub fn neu(basis: &str, anmeldung: Option<(&str, &str)>, unverschluesselt: bool) -> Result<Self> {
        let basis = basis.trim().trim_end_matches('/').to_string();
        let sicher = basis.starts_with("https://");
        ensure!(sicher || basis.starts_with("http://"), "Die Adresse muss mit https:// oder http:// beginnen");
        let host = basis.split_once("://").map_or("", |x| x.1);
        ensure!(!host.is_empty() && !host.starts_with('/'), "Die Adresse ist unvollständig");
        ensure!(!host.contains(['@', '?', '#', ' ']), "Die Adresse darf keine Zugangsdaten, Leer- oder Fragezeichen enthalten");
        ensure!(
            sicher || unverschluesselt || ist_lokal(&basis),
            "Diese Verbindung ist unverschlüsselt: Kennwort und Patientendaten wären im Netz lesbar"
        );
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            // Kein Limit für die ganze Übertragung, große Studien dauern; nur Stillstand ist ein Fehler
            .timeout_per_read(Some(Duration::from_secs(60)))
            // Ein Proxy aus der Umgebung bekäme sonst auch „lokale“ Anfragen, im Klartext samt Kennwort
            .proxy(None)
            .http_status_as_error(false)
            // Einer Weiterleitung nicht blind folgen: Sie könnte zu einem anderen Server führen
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent("temnora")
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build()
            .into();
        let anmeldung = anmeldung.map(|(b, k)| format!("Basic {}", base64(format!("{b}:{k}").as_bytes())));
        Ok(Klient { agent, basis, anmeldung })
    }

    /// None bei „204 kein Inhalt“
    fn hole(&self, pfad: &str, art: &str) -> Result<Option<ureq::http::Response<ureq::Body>>> {
        let mut a = self.agent.get(format!("{}{pfad}", self.basis)).header("Accept", art);
        if let Some(x) = &self.anmeldung {
            a = a.header("Authorization", x);
        }
        // Fehlertexte ohne Adresse: Darin können Suchbegriffe wie Patientennamen stehen
        let r = a.call().map_err(|e| match e {
            ureq::Error::Timeout(_) => anyhow::anyhow!("Der Server antwortet nicht (Zeitüberschreitung)"),
            ureq::Error::HostNotFound => anyhow::anyhow!("Server nicht gefunden"),
            ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => anyhow::anyhow!("Der Server nimmt keine Verbindung an"),
            ureq::Error::Tls(_) | ureq::Error::Rustls(_) => anyhow::anyhow!("Sichere Verbindung nicht möglich (Zertifikat ungültig oder nicht vertraut)"),
            e => anyhow::anyhow!("Verbindung fehlgeschlagen: {e}"),
        })?;
        match r.status().as_u16() {
            200 | 206 => {}
            204 => return Ok(None),
            300..=399 => bail!("Der Server leitet auf eine andere Adresse um; bitte die endgültige Adresse eintragen"),
            401 => bail!("Anmeldung abgelehnt: Benutzername oder Kennwort stimmt nicht"),
            403 => bail!("Der Server verweigert den Zugriff"),
            404 => bail!("Nicht gefunden: Stimmt die DICOMweb-Adresse?"),
            406 => bail!("Der Server kann die Bilder nicht im gewünschten Format liefern"),
            s => bail!("Der Server meldet Fehler {s}"),
        }
        Ok(Some(r))
    }

    /// Einträge und ob der Server selbst sagt, dass die Liste unvollständig ist
    fn json(&self, pfad: &str) -> Result<(Vec<Value>, bool)> {
        let Some(mut r) = self.hole(pfad, "application/dicom+json")? else { return Ok((Vec::new(), false)) };
        let gekuerzt = r.status().as_u16() == 206 || r.headers().contains_key("warning");
        let d = r.body_mut().with_config().limit(256 << 20).read_to_vec().context("Übertragung abgebrochen")?;
        match serde_json::from_slice(&d) {
            Ok(Value::Array(v)) => Ok((v, gekuerzt)),
            _ => bail!("Unerwartete Antwort: Ist das eine DICOMweb-Adresse?"),
        }
    }

    /// Fragt in Blöcken, bis nichts Neues mehr kommt, denn viele Server begrenzen ihre Antworten.
    /// Zweiter Wert: Es kann mehr geben, als der Server hergibt.
    fn liste(&self, pfad: &str, kennung: dicom_core::Tag, hoechstens: usize) -> Result<(Vec<(String, Value)>, bool)> {
        let mut alle = Vec::new();
        let mut bekannt = std::collections::HashSet::new();
        let mut unvollstaendig = false;
        let trenner = if pfad.contains('?') { '&' } else { '?' };
        loop {
            let (block, gekuerzt) = self.json(&format!("{pfad}{trenner}limit={}&offset={}", hoechstens.min(1000), alle.len()))?;
            unvollstaendig |= gekuerzt;
            let (vorher, leer) = (alle.len(), block.is_empty());
            for v in block {
                let k = feld(&v, kennung);
                uid(&k)?;
                if bekannt.insert(k.clone()) {
                    alle.push((k, v));
                }
            }
            if alle.len() == vorher {
                // Immer wieder dasselbe: Der Server kennt „offset“ nicht
                return Ok((alle, unvollstaendig || !leer));
            }
            if alle.len() >= hoechstens {
                return Ok((alle, true));
            }
        }
    }

    pub fn suche(&self, s: &Suche) -> Result<Treffer> {
        let mut q = String::from("/studies?includefield=00081030&includefield=00080061&includefield=00201208");
        let sauber = |x: &str| x.trim().replace(['\\', '\0'], "");
        let name = sauber(&s.name);
        if !name.is_empty() {
            // „Muster, Erika“ wie in DICOM üblich mit ^ trennen
            let n = name.split(',').map(str::trim).collect::<Vec<_>>().join("^");
            q += &format!("&PatientName={}", prozent(&if n.contains('*') { n } else { format!("{n}*") }));
        }
        let id = sauber(&s.patient_id);
        if !id.is_empty() {
            q += &format!("&PatientID={}", prozent(&id));
        }
        let datum = s.datum.trim();
        if !datum.is_empty() {
            q += &format!("&StudyDate={}", prozent(&datumsbereich(datum)?));
        }
        let (treffer, mut gekuerzt) = self.liste(&q, t::STUDY_INSTANCE_UID, HOECHSTENS + 1)?;
        let mut studien = Vec::new();
        for (kennung, v) in treffer {
            let f = |tag| feld(&v, tag);
            studien.push(Studie {
                uid: kennung,
                patient: crate::modell::personenname(&f(t::PATIENT_NAME)),
                patient_id: f(t::PATIENT_ID),
                geburt: crate::modell::datum(&f(t::PATIENT_BIRTH_DATE)),
                datum: f(t::STUDY_DATE),
                beschreibung: f(t::STUDY_DESCRIPTION),
                modalitaeten: f(t::MODALITIES_IN_STUDY).replace('\\', ", "),
                bilder: anzahl(&v, t::NUMBER_OF_STUDY_RELATED_INSTANCES),
            });
        }
        gekuerzt |= studien.len() > HOECHSTENS;
        studien.truncate(HOECHSTENS);
        studien.sort_by(|a, b| b.datum.cmp(&a.datum).then_with(|| a.patient.cmp(&b.patient)));
        for s in &mut studien {
            s.datum = crate::modell::datum(&s.datum);
        }
        Ok(Treffer { studien, gekuerzt })
    }

    /// Alle Objekte einer Studie: (Serie, Objekt), wie viele laut Server fehlen und ob das unklar ist
    fn objekte(&self, studie: &str, soll: Option<usize>) -> Result<(Vec<(String, String)>, usize, bool)> {
        let (serien, unklar) = self.liste(&format!("/studies/{}/series?includefield=00201209", uid(studie)?), t::SERIES_INSTANCE_UID, usize::MAX)?;
        let mut alle = Vec::new();
        let (mut fehlend, mut ungeprueft) = (0, unklar);
        for (serie, v) in serien {
            let (o, _) = self.liste(&format!("/studies/{studie}/series/{serie}/instances"), t::SOP_INSTANCE_UID, usize::MAX)?;
            match anzahl(&v, t::NUMBER_OF_SERIES_RELATED_INSTANCES) {
                Some(n) => fehlend += n.saturating_sub(o.len()),
                None => ungeprueft = true,
            }
            alle.extend(o.into_iter().map(|(k, _)| (serie.clone(), k)));
        }
        // Die Zahl für die ganze Studie deckt auch ganze Serien auf, die der Server verschweigt
        if let Some(n) = soll {
            fehlend = fehlend.max(n.saturating_sub(alle.len()));
            ungeprueft = false;
        }
        Ok((alle, fehlend, ungeprueft))
    }

    /// Lädt eine Studie nach `ziel` (ein Objekt je Datei). `soll`: Zahl der Objekte laut Suche.
    /// `fortschritt` läuft in Arbeitsfäden.
    pub fn lade(&self, studie: &str, soll: Option<usize>, ziel: &Path, abbruch: &AtomicBool, fortschritt: impl Fn(usize, usize) + Sync) -> Result<Geladen> {
        let (objekte, ungenannt, ungeprueft) = self.objekte(studie, soll)?;
        ensure!(!objekte.is_empty(), "Die Studie enthält keine Objekte");
        let bytes = AtomicUsize::new(0);
        let naechstes = AtomicUsize::new(0);
        let fertig = AtomicUsize::new(0);
        let erg = Mutex::new(Geladen::default());
        std::thread::scope(|s| {
            for _ in 0..4.min(objekte.len()) {
                s.spawn(|| {
                    while !abbruch.load(Ordering::Relaxed) {
                        let Some((serie, objekt)) = objekte.get(naechstes.fetch_add(1, Ordering::Relaxed)) else { break };
                        let r = self.lade_objekt(studie, serie, objekt, ziel, abbruch, &bytes);
                        let mut e = erg.lock().unwrap_or_else(|e| e.into_inner());
                        match r {
                            Ok(p) => e.dateien.push(p),
                            Err(f) => {
                                e.fehlend += 1;
                                e.erster_fehler.get_or_insert(format!("{f:#}"));
                            }
                        }
                        drop(e);
                        fortschritt(fertig.fetch_add(1, Ordering::Relaxed) + 1, objekte.len());
                    }
                });
            }
        });
        ensure!(!abbruch.load(Ordering::Relaxed), "{ABGEBROCHEN}");
        let mut e = erg.into_inner().unwrap_or_else(|e| e.into_inner());
        e.ungeprueft = ungeprueft;
        if ungenannt > 0 {
            e.fehlend += ungenannt;
            e.erster_fehler.get_or_insert("Der Server nennt nicht alle Bilder".into());
        }
        if e.dateien.is_empty() {
            bail!("{}", e.erster_fehler.unwrap_or_default());
        }
        Ok(e)
    }

    fn lade_objekt(&self, studie: &str, serie: &str, objekt: &str, ziel: &Path, abbruch: &AtomicBool, bytes: &AtomicUsize) -> Result<PathBuf> {
        // Ohne „transfer-syntax=*“ darf der Server entpacken; so kommen die Bilder unverändert
        let mut r = self
            .hole(
                &format!("/studies/{studie}/series/{serie}/instances/{objekt}"),
                "multipart/related; type=\"application/dicom\"; transfer-syntax=*",
            )?
            .context("Leere Antwort")?;
        let art = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let grenze = match art.trim_start().to_ascii_lowercase().starts_with("multipart/") {
            true => Some(grenze_aus(&art).context("Antwort ohne Trennzeichen")?),
            false => None,
        };
        // Direkt auf die Platte: Mehrere große Objekte zugleich passen nicht in den Arbeitsspeicher
        let halb = ziel.join(format!("{objekt}.teil"));
        let erg = (|| {
            let mut quelle = Gezaehlt { r: r.body_mut().with_config().limit(GRENZE).reader(), abbruch, bytes };
            let mut f = std::io::BufWriter::new(crate::zwischenspeicher::erzeuge(&halb).context("Zwischenspeicher nicht beschreibbar")?);
            entpacke(&mut quelle, grenze.as_deref(), &mut f)?;
            f.flush().context("Zwischenspeicher nicht beschreibbar")?;
            drop(f);
            pruefe_objekt(&halb, studie, serie, objekt)?;
            let p = ziel.join(format!("{objekt}.dcm"));
            std::fs::rename(&halb, &p).context("Zwischenspeicher nicht beschreibbar")?;
            Ok(p)
        })();
        if erg.is_err() {
            let _ = std::fs::remove_file(&halb);
        }
        erg
    }
}

/// Liest mit, damit Abbruch und Höchstmenge sofort wirken
struct Gezaehlt<'a, R> {
    r: R,
    abbruch: &'a AtomicBool,
    bytes: &'a AtomicUsize,
}

impl<R: Read> Read for Gezaehlt<'_, R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if self.abbruch.load(Ordering::Relaxed) || crate::zwischenspeicher::endet() {
            return Err(std::io::Error::other(ABGEBROCHEN));
        }
        let n = self.r.read(b)?;
        if self.bytes.fetch_add(n, Ordering::Relaxed) > GRENZE_STUDIE {
            return Err(std::io::Error::other("Studie ist zu groß"));
        }
        Ok(n)
    }
}

/// Kommt wirklich das Verlangte? Fremde Bilder dürfen nie in dieser Studie erscheinen.
fn pruefe_objekt(p: &Path, studie: &str, serie: &str, objekt: &str) -> Result<()> {
    let mut kopf = [0; 132];
    std::fs::File::open(p)?.read_exact(&mut kopf).ok().filter(|_| &kopf[128..] == b"DICM").context("Antwort ist keine DICOM-Datei")?;
    let o = OpenFileOptions::new().read_until(t::PIXEL_DATA).open_file(p).context("DICOM-Datei nicht lesbar")?;
    let gleich = |tag, soll: &str| crate::tags::text(&o, tag).as_deref() == Some(soll);
    ensure!(
        gleich(t::STUDY_INSTANCE_UID, studie) && gleich(t::SERIES_INSTANCE_UID, serie) && gleich(t::SOP_INSTANCE_UID, objekt),
        "Der Server hat ein anderes Bild geliefert als verlangt"
    );
    Ok(())
}

/// „29.12.2026“, „20261229“ oder zwei davon mit „-“ → DICOM-Schreibweise
fn datumsbereich(s: &str) -> Result<String> {
    let eins = |s: &str| -> Result<String> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(String::new());
        }
        let teile: Vec<&str> = s.split('.').collect();
        let d = match teile[..] {
            [t, m, j] if j.len() == 4 => format!("{j}{m:0>2}{t:0>2}"),
            _ => s.to_string(),
        };
        let zahl = |r: std::ops::Range<usize>| d.get(r).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
        ensure!(
            d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) && (1..=12).contains(&zahl(4..6)) && (1..=31).contains(&zahl(6..8)),
            "Datum bitte als 29.12.2026 oder 01.12.2026-29.12.2026 eingeben"
        );
        Ok(d)
    };
    Ok(match s.split_once(['-', '–']) {
        Some((a, b)) => {
            let (a, b) = (eins(a)?, eins(b)?);
            ensure!(!(a.is_empty() && b.is_empty()) && (a.is_empty() || b.is_empty() || a <= b), "Datumsbereich ist leer");
            format!("{a}-{b}")
        }
        None => eins(s)?,
    })
}

/// Feld aus DICOM-JSON (PS3.18 F.2); mehrere Werte mit „\“ verbunden
fn feld(o: &Value, tag: dicom_core::Tag) -> String {
    let Some(w) = o[format!("{:04X}{:04X}", tag.0, tag.1)]["Value"].as_array() else { return String::new() };
    w.iter()
        .map(|v| match v {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            // Personennamen: lateinische Schreibweise, sonst eine der anderen
            Value::Object(m) => ["Alphabetic", "Ideographic", "Phonetic"]
                .iter()
                .filter_map(|k| Some(m.get(*k)?.as_str()?.trim()))
                .find(|n| !n.is_empty())
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\\")
}

/// Manche Server schreiben Zahlen als Text oder mit Nachkommastelle
fn anzahl(o: &Value, tag: dicom_core::Tag) -> Option<usize> {
    feld(o, tag).parse::<f64>().ok().filter(|n| *n >= 0.0 && *n < 1e9 && n.fract() == 0.0).map(|n| n as usize)
}

fn grenze_aus(art: &str) -> Option<String> {
    let i = art.to_ascii_lowercase().find("boundary=")? + 9;
    let r = &art[i..];
    let g = match r.strip_prefix('"') {
        Some(r) => r.split('"').next()?,
        None => r.split(';').next()?.trim(),
    };
    (!g.is_empty() && g.len() <= 200).then(|| g.to_string())
}

fn finde(d: &[u8], muster: &[u8], ab: usize) -> Option<usize> {
    d.get(ab..)?.windows(muster.len()).position(|w| w == muster).map(|i| i + ab)
}

/// Schreibt den einzigen Teil einer „multipart/related“-Antwort (RFC 2046) nach `ziel`; ohne `grenze` die ganze Antwort.
fn entpacke(quelle: &mut impl Read, grenze: Option<&str>, ziel: &mut impl Write) -> Result<()> {
    const BLOCK: usize = 256 << 10;
    let mut lies = |puffer: &mut Vec<u8>| -> Result<bool> {
        let alt = puffer.len();
        puffer.resize(alt + BLOCK, 0);
        let n = loop {
            match quelle.read(&mut puffer[alt..]) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                r => break r.context("Übertragung abgebrochen")?,
            }
        };
        puffer.truncate(alt + n);
        Ok(n > 0)
    };
    let platte = "Zwischenspeicher nicht beschreibbar";
    let Some(grenze) = grenze else {
        let mut p = Vec::new();
        while lies(&mut p)? {
            ziel.write_all(&p).context(platte)?;
            p.clear();
        }
        return Ok(());
    };
    let innen = format!("\r\n--{grenze}").into_bytes();
    // Der erste Trenner darf ohne Zeilenumbruch am Anfang stehen
    let mut p = b"\r\n".to_vec();
    let kopf = loop {
        if let Some(i) = finde(&p, &innen, 0)
            && let Some(k) = finde(&p, b"\r\n\r\n", i + innen.len())
        {
            ensure!(!p[i + innen.len()..].starts_with(b"--"), "Leere Antwort");
            // Ein Teil ohne Kopfzeilen beginnt sofort mit der Leerzeile
            break i + innen.len()..k + 4;
        }
        ensure!(p.len() < 1 << 20 && lies(&mut p)?, "Antwort beschädigt");
    };
    // Mit Längenangabe zählen: Bilddaten können den Trenner dann nicht vortäuschen
    let mut rest = inhaltslaenge(&p[kopf.clone()]);
    p.drain(..kopf.end);
    loop {
        if let Some(n) = &mut rest {
            let jetzt = p.len().min(*n);
            ziel.write_all(&p[..jetzt]).context(platte)?;
            p.drain(..jetzt);
            *n -= jetzt;
            if *n == 0 && p.len() >= innen.len() {
                ensure!(p.starts_with(&innen), "Längenangabe der Antwort stimmt nicht");
                break;
            }
        } else if let Some(i) = finde(&p, &innen, 0) {
            ziel.write_all(&p[..i]).context(platte)?;
            p.drain(..i);
            break;
        } else {
            // Der Trenner kann über zwei Blöcke verteilt sein
            let sicher = p.len().saturating_sub(innen.len() - 1);
            ziel.write_all(&p[..sicher]).context(platte)?;
            p.drain(..sicher);
        }
        ensure!(lies(&mut p)?, "Antwort unvollständig");
    }
    while p.len() < innen.len() + 2 && lies(&mut p)? {}
    ensure!(p[innen.len()..].starts_with(b"--"), "Unerwartete Zahl von Objekten in der Antwort");
    Ok(())
}

fn inhaltslaenge(kopf: &[u8]) -> Option<usize> {
    std::str::from_utf8(kopf).ok()?.lines().find_map(|z| {
        let (n, w) = z.split_once(':')?;
        n.trim().eq_ignore_ascii_case("content-length").then(|| w.trim().parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Liefert höchstens `n` Bytes auf einmal, damit Trenner über Blockgrenzen gehen
    struct Haeppchen<'a>(&'a [u8], usize);
    impl Read for Haeppchen<'_> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(self.0.len()).min(b.len());
            b[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn teil_einer_antwort() {
        for n in [1, 2, 3, 7, 1000] {
            let f = |d: &[u8], g: Option<&str>| {
                let mut z = Vec::new();
                entpacke(&mut Haeppchen(d, n), g, &mut z).ok().map(|_| z)
            };
            let g = |d: &[u8]| f(d, Some("G"));
            assert_eq!(g(b"--G\r\nContent-Type: application/dicom\r\n\r\nA\r\n-BC\r\n--G--\r\n").unwrap(), b"A\r\n-BC");
            // Der Inhalt enthält den Trenner selbst; die Längenangabe schützt davor
            assert_eq!(g(b"\r\n--G\r\nContent-Length: 9\r\n\r\nX\r\n--Gy\r\n\r\n--G--").unwrap(), b"X\r\n--Gy\r\n");
            assert_eq!(g(b"Vorspann\r\n--G\r\n\r\nA\r\n--G--").unwrap(), b"A");
            assert_eq!(f(b"ganz", None).unwrap(), b"ganz");
            for d in [
                &b"--G\r\n\r\nabgeschnitten"[..],
                b"--G\r\nContent-Length: 5\r\n\r\nabc\r\n--G--",
                b"--G\r\nContent-Length: 1\r\n\r\nabc\r\n--G--",
                b"--G\r\n\r\nA\r\n--G\r\n\r\nB\r\n--G--",
                b"--G\r\n\r\nA\r\n--G",
                b"--G--\r\n\r\n",
                b"",
                b"--G",
            ] {
                assert!(g(d).is_none(), "{}", String::from_utf8_lossy(d));
            }
        }
    }

    #[test]
    fn trennzeichen() {
        assert_eq!(grenze_aus("multipart/related; type=\"application/dicom\"; boundary=abc").unwrap(), "abc");
        assert_eq!(grenze_aus("multipart/related; Boundary=\"a b;c\"; x=1").unwrap(), "a b;c");
        assert_eq!(grenze_aus("application/dicom"), None);
    }

    #[test]
    fn kennungen() {
        assert!(uid("1.2.840.10008").is_ok());
        for x in ["", "1.2/../3", "..", "1..2", "abc", "1.2?x=1", &"1".repeat(65)] {
            assert!(uid(x).is_err(), "{x}");
        }
    }

    #[test]
    fn datum_fuer_die_suche() {
        let f = |s| datumsbereich(s).ok();
        assert_eq!(f("29.12.2026").unwrap(), "20261229");
        assert_eq!(f("1.2.2026 - 29.12.2026").unwrap(), "20260201-20261229");
        assert_eq!(f("20260101-").unwrap(), "20260101-");
        for x in ["gestern", "31.13.2026", "2026", "-", "02.01.2026-01.01.2026"] {
            assert!(f(x).is_none(), "{x}");
        }
    }

    #[test]
    fn verschluesselung_und_adresse() {
        let k = |u, erlaubt| Klient::neu(u, Some(("a", "b")), erlaubt).is_ok();
        assert!(k("https://pacs.example/dicom-web/", false));
        assert!(k("http://localhost:8042/dicom-web", false) && k("http://127.0.0.1/x", false) && k("http://[::1]:80", false));
        assert!(!k("http://192.168.1.2/dicom-web", false) && k("http://192.168.1.2/dicom-web", true));
        assert!(!k("http://localhost.example.org", false) && !k("http://127.0.0.1.example.org", false));
        assert!(!k("pacs.example", true) && !k("https://", true) && !k("https://a:b@pacs.example", true));
    }

    #[test]
    fn kodierungen() {
        // Beispiele aus RFC 4648
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|s| base64(s.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
        assert_eq!(prozent("Mü&r^A*"), "M%C3%BC%26r%5EA*");
    }

    #[test]
    fn personen_und_zahlen_aus_json() {
        let v: Value = serde_json::from_str(
            r#"{"00100010":{"vr":"PN","Value":[{"Alphabetic":"Muster^Erika"}]},"00201208":{"vr":"IS","Value":[7]},
                "00080061":{"vr":"CS","Value":["CT","PT"]},"00100020":{"vr":"LO"}}"#,
        )
        .unwrap();
        assert_eq!(feld(&v, t::PATIENT_NAME), "Muster^Erika");
        assert_eq!(anzahl(&v, t::NUMBER_OF_STUDY_RELATED_INSTANCES), Some(7));
        assert_eq!(anzahl(&v, t::NUMBER_OF_SERIES_RELATED_INSTANCES), None);
        let w: Value = serde_json::from_str(
            r#"{"00100010":{"Value":[{"Alphabetic":"","Ideographic":"山田^太郎"}]},"00201208":{"Value":[7.0]},"00201209":{"Value":["12"]}}"#,
        )
        .unwrap();
        assert_eq!(feld(&w, t::PATIENT_NAME), "山田^太郎");
        assert_eq!(anzahl(&w, t::NUMBER_OF_STUDY_RELATED_INSTANCES), Some(7));
        assert_eq!(anzahl(&w, t::NUMBER_OF_SERIES_RELATED_INSTANCES), Some(12));
        assert_eq!(feld(&v, t::MODALITIES_IN_STUDY), "CT\\PT");
        assert_eq!(feld(&v, t::PATIENT_ID), "");
    }
}
