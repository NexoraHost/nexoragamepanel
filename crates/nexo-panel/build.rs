// Neu baue, wenn sich Migrationen, Gems oder Themes ändern – alles wird zur Compile-Zeit eingebettet.
use std::{fmt::Write, path::PathBuf};

/// Bettet alle `.json`-Dateien eines Ordners als `(Dateiname ohne Endung, Inhalt)` ein.
fn embed(folder: &str, var: &str, out_file: &str, doc: &str) {
    println!("cargo:rerun-if-changed=../../{folder}");
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(folder).canonicalize().unwrap_or_else(|_| panic!("Ordner {folder}/ fehlt"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).expect("Ordner lesen").filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let mut out = format!("/// {doc}\npub static {var}: &[(&str, &str)] = &[\n");
    for f in files {
        println!("cargo:rerun-if-changed={}", f.display());
        let id = f.file_stem().unwrap().to_string_lossy().to_string();
        writeln!(out, "    ({id:?}, include_str!({:?})),", f.display().to_string()).unwrap();
    }
    out.push_str("];\n");
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR").unwrap()).join(out_file), out).unwrap();
}

fn main() {
    println!("cargo:rerun-if-changed=../../migrations/panel");
    embed("gems", "BUNDLED", "gems.rs", "Mitgelieferte Gems (Ordner `gems/`): (Kennung, Inhalt).");
    embed("themes", "THEMES", "themes.rs", "Mitgelieferte Designs (Ordner `themes/`): (Kennung, Inhalt).");
}
