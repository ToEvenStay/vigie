//! Sous Windows, ajoute l'icône, la version et le manifeste à l'exécutable.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=paquet/windows");
    if !cfg!(windows) || std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let rc = newest_rc().expect("rc.exe est introuvable : installez le SDK Windows");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("vigie.res");
    let numbers =
        ["MAJOR", "MINOR", "PATCH"].map(|n| std::env::var(format!("CARGO_PKG_VERSION_{n}")).unwrap());
    let status = Command::new(rc)
        .args(["/nologo", "/c65001"])
        .arg(format!("/dVERSION_NUMBERS={},0", numbers.join(",")))
        .arg(format!("/dVERSION_TEXT={}", numbers.join(".")))
        .arg("/fo")
        .arg(&out)
        .arg("paquet/windows/vigie.rc")
        .status()
        .unwrap();
    assert!(status.success(), "rc.exe a échoué");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn newest_rc() -> Option<PathBuf> {
    let kits = Path::new(&std::env::var_os("ProgramFiles(x86)")?).join(r"Windows Kits\10\bin");
    let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path().join(r"x64\rc.exe")))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop()
}
