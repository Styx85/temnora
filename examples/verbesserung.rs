//! Rechnet verbesserte Fassungen einer Serie, vergleicht sie mit dem Original und schreibt Schnitte als PGM.
//! Aufruf: verbesserung ORDNER ENDE_DER_SERIENKENNUNG ZIELORDNER. PET: SUV, CT: HU.
//! Der Zielordner bekommt Bilddaten der Aufnahme: nur einen eigenen, geschützten Ordner nehmen und danach leeren.
use anyhow::{Context, Result, bail};
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use temnora::petrauschen::{Art, gauss, verbessere};
use temnora::{modell, verbesserung, volumen::Volumen};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [ordner, kennung, ziel] = &a[..] else { bail!("Aufruf: verbesserung ORDNER ENDE_DER_SERIENKENNUNG ZIELORDNER") };
    #[cfg(unix)]
    anyhow::ensure!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(ziel)?.permissions()) & 0o077 == 0, "Der Zielordner ist für andere lesbar");
    let nie = AtomicBool::new(false);
    let (serien, _) = modell::lies_pfade(&[ordner.into()], &nie, |_, _| {});
    let s = serien.iter().find(|s| s.uid.ends_with(kennung.as_str())).context("Serie nicht gefunden")?;
    let v = Volumen::lade(s, &nie, |_, _| {})?;
    println!("masse {:?} schritt {:.3?}", v.masse, v.gitter.schritt);
    let (m, mm) = (v.masse, v.gitter.schritt);
    let bild = |name: String, b: usize, werte: Vec<f32>, [von, bis]: [f32; 2], dunkel: bool| -> Result<()> {
        let mut d = format!("P5 {b} {} 255\n", werte.len() / b).into_bytes();
        d.extend(werte.iter().map(|w| ((w - von) / (bis - von)).clamp(0.0, 1.0)).map(|x| ((if dunkel { 1.0 - x } else { x }) * 255.0) as u8));
        Ok(std::fs::write(format!("{ziel}/{name}.pgm"), d)?)
    };
    if v.einheit == "HU" {
        // Drei Schichten: Knochen und Weichteil
        let zeige = |name: &str, w: &[f32]| -> Result<()> {
            for z in [m[2] / 4, m[2] / 2, m[2] * 3 / 4] {
                let s = &w[z * m[0] * m[1]..(z + 1) * m[0] * m[1]];
                bild(format!("{z}-knochen-{name}"), m[0], s.to_vec(), [-300.0, 1200.0], false)?;
                bild(format!("{z}-weich-{name}"), m[0], s.to_vec(), [-160.0, 240.0], false)?;
            }
            Ok(())
        };
        zeige("original", &v.werte)?;
        zeige("kanten", &verbesserung::schaerfe(m, mm, &v.werte, &v.werte, &nie).context("abgebrochen")?)?;
        return Ok(());
    }
    let f = match &v.suv {
        Some(Ok(f)) => f,
        Some(Err(e)) => bail!("Kein SUV: {e}"),
        None => bail!("Weder CT noch PET"),
    };
    let suv: Vec<f32> = v.werte.iter().enumerate().map(|(i, w)| (*w as f64 * f[i / m[0] / m[1]]) as f32).collect();
    let spitzen = spitzen(m, mm, &suv);
    println!("{} Spitzen; Spalten: höchster Wert gegen Original, nach Höhe über der Umgebung", spitzen.len());
    let zeige = |name: &str, w: &[f32]| -> Result<()> {
        // Koronar: Schnitt durch die Mitte und etwas dahinter, dazu die Projektion
        let zeile = |y: usize, z: usize| &w[(z * m[1] + y) * m[0]..(z * m[1] + y + 1) * m[0]];
        for (k, y) in [m[1] * 45 / 100, m[1] * 55 / 100].into_iter().enumerate() {
            bild(format!("koronar{k}-{name}"), m[0], (0..m[2]).rev().flat_map(|z| zeile(y, z).to_vec()).collect(), [0.0, 5.0], true)?;
        }
        let mip = (0..m[2]).rev().flat_map(|z| (0..m[0]).map(move |x| (x, z))).map(|(x, z)| (0..m[1]).fold(0f32, |a, y| a.max(zeile(y, z)[x]))).collect();
        bild(format!("mip-{name}"), m[0], mip, [0.0, 7.0], true)?;
        let teile: Vec<String> = [(1.3, 1.6), (1.6, 2.0), (2.0, 3.0), (3.0, 5.0), (5.0, 1e9)]
            .iter()
            .map(|(a, b)| {
                let mut r: Vec<f32> = spitzen.iter().filter(|s| (*a..*b).contains(&(suv[s.0] / s.1))).map(|s| umkreis(m, s.0).fold(0f32, |a, i| a.max(w[i])) / suv[s.0]).collect();
                r.sort_by(f32::total_cmp);
                if r.is_empty() { "-".into() } else { format!("{a}x: {:.0} % (schwächstes Zehntel {:.0} %, n={})", r[r.len() / 2] * 100.0, r[r.len() / 10] * 100.0, r.len()) }
            })
            .collect();
        println!("{name:13} Streuung {:.1} %  {}", unruhe(m, &suv, w) * 100.0, teile.join("  "));
        Ok(())
    };
    zeige("original", &suv)?;
    zeige("gauss4", &gauss(m, mm, &suv, 4.0))?;
    zeige("gauss6", &gauss(m, mm, &suv, 6.0))?;
    for (name, art) in [("leicht", Art::LEICHT), ("stark", Art::STARK), ("schutz6", Art { schutz: Some([6.0, 10.0]), ..Art::STARK }), ("ungeschuetzt", Art { schutz: None, ..Art::STARK })] {
        let t = Instant::now();
        let w = verbessere(m, mm, &suv, art, &nie, |_| ()).context("abgebrochen")?;
        println!("{name}: {:.1} s", t.elapsed().as_secs_f64());
        zeige(name, &w)?;
    }
    Ok(())
}

/// Der Punkt und seine 26 Nachbarn
fn umkreis([b, h, _]: [usize; 3], i: usize) -> impl Iterator<Item = usize> {
    (0..27).map(move |k| i + k % 3 + k / 3 % 3 * b + k / 9 * b * h - 1 - b - b * h)
}

/// Örtliche Spitzen über SUV 1,5 und der Median ihrer Umgebung (12 bis 20 mm)
fn spitzen(m: [usize; 3], mm: [f64; 3], w: &[f32]) -> Vec<(usize, f32)> {
    let r = mm.map(|s| (20.0 / s) as usize + 1);
    let mut aus = Vec::new();
    for z in r[2]..m[2].saturating_sub(r[2]) {
        for y in r[1]..m[1].saturating_sub(r[1]) {
            for x in r[0]..m[0].saturating_sub(r[0]) {
                let i = (z * m[1] + y) * m[0] + x;
                if w[i] < 1.5 || umkreis(m, i).any(|j| w[j] > w[i]) {
                    continue;
                }
                let mut ring = Vec::new();
                for (zz, yy, xx) in (z - r[2]..=z + r[2]).flat_map(|z| (y - r[1]..=y + r[1]).flat_map(move |y| (x - r[0]..=x + r[0]).map(move |x| (z, y, x)))) {
                    let d = [(xx, x), (yy, y), (zz, z)].iter().zip(mm).map(|((a, b), s)| ((*a as f64 - *b as f64) * s).powi(2)).sum::<f64>().sqrt();
                    let q = w[(zz * m[1] + yy) * m[0] + xx];
                    if (12.0..=20.0).contains(&d) && q > 0.2 {
                        ring.push(q);
                    }
                }
                if ring.len() > 20 {
                    let k = ring.len() / 2;
                    aus.push((i, *ring.select_nth_unstable_by(k, f32::total_cmp).1));
                }
            }
        }
    }
    aus
}

/// Relative Streuung in den ruhigsten Würfeln aus 6 Punkten Kantenlänge mit SUV über 0,5: Median des ruhigsten Viertels,
/// ausgewählt im Original
fn unruhe(m: [usize; 3], original: &[f32], w: &[f32]) -> f32 {
    let streuung = |v: &[f32], x: usize, y: usize, z: usize| {
        let p: Vec<f32> = (0..216).map(|k| v[((z + k / 36) * m[1] + y + k / 6 % 6) * m[0] + x + k % 6]).collect();
        let mittel = p.iter().sum::<f32>() / 216.0;
        (mittel, (p.iter().map(|q| (q - mittel).powi(2)).sum::<f32>() / 216.0).sqrt() / mittel)
    };
    let mut l: Vec<(f32, f32)> = Vec::new();
    for (z, y, x) in (0..m[2] - 5).step_by(6).flat_map(|z| (0..m[1] - 5).step_by(6).flat_map(move |y| (0..m[0] - 5).step_by(6).map(move |x| (z, y, x)))) {
        let (mittel, s) = streuung(original, x, y, z);
        if mittel > 0.5 {
            l.push((s, streuung(w, x, y, z).1));
        }
    }
    l.sort_by(|a, b| a.0.total_cmp(&b.0));
    l.truncate(l.len() / 4);
    l.sort_by(|a, b| a.1.total_cmp(&b.1));
    l.get(l.len() / 2).map_or(f32::NAN, |x| x.1)
}
