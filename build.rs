use std::path::Path;
use std::process::Command;

fn git(argumente: &[&str]) -> Option<String> {
    // Ein Git-Hook setzt diese auf ein womöglich fremdes Repo
    let a = Command::new("git")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .arg("--no-optional-locks")
        .args(argumente)
        .output()
        .ok()?;
    a.status.success().then(|| String::from_utf8_lossy(&a.stdout).trim().to_string())
}

/// Kurzer Commit mit „+“ bei offenen Änderungen und Datum des Commits (JJJJ-MM-TT). None in einem Quellarchiv, auch wenn
/// es in einem fremden Git-Ordner liegt.
fn stand() -> Option<(String, String)> {
    if !git(&["rev-parse", "--show-prefix"])?.is_empty() {
        return None;
    }
    git(&["ls-files", "--error-unmatch", "build.rs"])?;
    let s = git(&["log", "-1", "--no-show-signature", "--abbrev=8", "--format=%h %cs"])?;
    let (commit, datum) = s.split_once(' ')?;
    let offen = !git(&["status", "--porcelain"])?.is_empty();
    Some((format!("{commit}{}", if offen { "+" } else { "" }), datum.to_string()))
}

fn main() {
    glib_build_tools::compile_resources(&["data"], "data/temnora.gresource.xml", "temnora.gresource");
    let (commit, datum) = stand().unwrap_or_default();
    println!("cargo::rustc-env=TEMNORA_COMMIT={commit}");
    println!("cargo::rustc-env=TEMNORA_DATUM={datum}");
    // Nur nennen, was es gibt: Ein fehlender Pfad ließe jedes Mal neu bauen
    let mut pfade: Vec<String> = ["build.rs", "src", "data", "Cargo.toml", "Cargo.lock"].map(String::from).into();
    // Git fragen, wo es seinen Stand ablegt: In einem weiteren Arbeitsbaum liegt er woanders
    let zweig = git(&["symbolic-ref", "-q", "HEAD"]);
    for p in ["HEAD", "logs/HEAD", "packed-refs"].into_iter().chain(zweig.as_deref()) {
        pfade.extend(git(&["rev-parse", "--git-path", p]));
    }
    for p in pfade {
        if Path::new(&p).exists() {
            println!("cargo::rerun-if-changed={p}");
        }
    }
}
