//! Textes en français ou en anglais, selon la langue de macOS.

use objc2_foundation::NSLocale;
use std::sync::OnceLock;

pub fn french() -> bool {
    static FRENCH: OnceLock<bool> = OnceLock::new();
    *FRENCH.get_or_init(|| {
        NSLocale::preferredLanguages().firstObject().is_some_and(|l| l.to_string().starts_with("fr"))
    })
}

pub fn t<'a>(fr: &'a str, en: &'a str) -> &'a str {
    if french() { fr } else { en }
}

pub fn count(n: usize) -> String {
    match (french(), n) {
        (true, 0) => "Aucun serveur en cours".into(),
        (true, 1) => "1 serveur en cours".into(),
        (true, n) => format!("{n} serveurs en cours"),
        (false, 0) => "No servers running".into(),
        (false, 1) => "1 server running".into(),
        (false, n) => format!("{n} servers running"),
    }
}

pub fn uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    match (french(), d, h, m) {
        (true, 0, 0, 0) => "à l'instant".into(),
        (true, 0, 0, m) => format!("depuis {m} min"),
        (true, 0, h, m) => format!("depuis {h} h {m:02}"),
        (true, d, h, _) => format!("depuis {d} j {h} h"),
        (false, 0, 0, 0) => "just started".into(),
        (false, 0, 0, m) => format!("up {m} min"),
        (false, 0, h, m) => format!("up {h} h {m:02}"),
        (false, d, h, _) => format!("up {d} d {h} h"),
    }
}
