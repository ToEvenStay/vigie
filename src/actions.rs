//! Arrêter un serveur et trouver son URL. Ces fonctions peuvent attendre :
//! l'interface les appelle hors du thread principal.

use crate::lang::t;
use crate::scan::{Port, Server};
use crate::sys::{self, Proc};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Temps laissé au serveur pour se fermer proprement avant d'être forcé.
const GRACE: Duration = Duration::from_secs(3);

/// Arrête le serveur, son lanceur et tous leurs enfants. Renvoie de quoi le
/// relancer, si sa commande est connue.
pub fn stop(server: &Server) -> Result<Option<Stopped>, String> {
    // Le lanceur a pu disparaître depuis le dernier scan : on vise alors le serveur.
    let root = if alive(&server.stop) { server.stop } else { server.main };
    let stopped = Stopped::new(server, root);
    stop_tree(root, GRACE)?;
    Ok(stopped)
}

/// Un serveur arrêté depuis Vigie, que le menu propose de relancer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// `boutique · Vite`
    pub name: String,
    dir: PathBuf,
    command: Vec<String>,
}

impl Stopped {
    const KEPT: usize = 5;

    fn new(server: &Server, root: Proc) -> Option<Stopped> {
        let dir = sys::cwd(root.pid)?;
        let command = runnable(sys::args(root.pid), &dir)?;
        Some(Stopped { name: format!("{} · {}", server.project, server.kind), dir, command })
    }

    /// Relance la commande dans un terminal, où l'on voit ses messages.
    pub fn start(&self) -> Result<(), String> {
        if self.dir.is_dir() && sys::run_in_terminal(&self.dir, &self.command) {
            return Ok(());
        }
        Err(format!("{} {}", t("Impossible de relancer", "Could not restart"), self.name))
    }

    /// Ajoute en tête, sans doublon, et oublie les plus anciens.
    pub fn remember(self, list: &mut Vec<Stopped>) {
        list.retain(|s| *s != self);
        list.insert(0, self);
        list.truncate(Self::KEPT);
    }
}

/// La commande telle qu'on peut la relancer, ou rien si elle est illisible.
fn runnable(mut args: Vec<String>, dir: &Path) -> Option<Vec<String>> {
    // Un programme peut remplacer sa commande par un titre. Celui de npm est
    // une commande valable ; `next-server (v16)`, par exemple, n'en est pas une.
    if args.first()?.contains(' ') && !Path::new(&args[0]).is_file() {
        args = args[0].split_whitespace().map(str::to_owned).collect();
        if args.first()? != "npm" {
            return None;
        }
        // npm retire du titre ses propres options et le `--` : ce qui reste est pour le script.
        if let Some(i) = args.iter().position(|a| a.starts_with('-')) {
            args.insert(i, "--".into());
        }
    }
    // `python` désigne celui de l'environnement virtuel, inactif dans un nouveau terminal.
    if !args[0].contains(['/', '\\']) {
        let bin = if cfg!(windows) { "Scripts" } else { "bin" };
        let name = if cfg!(windows) && !args[0].ends_with(".exe") {
            args[0].clone() + ".exe"
        } else {
            args[0].clone()
        };
        let local = [".venv", "venv"].iter().map(|v| dir.join(v).join(bin).join(&name)).find(|p| p.is_file());
        if let Some(path) = local {
            args[0] = path.to_string_lossy().into_owned();
        }
    }
    Some(args)
}

fn stop_tree(root: Proc, grace: Duration) -> Result<(), String> {
    if !alive(&root) {
        return Ok(());
    }
    let mut targets = tree(root);
    for p in &targets {
        end(p, false);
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
        end(p, true);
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
    found.retain(|p| p.pid != sys::own_pid());
    found
}

/// Vrai si c'est bien le même processus, pas un autre ayant repris son pid.
fn alive(p: &Proc) -> bool {
    sys::proc_info(p.pid).is_some_and(|now| now.started_us == p.started_us)
}

fn end(p: &Proc, force: bool) {
    if alive(p) {
        sys::end(p.pid, force);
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
        Err(e) => matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted),
    }
}

/// Ouvre une URL ou un dossier avec l'application par défaut.
pub fn open(target: &std::ffi::OsStr) -> Result<(), String> {
    if sys::open(target) {
        return Ok(());
    }
    Err(format!("{} {}", t("Impossible d'ouvrir", "Could not open"), target.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::process::{Child, Command, Stdio};

    fn run(program: &str, args: &[&str]) -> (Child, Proc) {
        let child = Command::new(program).args(args).stdout(Stdio::null()).spawn().unwrap();
        sleep(Duration::from_millis(if cfg!(windows) { 1500 } else { 200 }));
        let proc = sys::proc_info(child.id() as sys::Pid).unwrap();
        (child, proc)
    }

    /// Un lanceur, un intermédiaire et une commande qui dure.
    fn three_levels() -> (Child, Proc) {
        if cfg!(windows) {
            run("cmd", &["/c", "cmd /c ping -n 60 127.0.0.1"])
        } else {
            run("/bin/sh", &["-c", "sh -c 'sleep 60 & wait' & wait"])
        }
    }

    #[test]
    fn arrete_tout_l_arbre() {
        let (mut child, root) = three_levels();
        let procs = tree(root);
        assert!(procs.len() >= 3, "{procs:?}");
        stop_tree(root, GRACE).unwrap();
        assert!(!procs.iter().any(alive));
        child.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn force_un_serveur_qui_ignore_l_arret() {
        let (mut child, root) = run("/bin/sh", &["-c", "trap '' TERM; while :; do sleep 1; done"]);
        stop_tree(root, Duration::from_millis(300)).unwrap();
        assert!(!alive(&root));
        child.wait().unwrap();
    }

    #[test]
    fn ne_touche_pas_un_pid_reutilise() {
        let (mut child, root) = three_levels();
        let stale = Proc { started_us: root.started_us - 1, ..root };
        stop_tree(stale, GRACE).unwrap();
        assert!(alive(&root));
        stop_tree(root, GRACE).unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn retrouve_une_commande_a_relancer() {
        let of = |args: &[&str]| {
            let args = args.iter().map(|a| a.to_string()).collect();
            runnable(args, Path::new("/")).map(|a| a.join("|"))
        };
        assert_eq!(of(&["node", "a b.js", "--x"]).unwrap(), "node|a b.js|--x");
        assert_eq!(of(&["npm run dev", "", ""]).unwrap(), "npm|run|dev");
        assert_eq!(of(&["npm run dev --port 3001", ""]).unwrap(), "npm|run|dev|--|--port|3001");
        assert_eq!(of(&["next-server (v16.1.0)", ""]), None);
        assert_eq!(of(&[]), None);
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
