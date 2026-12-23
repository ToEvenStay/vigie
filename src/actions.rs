//! Arrêter un serveur et trouver son URL. Ces fonctions peuvent attendre :
//! l'interface les appelle hors du thread principal.

use crate::lang::t;
use crate::scan::{Port, Server};
use crate::sys::{self, Proc};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Temps laissé au serveur pour se fermer proprement avant d'être forcé.
const GRACE: Duration = Duration::from_secs(3);

/// Arrête le serveur, son lanceur et tous leurs enfants.
pub fn stop(server: &Server) -> Result<(), String> {
    // Le lanceur a pu disparaître depuis le dernier scan : on vise alors le serveur.
    let root = if alive(&server.stop) { server.stop } else { server.main };
    stop_tree(root, GRACE)
}

fn stop_tree(root: Proc, grace: Duration) -> Result<(), String> {
    if !alive(&root) {
        return Ok(());
    }
    let mut targets = tree(root);
    for p in &targets {
        signal(p, libc::SIGTERM);
    }
    if wait_until_dead(&targets, grace) {
        return Ok(());
    }
    // Des enfants ont pu naître pendant l'arrêt : on les ajoute s'ils tiennent encore à un survivant.
    targets.retain(alive);
    for p in targets.clone() {
        targets.extend(tree(p).into_iter().skip(1));
    }
    for p in &targets {
        signal(p, libc::SIGKILL);
    }
    if wait_until_dead(&targets, Duration::from_secs(1)) {
        return Ok(());
    }
    let left: Vec<String> = targets.iter().filter(|p| alive(p)).map(|p| p.pid.to_string()).collect();
    Err(format!("{} {}", t("Processus toujours actifs :", "Processes still running:"), left.join(", ")))
}

/// La racine puis tous ses descendants, sans jamais inclure Vigie.
fn tree(root: Proc) -> Vec<Proc> {
    let all = sys::user_procs();
    let mut found = vec![root];
    let mut i = 0;
    while i < found.len() {
        let parent = found[i].pid;
        for p in all.iter().filter(|p| p.ppid == parent) {
            if !found.contains(p) {
                found.push(*p);
            }
        }
        i += 1;
    }
    found.retain(|p| p.pid as u32 != std::process::id());
    found
}

/// Vrai si c'est bien le même processus, pas un autre ayant repris son pid.
fn alive(p: &Proc) -> bool {
    sys::proc_info(p.pid).is_some_and(|now| now.started_us == p.started_us)
}

fn signal(p: &Proc, signal: libc::c_int) {
    if alive(p) {
        // SAFETY: simple envoi de signal ; `pid` est strictement positif.
        unsafe { libc::kill(p.pid, signal) };
    }
}

fn wait_until_dead(procs: &[Proc], limit: Duration) -> bool {
    let start = Instant::now();
    while procs.iter().any(alive) {
        if start.elapsed() > limit {
            return false;
        }
        sleep(Duration::from_millis(50));
    }
    true
}

/// `http://localhost:3000`, `https://…` si le serveur parle TLS, ou
/// `localhost:5432` pour une base de données.
pub fn url(port: &Port, web: bool) -> String {
    let address = port.address();
    if !web {
        return address;
    }
    let scheme = if speaks_tls(port) { "https" } else { "http" };
    format!("{scheme}://{address}")
}

/// Envoie une requête HTTP en clair. Un serveur HTTP répond toujours quelque
/// chose ; un serveur TLS renvoie une alerte (0x15) ou coupe sans un mot.
fn speaks_tls(port: &Port) -> bool {
    let host = port.host.trim_matches(['[', ']']);
    let Ok(addrs) = (host, port.number).to_socket_addrs() else {
        return false;
    };
    let timeout = Duration::from_millis(500);
    let Some(mut stream) = addrs.into_iter().find_map(|a| TcpStream::connect_timeout(&a, timeout).ok())
    else {
        return false;
    };
    let request = format!("HEAD / HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", port.address());
    let _ = stream.set_read_timeout(Some(timeout));
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut first = [0u8; 1];
    match stream.read(&mut first) {
        Ok(0) => true,
        Ok(_) => first[0] == 0x15,
        Err(e) => e.kind() == std::io::ErrorKind::ConnectionReset,
    }
}

/// Ouvre une URL ou un dossier avec l'application par défaut.
pub fn open(target: &std::ffi::OsStr) -> Result<(), String> {
    match Command::new("/usr/bin/open").arg(target).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!(
            "{} {}",
            t("macOS n'a pas pu ouvrir", "macOS could not open"),
            target.to_string_lossy()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::process::{Child, Stdio};

    fn sh(script: &str) -> (Child, Proc) {
        let child = Command::new("/bin/sh").args(["-c", script]).stdout(Stdio::null()).spawn().unwrap();
        sleep(Duration::from_millis(200));
        let proc = sys::proc_info(child.id() as i32).unwrap();
        (child, proc)
    }

    #[test]
    fn arrete_tout_l_arbre() {
        let (mut child, root) = sh("sh -c 'sleep 60 & wait' & wait");
        let procs = tree(root);
        assert!(procs.len() >= 3, "{procs:?}");
        stop_tree(root, GRACE).unwrap();
        assert!(!procs.iter().any(alive));
        child.wait().unwrap();
    }

    #[test]
    fn force_un_serveur_qui_ignore_l_arret() {
        let (mut child, root) = sh("trap '' TERM; while :; do sleep 1; done");
        stop_tree(root, Duration::from_millis(300)).unwrap();
        assert!(!alive(&root));
        child.wait().unwrap();
    }

    #[test]
    fn ne_touche_pas_un_pid_reutilise() {
        let (mut child, root) = sh("exec sleep 60");
        let stale = Proc { started_us: root.started_us - 1, ..root };
        stop_tree(stale, GRACE).unwrap();
        assert!(alive(&root));
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn distingue_http_et_https() {
        let answer = |reply: &'static [u8]| {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = Port { number: l.local_addr().unwrap().port(), host: "127.0.0.1".into() };
            std::thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                let _ = s.read(&mut [0; 512]);
                let _ = s.write_all(reply);
            });
            url(&port, true)
        };
        assert!(answer(b"HTTP/1.1 200 OK\r\n\r\n").starts_with("http://"));
        assert!(answer(&[0x15, 3, 3]).starts_with("https://"));
        assert!(answer(b"").starts_with("https://"));
    }
}
