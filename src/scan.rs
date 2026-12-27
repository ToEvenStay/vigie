//! Repère les serveurs de développement parmi les processus qui écoutent.

use crate::lang;
use crate::launch::Key;
use crate::sys::{self, Listener, Pid, Proc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Début de la plage des ports attribués au hasard par le système.
const EPHEMERAL: u16 = 49152;

/// Fichiers qui signalent la racine d'un projet.
const MARKERS: &[&str] = &[
    "package.json",
    "deno.json",
    "Cargo.toml",
    "pyproject.toml",
    "requirements.txt",
    "manage.py",
    "go.mod",
    "Gemfile",
    "composer.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "mix.exs",
    "Package.swift",
    ".git",
];

/// Interpréteurs avec lesquels on lance couramment un serveur de dev.
const RUNTIMES: &[&str] = &[
    "node", "bun", "deno", "python", "ruby", "php", "java", "beam.smp", "workerd", "hugo", "caddy", "nginx",
    "dotnet",
];

/// Bases de données : affichées, mais sans page à ouvrir dans le navigateur.
const DATABASES: &[(&str, &str)] = &[
    ("postgres", "PostgreSQL"),
    ("memurai", "Redis"),
    ("redis-server", "Redis"),
    ("valkey-server", "Valkey"),
    ("mysqld", "MySQL"),
    ("mariadbd", "MariaDB"),
    ("mongod", "MongoDB"),
];

/// Outils qui écoutent depuis un dossier de projet sans être un serveur de dev.
/// On ne les affiche pas, et surtout on ne remonte jamais jusqu'à eux pour les arrêter.
const NOT_SERVERS: &[&str] = &[
    "adb",
    "claude",
    "codex",
    "gemini",
    "opencode",
    "copilot",
    "aider",
    "watchman",
    "tsserver",
    "ssh",
    "vigie",
    "rust-analyzer",
    "gopls",
];

/// Lanceurs reconnus au-dessus d'un serveur (`npm run dev`, `turbo`, etc.).
const RUNNERS: &[&str] = &[
    "npm",
    "npx",
    // Sous Windows, le processus garde le nom du script.
    "npm-cli",
    "npx-cli",
    "pnpm",
    "pnpx",
    "yarn",
    "yarnpkg",
    "bun",
    "bunx",
    "nodemon",
    "tsx",
    "ts-node",
    "turbo",
    "nx",
    "concurrently",
    "foreman",
    "overmind",
    "cargo",
    "cargo-watch",
    "uv",
    "poetry",
    "make",
    "just",
    "air",
];

/// Motif dans la commande → nom affiché. Le premier trouvé gagne.
const FRAMEWORKS: &[(&str, &str)] = &[
    ("next", "Next.js"),
    ("next-server", "Next.js"),
    ("nuxt", "Nuxt"),
    ("nuxi", "Nuxt"),
    ("astro", "Astro"),
    ("storybook", "Storybook"),
    ("expo", "Expo"),
    ("metro", "Metro"),
    ("react-router", "React Router"),
    ("remix", "Remix"),
    ("ng", "Angular"),
    ("react-scripts", "Create React App"),
    ("gatsby", "Gatsby"),
    ("eleventy", "Eleventy"),
    ("vite", "Vite"),
    ("vite.js", "Vite"),
    ("webpack", "webpack"),
    ("webpack-dev-server", "webpack"),
    ("parcel", "Parcel"),
    ("wrangler", "Wrangler"),
    ("wrangler.js", "Wrangler"),
    ("cf", "Cloudflare"),
    ("workerd", "Cloudflare Workers"),
    ("manage.py", "Django"),
    ("flask", "Flask"),
    ("uvicorn", "Uvicorn"),
    ("gunicorn", "Gunicorn"),
    ("http.server", "Python HTTP"),
    ("streamlit", "Streamlit"),
    ("jupyter", "Jupyter"),
    ("jupyter-lab", "Jupyter"),
    ("rails", "Rails"),
    ("puma", "Puma"),
    ("jekyll", "Jekyll"),
    ("artisan", "Laravel"),
    ("http-server", "http-server"),
    ("serve", "serve"),
    ("hugo", "Hugo"),
    ("nodemon", "Node.js"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// Processus principal, qui identifie le serveur dans l'interface.
    pub main: Proc,
    /// Sommet de l'arbre à arrêter : le lanceur s'il existe, sinon `main`.
    pub stop: Proc,
    pub project: String,
    /// Sous-dossier du dépôt et branche Git, s'il y en a.
    pub subdir: Option<String>,
    pub branch: Option<String>,
    pub kind: String,
    pub dir: PathBuf,
    /// Le port principal vient en premier.
    pub ports: Vec<Port>,
    pub web: bool,
    /// Mémoire du serveur, de son lanceur et de leurs enfants, en Mo.
    pub memory: u64,
    /// Dossier et commande de `stop`.
    pub launch_dir: PathBuf,
    pub args: Vec<String>,
    /// Le serveur puis tous ses lanceurs, même partagés : ce qui a pu le démarrer.
    pub chain: Vec<Key>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub number: u16,
    /// Hôte à mettre dans l'URL.
    pub host: String,
}

impl Port {
    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.number)
    }
}

impl Server {
    /// `Vite · main · apps/web`
    pub fn details(&self) -> String {
        let parts = [Some(&self.kind), self.branch.as_ref(), self.subdir.as_ref()];
        parts.into_iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" · ")
    }

    /// `Vite · main · 180 Mo · depuis 2 h 14`
    pub fn summary(&self) -> String {
        format!("{} · {} · {}", self.details(), lang::memory(self.memory), self.uptime())
    }

    pub fn uptime(&self) -> String {
        lang::uptime(now_secs().saturating_sub(self.main.started_us / 1_000_000))
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

struct Candidate {
    proc: Proc,
    exe: String,
    args: Vec<String>,
    cwd: PathBuf,
    listeners: Vec<Listener>,
}

/// Qui écoute, et où. Bien moins coûteux qu'un scan : tant que rien n'y change,
/// le nombre de serveurs ne change pas non plus.
pub type Listening = Vec<(Pid, Listener)>;

pub fn listening() -> Listening {
    let mut found = sys::listening(may_be_server);
    found.sort();
    found.dedup();
    found
}

pub fn scan(listening: &Listening) -> Vec<Server> {
    let home = std::env::home_dir().unwrap_or_default();
    let procs: HashMap<Pid, Proc> = sys::user_procs().into_iter().map(|p| (p.pid, p)).collect();

    let mut listeners: HashMap<Pid, Vec<Listener>> = HashMap::new();
    for &(pid, listener) in listening {
        listeners.entry(pid).or_default().push(listener);
    }
    let candidates: HashMap<Pid, Candidate> = listeners
        .into_iter()
        .filter_map(|(pid, listeners)| Some((pid, candidate(*procs.get(&pid)?, listeners, &home)?)))
        .collect();

    // Un serveur et ses enfants (vite → workerd) ne forment qu'une seule ligne.
    let mut groups: BTreeMap<Pid, Vec<Pid>> = BTreeMap::new();
    for &pid in candidates.keys() {
        let top =
            ancestors(pid, &procs).filter(|p| candidates.contains_key(&p.pid)).last().map_or(pid, |p| p.pid);
        groups.entry(top).or_default().push(pid);
    }

    let mut servers: Vec<Server> = groups
        .iter()
        .map(|(top, members)| {
            let c = &candidates[top];
            let listeners = members.iter().flat_map(|m| candidates[m].listeners.iter().copied());
            let project = Project::find(&c.cwd, &home);
            let database = database(&c.exe);
            let Origin { stop, launch_dir, args, chain } = origin(c, &procs, &groups, &home);
            let tree = procs
                .keys()
                .filter(|&&pid| pid == stop.pid || ancestors(pid, &procs).any(|p| p.pid == stop.pid));
            Server {
                main: c.proc,
                stop,
                memory: tree.map(|&pid| sys::memory(pid)).sum::<u64>() / (1024 * 1024),
                kind: database.map_or_else(|| framework(&c.exe, &c.args), str::to_owned),
                web: database.is_none(),
                ports: pick_ports(listeners.collect(), &c.args),
                project: project.name,
                subdir: project.subdir,
                branch: project.branch,
                dir: c.cwd.clone(),
                launch_dir,
                args,
                chain,
            }
        })
        .collect();

    disambiguate_hosts(&mut servers, &candidates, &groups);
    // Les nouveaux arrivent en bas : aucun ne décale les autres au moment du clic.
    servers.sort_by_key(|s| (s.main.started_us, s.main.pid));
    servers
}

/// Garde la mémoire déjà affichée tant qu'elle n'a pas nettement changé : la
/// liste ne bouge pas à chaque scan pour quelques mégaoctets.
pub fn steady_memory(old: &[Server], new: &mut [Server]) {
    for server in new {
        if let Some(before) = old.iter().find(|s| s.main == server.main)
            && before.memory.abs_diff(server.memory) <= (before.memory / 10).max(10)
        {
            server.memory = before.memory;
        }
    }
}

fn candidate(proc: Proc, listeners: Vec<Listener>, home: &Path) -> Option<Candidate> {
    let path = sys::exe_path(proc.pid)?;
    // Inutile de lire le reste d'un programme déjà écarté.
    if !may_be_server(&path) {
        return None;
    }
    let cwd = sys::cwd(proc.pid)?;
    let args = sys::args(proc.pid);
    let exe = exe_name(&path);
    is_dev_server(&path, &args, &cwd, home).then_some(Candidate { proc, exe, args, cwd, listeners })
}

/// Premier tri, sur le seul chemin du programme.
fn may_be_server(path: &Path) -> bool {
    let exe = exe_name(path);
    if database(&exe).is_some() {
        return true;
    }
    !NOT_SERVERS.contains(&exe.as_str())
        && !sys::is_embedded(path)
        && (is_runtime(&exe) || !sys::is_installed(path))
}

fn is_dev_server(path: &Path, args: &[String], cwd: &Path, home: &Path) -> bool {
    if !may_be_server(path) {
        return false;
    }
    let exe = exe_name(path);
    if database(&exe).is_some() {
        return true;
    }
    if is_excluded(&exe, args) || sys::is_system_dir(cwd) {
        return false;
    }
    // Binaire compilé (Rust, Go, Swift…) : seulement s'il tourne dans un projet.
    is_runtime(&exe) || project_dir(cwd, home).is_some()
}

pub fn is_runtime(exe: &str) -> bool {
    let exe = exe.to_lowercase();
    // Couvre `python3.13`, `ruby3.4`, `php8.5`…
    let base = exe.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    RUNTIMES.contains(&exe.as_str()) || RUNTIMES.contains(&base)
}

fn is_excluded(exe: &str, args: &[String]) -> bool {
    NOT_SERVERS.contains(&exe) || command_words(args).any(|w| NOT_SERVERS.contains(&w))
}

fn database(exe: &str) -> Option<&'static str> {
    DATABASES.iter().find(|(name, _)| *name == exe).map(|(_, label)| *label)
}

/// Mots qui désignent le programme lancé : titre du processus, puis nom du
/// script ou du module. Les dossiers et les autres arguments sont ignorés, pour
/// qu'un projet nommé « vite » ou une option `--name serve` ne trompent personne.
fn command_words(args: &[String]) -> impl Iterator<Item = &str> {
    // macOS laisse un programme changer son titre (`npm run dev`) ; Windows donne
    // toujours son chemin, qui peut contenir des espaces.
    let title = args.first().map(|a| if cfg!(windows) { a } else { a.split(' ').next().unwrap_or(a) });
    let script = script(args);
    [title, script].into_iter().flatten().map(|w| {
        let name = w.rsplit(['/', '\\']).next().unwrap_or(w);
        ["js", "mjs", "cjs", "ts", "exe"]
            .iter()
            .find_map(|ext| name.strip_suffix(ext)?.strip_suffix('.'))
            .unwrap_or(name)
    })
}

/// Premier argument qui n'est pas une option (`python -m module` compris).
fn script(args: &[String]) -> Option<&str> {
    args.iter().skip(1).map(String::as_str).find(|a| !a.starts_with('-'))
}

pub fn known_framework(word: &str) -> Option<&'static str> {
    FRAMEWORKS.iter().find(|(name, _)| *name == word).map(|(_, label)| *label)
}

fn framework(exe: &str, args: &[String]) -> String {
    let lookup = |w: &str| known_framework(w).map(str::to_owned);
    if let Some(found) = command_words(args).find_map(lookup) {
        return found;
    }
    // Paquet npm ou script maison : `node_modules/astro/…`, `vite/scripts/dev.mjs`.
    let path = script(args).unwrap_or_default().replace('\\', "/");
    if let Some((_, package)) = path.rsplit_once("node_modules/")
        && let Some(found) = package.split('/').take(2).find_map(lookup)
    {
        return found;
    }
    if let Some(found) = path.rsplit('/').skip(1).take(3).find_map(lookup) {
        return found;
    }
    let lower = exe.to_lowercase();
    if lower.starts_with("python") {
        return "Python".into();
    }
    match lower.as_str() {
        "node" => "Node.js".into(),
        "bun" => "Bun".into(),
        "deno" => "Deno".into(),
        "java" => "Java".into(),
        "ruby" => "Ruby".into(),
        "php" => "PHP".into(),
        "beam.smp" => "Elixir".into(),
        "nginx" => "nginx".into(),
        "caddy" => "Caddy".into(),
        "workerd" => "Cloudflare Workers".into(),
        _ => exe.to_owned(),
    }
}

/// Garde les ports utiles, le principal en tête : celui demandé par `--port`,
/// sinon le plus petit. Débogueurs et ports aléatoires internes sont écartés,
/// sauf si le serveur n'a rien d'autre.
fn pick_ports(mut listeners: Vec<Listener>, args: &[String]) -> Vec<Port> {
    listeners.sort();
    listeners.dedup_by_key(|l| l.port);
    let is_debugger = |l: &Listener| (9229..=9239).contains(&l.port);
    let asked = requested_port(args);
    let mut kept: Vec<Listener> = listeners
        .iter()
        .copied()
        .filter(|l| Some(l.port) == asked || (l.port < EPHEMERAL && !is_debugger(l)))
        .collect();
    if kept.is_empty() {
        let first = listeners.iter().find(|l| !is_debugger(l)).or(listeners.first());
        kept.extend(first);
    }
    kept.sort_by_key(|l| (Some(l.port) != asked, l.port));
    kept.iter().map(|l| Port { number: l.port, host: host(l.addr) }).collect()
}

fn requested_port(args: &[String]) -> Option<u16> {
    args.iter().enumerate().find_map(|(i, a)| {
        if a == "--port" || a == "-p" {
            return args.get(i + 1)?.parse().ok();
        }
        a.strip_prefix("--port=")?.parse().ok()
    })
}

/// `localhost` pour les adresses locales et génériques, l'adresse réelle sinon.
fn host(addr: IpAddr) -> String {
    match addr {
        a if a.is_loopback() || a.is_unspecified() => "localhost".into(),
        IpAddr::V4(a) => a.to_string(),
        IpAddr::V6(a) => format!("[{a}]"),
    }
}

/// Deux serveurs peuvent occuper le même port, l'un en IPv4 et l'autre en IPv6.
/// `localhost` ouvrirait alors toujours le même : on écrit l'adresse exacte.
fn disambiguate_hosts(
    servers: &mut [Server],
    candidates: &HashMap<Pid, Candidate>,
    groups: &BTreeMap<Pid, Vec<Pid>>,
) {
    let mut seen: HashMap<u16, usize> = HashMap::new();
    for port in servers.iter().flat_map(|s| &s.ports) {
        *seen.entry(port.number).or_default() += 1;
    }
    for server in servers {
        let members = &groups[&server.main.pid];
        for port in server.ports.iter_mut().filter(|p| seen[&p.number] > 1) {
            let all = members.iter().flat_map(|m| &candidates[m].listeners);
            if let Some(l) = all.into_iter().find(|l| l.port == port.number) {
                port.host = match l.addr {
                    IpAddr::V4(a) if a.is_unspecified() => "127.0.0.1".into(),
                    IpAddr::V6(a) if a.is_unspecified() => "[::1]".into(),
                    IpAddr::V4(a) => a.to_string(),
                    IpAddr::V6(a) => format!("[{a}]"),
                };
            }
        }
    }
}

fn ancestors(pid: Pid, procs: &HashMap<Pid, Proc>) -> impl Iterator<Item = &Proc> {
    let mut current = pid;
    let mut visited = HashSet::from([pid]);
    std::iter::from_fn(move || {
        let parent = procs.get(&procs.get(&current)?.ppid)?;
        current = parent.pid;
        visited.insert(current).then_some(parent)
    })
}

struct Origin {
    stop: Proc,
    launch_dir: PathBuf,
    args: Vec<String>,
    chain: Vec<Key>,
}

/// Remonte du serveur vers son lanceur (`npm run dev`, superviseur qui relance),
/// sinon le serveur redémarrerait ou laisserait un lanceur orphelin.
///
/// On s'arrête au premier processus inconnu : terminal, éditeur, agent de code.
/// On s'arrête aussi si le lanceur porte un autre serveur (`turbo dev`), pour
/// n'arrêter que celui qui est demandé.
fn origin(
    server: &Candidate,
    procs: &HashMap<Pid, Proc>,
    groups: &BTreeMap<Pid, Vec<Pid>>,
    home: &Path,
) -> Origin {
    let mut found = Origin {
        stop: server.proc,
        launch_dir: server.cwd.clone(),
        args: server.args.clone(),
        chain: vec![Key::new(&server.cwd, &server.args)],
    };
    let mut shared = false;
    let project = Project::top(&server.cwd, home);
    for parent in ancestors(server.proc.pid, procs) {
        let args = sys::args(parent.pid);
        let exe = sys::exe_path(parent.pid).map(|p| exe_name(&p)).unwrap_or_default();
        shared |= groups
            .keys()
            .any(|&other| other != server.proc.pid && ancestors(other, procs).any(|a| a.pid == parent.pid));
        let cwd = sys::cwd(parent.pid).unwrap_or_default();
        let wrapper = is_shell_wrapper(&exe, &args);
        if !wrapper && !is_launcher(&exe, &args, &cwd, project.as_deref()) {
            break;
        }
        found.chain.push(Key::new(&cwd, &args));
        // Un `sh -c` n'est retenu que s'il est lui-même tenu par un lanceur.
        if !wrapper && !shared {
            (found.stop, found.launch_dir, found.args) = (*parent, cwd, args);
        }
    }
    found
}

fn is_shell_wrapper(exe: &str, args: &[String]) -> bool {
    let option = if exe == "cmd" { "/c" } else { "-c" };
    ["sh", "bash", "zsh", "dash", "cmd"].contains(&exe)
        && args
            .iter()
            .skip(1)
            .take_while(|a| a.starts_with(['-', '/']))
            .any(|a| a.eq_ignore_ascii_case(option))
}

fn is_launcher(exe: &str, args: &[String], cwd: &Path, project: Option<&Path>) -> bool {
    if RUNNERS.contains(&exe) {
        return true;
    }
    // Un programme quelconque qui aurait « npm » en argument n'est pas un lanceur.
    if !is_runtime(exe) || is_excluded(exe, args) {
        return false;
    }
    if command_words(args).any(|w| RUNNERS.contains(&w)) {
        return true;
    }
    // Script du projet lui-même, par exemple `node scripts/dev.mjs`.
    let (Some(project), Some(script)) = (project, script(args)) else {
        return false;
    };
    let script = cwd.join(script);
    script.starts_with(project) && script.is_file()
}

pub struct Project {
    pub name: String,
    pub subdir: Option<String>,
    pub branch: Option<String>,
}

impl Project {
    /// Racine du dépôt Git, ou à défaut du projet.
    fn top(cwd: &Path, home: &Path) -> Option<PathBuf> {
        let git = below_home(cwd, home).find(|d| d.join(".git").exists());
        git.map(Path::to_path_buf).or_else(|| project_dir(cwd, home))
    }

    pub fn find(cwd: &Path, home: &Path) -> Project {
        let Some(top) = Project::top(cwd, home) else {
            return Project { name: file_name(cwd), subdir: None, branch: None };
        };
        let dir = project_dir(cwd, home).unwrap_or_else(|| top.clone());
        let subdir = dir
            .strip_prefix(&top)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.display().to_string().replace('\\', "/"));
        let (name, branch) = match git_dir(&top) {
            Some((git, repo)) => (file_name(&repo), branch(&git)),
            None => (file_name(&top), None),
        };
        Project { name, subdir, branch }
    }
}

/// Le dossier et ses parents, sans jamais sortir du dossier personnel ni
/// l'inclure : un `package.json` oublié dans `~` n'est pas un projet.
pub fn below_home<'a>(dir: &'a Path, home: &'a Path) -> impl Iterator<Item = &'a Path> {
    dir.ancestors().take_while(move |d| *d != home && d.parent().is_some())
}

fn project_dir(cwd: &Path, home: &Path) -> Option<PathBuf> {
    below_home(cwd, home).find(|d| MARKERS.iter().any(|m| d.join(m).exists())).map(Path::to_path_buf)
}

/// Dossier Git et racine du dépôt principal (différente dans un worktree).
fn git_dir(top: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot_git = top.join(".git");
    if dot_git.is_dir() {
        return Some((dot_git, top.to_path_buf()));
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let git = top.join(text.strip_prefix("gitdir:")?.trim());
    // …/depot/.git/worktrees/nom → …/depot
    let common = git.ancestors().find(|d| d.ends_with(".git"));
    let repo = common.and_then(Path::parent).unwrap_or(top).to_path_buf();
    Some((git, repo))
}

fn branch(git: &Path) -> Option<String> {
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    Some(head.trim().strip_prefix("ref: refs/heads/")?.to_owned())
}

/// Nom de l'exécutable. Windows ignore la casse et ajoute `.exe`.
fn exe_name(path: &Path) -> String {
    let name = file_name(path);
    if cfg!(windows) { name.to_lowercase().trim_end_matches(".exe").to_owned() } else { name }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    fn on(port: u16, addr: &str) -> Listener {
        Listener { port, addr: addr.parse().unwrap() }
    }

    fn numbers(ports: &[Port]) -> Vec<u16> {
        ports.iter().map(|p| p.number).collect()
    }

    #[test]
    fn reconnait_les_frameworks() {
        for (cmd, expected) in [
            ("node /p/node_modules/vite/bin/vite.js dev", "Vite"),
            ("node /p/node_modules/.bin/vite --port 5189", "Vite"),
            ("node --max-old-space-size=6144 /p/web/vite/scripts/dev.mjs", "Vite"),
            ("next-server (v16.1.0)", "Next.js"),
            ("node /p/node_modules/astro/bin/astro.mjs dev", "Astro"),
            ("python3 -m http.server 8000", "Python HTTP"),
            ("python3 manage.py runserver", "Django"),
            ("node server.js --name vite", "Node.js"),
            (r"node C:\p\node_modules\vite\bin\vite.js dev", "Vite"),
            (r"node C:\p\node_modules\next\dist\server\lib\start-server.js", "Next.js"),
            (r"python C:\p\.venv\Scripts\uvicorn.exe main:app", "Uvicorn"),
        ] {
            let exe = if cmd.starts_with("python") { "Python" } else { "node" };
            assert_eq!(framework(exe, &argv(cmd)), expected, "{cmd}");
        }
    }

    #[test]
    fn choisit_les_ports_utiles() {
        let all = vec![on(53552, "127.0.0.1"), on(9229, "127.0.0.1"), on(5180, "::1")];
        assert_eq!(numbers(&pick_ports(all, &[])), [5180]);
        let two = vec![on(3000, "::1"), on(3100, "127.0.0.1")];
        assert_eq!(numbers(&pick_ports(two, &argv("x --port 3100"))), [3100, 3000]);
        assert_eq!(numbers(&pick_ports(vec![on(60123, "0.0.0.0")], &[])), [60123]);
        assert_eq!(numbers(&pick_ports(vec![on(9229, "127.0.0.1")], &[])), [9229]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ecarte_ce_qui_n_est_pas_un_serveur_de_dev() {
        let home = Path::new("/Users/x");
        let here = std::env::current_dir().unwrap();
        let dev = |path: &str, cmd: &str, cwd: &Path| is_dev_server(Path::new(path), &argv(cmd), cwd, home);
        assert!(dev("/opt/homebrew/bin/node", "node server.js", Path::new("/tmp/a")));
        assert!(dev("/opt/homebrew/bin/python3.13", "python3 -m http.server", Path::new("/tmp/a")));
        assert!(dev("/p/target/debug/api", "api", &here));
        assert!(!dev("/p/target/debug/api", "api", Path::new("/tmp")));
        assert!(!dev("/sdk/platform-tools/adb", "adb fork-server", &here));
        assert!(!dev("/x/claude.app/Contents/MacOS/claude", "claude", &here));
        assert!(!dev("/Applications/Foo.app/Contents/Resources/node", "node a.js", &here));
        assert!(!dev("/usr/libexec/rapportd", "rapportd", Path::new("/")));
        assert!(!dev("/opt/homebrew/bin/node", "node daemon.js", Path::new("/")));
    }

    #[cfg(windows)]
    #[test]
    fn ecarte_ce_qui_n_est_pas_un_serveur_de_dev() {
        let home = std::env::home_dir().unwrap();
        let here = std::env::current_dir().unwrap();
        let dev = |path: &str, cmd: &str, cwd: &Path| is_dev_server(Path::new(path), &argv(cmd), cwd, &home);
        let temp = Path::new(r"D:\essai");
        assert!(dev(r"C:\Program Files\nodejs\node.exe", "node server.js", temp));
        assert!(dev(
            r"C:\Program Files\PostgreSQL\18\bin\postgres.exe",
            "postgres",
            Path::new(r"C:\Windows")
        ));
        assert!(dev(r"D:\p\target\debug\api.exe", "api", &here));
        assert!(!dev(r"D:\p\target\debug\api.exe", "api", temp));
        assert!(!dev(r"C:\sdk\platform-tools\adb.exe", "adb", &here));
        assert!(!dev(r"C:\Program Files\Foo\foo.exe", "foo", &here));
        assert!(!dev(r"C:\Program Files\Adobe\node.exe", "node a.js", Path::new(r"C:\Program Files\Adobe")));
        assert!(!dev(r"C:\Windows\System32\svchost.exe", "svchost", Path::new(r"C:\Windows\System32")));
    }

    #[test]
    fn ne_remonte_jamais_a_un_agent_ou_un_terminal() {
        let here = std::env::current_dir().unwrap();
        let ok = |exe: &str, cmd: &str| is_launcher(exe, &argv(cmd), &here, Some(&here));
        assert!(ok("node", "npm run dev"));
        assert!(ok("node", "/x/bin/node /x/bin/pnpm dev"));
        assert!(ok("node", "node src/main.rs"));
        assert!(!ok("node", "node /x/bin/claude"));
        assert!(!ok("node", "node /x/bin/gemini"));
        assert!(!ok("node", "node /ailleurs/serveur.js"));
        assert!(!ok("disclaimer", "disclaimer -- /x/bin/npm run dev"));
        assert!(!ok("zsh", "-zsh"));
        assert!(!ok("Terminal", "Terminal"));
        assert!(!is_shell_wrapper("zsh", &argv("-zsh")));
        assert!(is_shell_wrapper("cmd", &argv("cmd.exe /d /s /c vite")));
        assert!(!is_shell_wrapper("cmd", &argv("cmd.exe /k dev.bat")));
        assert!(ok("node", r"node C:\nodejs\node_modules\npm\bin\npm-cli.js run dev"));
    }

    #[test]
    fn nomme_un_worktree_d_apres_son_depot() {
        let base = std::env::temp_dir().join(format!("vigie-test-{}", std::process::id()));
        let git = base.join("Hub/.git/worktrees/essai");
        let tree = base.join("ailleurs/essai");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::create_dir_all(tree.join("apps/web")).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/feat/menu\n").unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
        std::fs::write(tree.join("apps/web/package.json"), "{}").unwrap();

        let p = Project::find(&tree.join("apps/web"), Path::new("/Users/x"));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(p.name, "Hub");
        assert_eq!(p.subdir.map(PathBuf::from), Some(PathBuf::from("apps/web")));
        assert_eq!(p.branch.as_deref(), Some("feat/menu"));
    }
}
