//! Vigie : voir, ouvrir et arrêter les serveurs de développement en cours.
//!
//! `scan`, `launch`, `board`, `actions` et `lang` sont communs. Le reste existe en deux versions,
//! dans `mac/` et `windows/`, avec les mêmes fonctions.

// Sans cela, Windows ouvrirait une console à côté de la fenêtre.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod actions;
#[cfg_attr(target_os = "macos", path = "mac/app.rs")]
#[cfg_attr(windows, path = "windows/app.rs")]
mod app;
mod board;
#[cfg(target_os = "macos")]
#[path = "mac/dock.rs"]
mod dock;
mod lang;
mod launch;
#[cfg_attr(target_os = "macos", path = "mac/login.rs")]
#[cfg_attr(windows, path = "windows/login.rs")]
mod login;
#[cfg(target_os = "macos")]
#[path = "mac/menu.rs"]
mod menu;
mod scan;
#[cfg_attr(target_os = "macos", path = "mac/sys.rs")]
#[cfg_attr(windows, path = "windows/sys.rs")]
mod sys;
#[cfg(target_os = "macos")]
#[path = "mac/window.rs"]
mod window;

use lang::t;

fn main() {
    #[cfg(windows)]
    sys::attach_console();
    match std::env::args().nth(1).as_deref() {
        Some("--list" | "--liste") => list(),
        Some("--version" | "-V") => println!("vigie {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "--aide" | "-h") => {
            println!("vigie          {}", t("ouvre l'application", "open the app"));
            println!("vigie --list   {}", t("liste les serveurs ici", "list servers here"));
        }
        _ => app::run(),
    }
}

fn list() {
    let servers = scan::scan(&scan::listening());
    for s in &servers {
        let ports: Vec<String> = s.ports.iter().map(scan::Port::address).collect();
        println!("{:<20} {:<32} {}", s.project, ports.join(", "), s.summary());
    }
    println!("{}", lang::count(servers.len()));
}
