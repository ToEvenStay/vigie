//! Vigie : voir, ouvrir et arrêter les serveurs de développement en cours.

mod actions;
mod app;
mod menu;
mod scan;
mod sys;
mod window;

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--liste") => list(),
        Some("--aide" | "--help" | "-h") => {
            println!(
                "vigie           ouvre l'application\nvigie --liste   liste les serveurs dans le terminal"
            );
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
    println!("{}", app::count_label(servers.len()));
}
