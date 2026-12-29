use std::path::Path;
use std::process::Command;

fn git(argumente: &[&str]) -> Option<String> {
    let a = Command::new("git").arg("--no-optional-locks").args(argumente).output().ok()?;
    a.status.success().then(|| String::from_utf8_lossy(&a.stdout).trim().to_string())
}

/// Kurzer Commit mit „+“ bei offenen Änderungen und Datum des Commits (JJJJ-MM-TT). None in einem Quellarchiv, auch wenn
/// es in einem fremden Git-Ordner liegt.
fn stand() -> Option<(String, String)> {
    if !git(&["rev-parse", "--show-prefix"])?.is_empty() {
        return None;
    }
    let s = git(&["log", "-1", "--abbrev=8", "--format=%h %cs"])?;
    let (commit, datum) = s.split_once(' ')?;
    let offen = !git(&["status", "--porcelain"])?.is_empty();
    Some((format!("{commit}{}", if offen { "+" } else { "" }), datum.to_string()))
}

fn main() {
    glib_build_tools::compile_resources(&["data"], "data/tomela.gresource.xml", "tomela.gresource");
    let (commit, datum) = stand().unwrap_or_default();
    println!("cargo::rustc-env=TOMELA_COMMIT={commit}");
    println!("cargo::rustc-env=TOMELA_DATUM={datum}");
    // Nur nennen, was es gibt: Ein fehlender Pfad ließe jedes Mal neu bauen
    for p in ["build.rs", "src", "data", "Cargo.toml", "Cargo.lock", ".git/HEAD", ".git/logs/HEAD"] {
        if Path::new(p).exists() {
            println!("cargo::rerun-if-changed={p}");
        }
    }
}
