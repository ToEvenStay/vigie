//! Vigie : voir, ouvrir et arrêter les serveurs de développement en cours.

mod actions;
mod app;
mod lang;
mod login;
mod menu;
mod scan;
mod sys;
mod window;

use lang::t;

fn main() {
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
    let servers = scan::scan();
    for s in &servers {
        let ports: Vec<String> = s.ports.iter().map(scan::Port::address).collect();
        println!("{:<20} {:<32} {} · {}", s.project, ports.join(", "), app::details(s), app::uptime(s));
    }
    println!("{}", lang::count(servers.len()));
}
