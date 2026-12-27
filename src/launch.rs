//! Lancer un serveur : sa commande et le dossier où elle s'exécute, relevées sur
//! un serveur en marche ou trouvées dans un projet.

use crate::lang::t;
use crate::scan::{self, Project, Server};
use crate::sys;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PACKAGE_MANAGERS: &[&str] = &["npm", "npx", "pnpm", "pnpx", "yarn", "yarnpkg", "bun", "bunx"];

/// Scripts de `package.json` qui lancent d'habitude un serveur de développement.
const SCRIPTS: &[&str] = &["dev", "start", "serve", "develop"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub project: String,
    /// Vide tant qu'on ne sait pas.
    pub kind: String,
    pub subdir: Option<String>,
    pub dir: PathBuf,
    command: Vec<String>,
    /// Les serveurs que cette commande lance ensemble (`turbo dev`), un par un.
    /// Vide si elle n'en lance qu'un, ou tant qu'on ne les a pas vus tourner.
    pub parts: Vec<Launch>,
}

/// Identifie une commande dans un dossier, quelle que soit la façon dont le
/// système l'écrit : `node /x/bin/pnpm run dev` et `pnpm dev` n'en font qu'une.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub dir: PathBuf,
    command: String,
}

impl Key {
    pub fn new(dir: &Path, args: &[String]) -> Key {
        let args = portable(args.to_vec()).unwrap_or_else(|| args.to_vec());
        // Windows ignore la casse dans les chemins.
        let dir = if cfg!(windows) { dir.to_string_lossy().to_lowercase().into() } else { dir.to_path_buf() };
        Key { dir, command: canonical(args).join(" ") }
    }

    /// Le script lancé par un gestionnaire de paquets : `dev:web` pour `pnpm run dev:web`.
    pub fn script(&self) -> Option<&str> {
        let mut words = self.command.split(' ');
        let manager = words.next().filter(|w| PACKAGE_MANAGERS.contains(w));
        manager.and(words.next()).filter(|w| !w.starts_with('-'))
    }
}

impl Launch {
    /// Ce qui a lancé ce serveur, ou à défaut la commande habituelle de son projet.
    pub fn of(server: &Server) -> Option<Launch> {
        let (dir, command) = match portable(server.args.clone()) {
            Some(command) => (server.launch_dir.clone(), command),
            None => (server.dir.clone(), suggestions(&server.dir).into_iter().next()?),
        };
        Some(Launch {
            project: server.project.clone(),
            kind: server.kind.clone(),
            subdir: server.subdir.clone(),
            dir,
            command,
            parts: Vec::new(),
        })
    }

    /// Une commande choisie ou écrite par l'utilisateur pour ce dossier.
    pub fn parse(dir: &Path, line: &str) -> Option<Launch> {
        // Le système donne toujours le vrai chemin du dossier d'un processus.
        let dir = if cfg!(unix) { dir.canonicalize().ok()? } else { dir.to_path_buf() };
        let command = split(line)?;
        let project = Project::find(&dir, &std::env::home_dir().unwrap_or_default());
        let kind = guess_kind(&dir, &command);
        Some(Launch { project: project.name, kind, subdir: project.subdir, dir, command, parts: Vec::new() })
    }

    pub fn key(&self) -> Key {
        Key::new(&self.dir, &self.command)
    }

    /// `boutique · Vite · apps/web`
    pub fn name(&self) -> String {
        if !self.parts.is_empty() {
            return self.project.clone();
        }
        join(&[&self.project, &self.kind, self.subdir.as_deref().unwrap_or_default()])
    }

    /// `Vite · apps/web · pnpm run dev`
    pub fn details(&self) -> String {
        if !self.parts.is_empty() {
            let count = match self.parts.len() {
                1 => t("1 serveur", "1 server").to_owned(),
                n => format!("{n} {}", t("serveurs", "servers")),
            };
            return join(&[&count, &self.short_command()]);
        }
        join(&[&self.kind, self.subdir.as_deref().unwrap_or_default(), &self.short_command()])
    }

    /// La commande sans les chemins qui la rendraient illisible.
    fn short_command(&self) -> String {
        let mut words = self.command.clone();
        if words.len() > 2 && is_shell(&words[0]) {
            return words.swap_remove(2);
        }
        if words.len() > 1 && scan::is_runtime(base(&words[0])) && words[1].contains(['/', '\\']) {
            words.remove(0);
        }
        words[0] = base(&words[0]).to_owned();
        words.join(" ")
    }

    /// Lance la commande dans un terminal, où l'on voit ses messages.
    pub fn start(&self) -> Result<(), String> {
        let failed = t("Impossible de lancer", "Could not start");
        if !self.dir.is_dir() {
            let missing = t("ce dossier n'existe plus :", "this folder is gone:");
            return Err(format!("{failed} {} : {missing} {}", self.name(), self.dir.display()));
        }
        if sys::run_in_terminal(&self.dir, &with_local_env(self.command.clone(), &self.dir)) {
            return Ok(());
        }
        Err(format!("{failed} {}", self.name()))
    }

    pub fn to_json(&self) -> Value {
        let mut value = json!({
            "project": self.project,
            "kind": self.kind,
            "subdir": self.subdir,
            "dir": self.dir.to_string_lossy(),
            "command": self.command,
        });
        if !self.parts.is_empty() {
            value["parts"] = self.parts.iter().map(Launch::to_json).collect();
        }
        value
    }

    pub fn from_json(value: &Value) -> Option<Launch> {
        let text = |name: &str| value[name].as_str().map(str::to_owned);
        let command = value["command"].as_array()?.iter().map(|a| a.as_str().map(str::to_owned));
        Some(Launch {
            project: text("project")?,
            kind: text("kind").unwrap_or_default(),
            subdir: text("subdir"),
            dir: text("dir")?.into(),
            command: command.collect::<Option<Vec<_>>>().filter(|c| !c.is_empty())?,
            parts: value["parts"].as_array().into_iter().flatten().filter_map(Launch::from_json).collect(),
        })
    }
}

fn join(parts: &[&str]) -> String {
    parts.iter().copied().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// La commande telle qu'on peut la relancer plus tard, ou rien si elle est illisible.
fn portable(mut args: Vec<String>) -> Option<Vec<String>> {
    // Un programme peut remplacer sa commande par un titre. Celui de npm est
    // une commande valable ; `next-server (v16)`, par exemple, n'en est pas une.
    if args.first()?.contains(' ') && !Path::new(&args[0]).is_file() {
        args = args[0].split_whitespace().map(str::to_owned).collect();
        if !PACKAGE_MANAGERS.contains(&args.first()?.as_str()) {
            return None;
        }
        // npm retire du titre ses propres options et le `--` : ce qui reste est pour le script.
        if args[0] == "npm"
            && let Some(i) = args.iter().position(|a| a.starts_with('-'))
        {
            args.insert(i, "--".into());
        }
    }
    // Ces chemins contiennent un numéro de version : ils ne survivraient pas à une mise à jour.
    if args[0].contains("/Python.app/") {
        args[0] = "python3".into();
    }
    if base(&args[0]) == "node" {
        args[0] = "node".into();
        let script = args.get(1).map(|s| base(s).trim_end_matches("-cli").to_owned());
        if let Some(manager) = script.filter(|s| PACKAGE_MANAGERS.contains(&s.as_str())) {
            args.remove(0);
            args[0] = manager;
        }
    }
    Some(args)
}

/// `python` désigne celui de l'environnement virtuel, inactif dans un nouveau terminal.
fn with_local_env(mut args: Vec<String>, dir: &Path) -> Vec<String> {
    if !args[0].contains(['/', '\\']) {
        let bin = if cfg!(windows) { "Scripts" } else { "bin" };
        let exe = if cfg!(windows) && !args[0].ends_with(".exe") { ".exe" } else { "" };
        let name = args[0].clone() + exe;
        let local = [".venv", "venv"].iter().map(|v| dir.join(v).join(bin).join(&name));
        if let Some(path) = local.into_iter().find(|p| p.is_file()) {
            args[0] = path.to_string_lossy().into_owned();
        }
    }
    args
}

fn canonical(mut args: Vec<String>) -> Vec<String> {
    if args.len() > 2
        && is_shell(&args[0])
        && let Some(words) = words(&args[2])
    {
        args = words;
    }
    let assignments = args.iter().take_while(|a| is_assignment(a)).count();
    args.drain(..assignments);
    let Some(first) = args.first_mut() else {
        return args;
    };
    let name = base(first).to_lowercase();
    *first = name.clone();
    if PACKAGE_MANAGERS.contains(&name.as_str()) {
        args.retain(|a| a != "--");
        if args.get(1).is_some_and(|a| a == "run") {
            args.remove(1);
        }
    } else if scan::is_runtime(&name) && args.len() > 1 {
        args.remove(0);
    }
    args
}

fn is_shell(program: &str) -> bool {
    ["sh", "bash", "zsh", "cmd"].contains(&base(program))
}

/// `PORT=3001`
fn is_assignment(word: &str) -> bool {
    let name = word.split_once('=').map_or("", |(name, _)| name);
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Nom d'un programme, sans son dossier ni son extension.
fn base(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let extensions = [".js", ".mjs", ".cjs", ".exe", ".cmd"];
    extensions.iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name)
}

/// Découpe une ligne de commande. Ce qui demande un vrai shell lui est confié.
fn split(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let simple = words(line).filter(|w| w.first().is_some_and(|f| !is_assignment(f)));
    if simple.is_some() || line.is_empty() {
        return simple;
    }
    let shell = if cfg!(windows) { ["cmd", "/c"] } else { ["/bin/sh", "-c"] };
    Some([shell[0], shell[1], line].map(str::to_owned).to_vec())
}

/// Les mots d'une ligne, ou rien si seul un shell saurait la lire.
fn words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if "$`\\".contains(c) && !cfg!(windows) => return None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None if "|&;<>()$`*?~#{}!".contains(c) || (c == '\\' && !cfg!(windows)) => return None,
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

/// Commandes qui lancent sans doute un serveur dans ce dossier, la plus probable d'abord.
pub fn suggestions(dir: &Path) -> Vec<Vec<String>> {
    let has = |name: &str| dir.join(name).is_file();
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut found: Vec<String> = Vec::new();

    let scripts = package_scripts(dir);
    if !scripts.is_empty() {
        let manager = package_manager(dir);
        let usual = SCRIPTS.iter().filter(|s| scripts.iter().any(|(name, _)| name == *s));
        found.extend(usual.map(|s| format!("{manager} run {s}")));
        // `dev:web`, `dev:admin`…
        let variants = scripts.iter().map(|(name, _)| name).filter(|name| {
            name.split_once(':').is_some_and(|(s, _)| SCRIPTS.contains(&s))
                && !name.contains(char::is_whitespace)
        });
        found.extend(variants.map(|s| format!("{manager} run {s}")));
    }
    for (file, command) in [
        ("deno.json", "deno task dev"),
        ("manage.py", &format!("{python} manage.py runserver")),
        ("artisan", "php artisan serve"),
        ("bin/rails", if cfg!(windows) { "ruby bin/rails server" } else { "bin/rails server" }),
        ("mix.exs", "mix phx.server"),
        ("hugo.toml", "hugo server"),
        ("Cargo.toml", "cargo run"),
        ("go.mod", "go run ."),
    ] {
        if has(file) {
            found.push(command.to_owned());
        }
    }
    // Une simple page, sans outil : un serveur de fichiers suffit.
    if found.is_empty() && has("index.html") {
        found.push(format!("{python} -m http.server 8000 --bind 127.0.0.1"));
    }
    found.iter().filter_map(|line| words(line)).collect()
}

/// Noms et contenus des scripts de `package.json`.
fn package_scripts(dir: &Path) -> Vec<(String, String)> {
    let Some(package) = read_json(&dir.join("package.json")) else {
        return Vec::new();
    };
    let scripts = package["scripts"].as_object().into_iter().flatten();
    scripts.filter_map(|(name, body)| Some((name.clone(), body.as_str()?.to_owned()))).collect()
}

/// Celui qu'indique le dossier, ou un parent dans un monorepo.
fn package_manager(dir: &Path) -> &'static str {
    let home = std::env::home_dir().unwrap_or_default();
    for dir in scan::below_home(dir, &home) {
        let declared = read_json(&dir.join("package.json"));
        let declared = declared.as_ref().and_then(|p| p["packageManager"].as_str()).unwrap_or_default();
        for (name, locks) in [
            ("pnpm", ["pnpm-lock.yaml", "pnpm-workspace.yaml"]),
            ("yarn", ["yarn.lock", ".yarnrc.yml"]),
            ("bun", ["bun.lock", "bun.lockb"]),
            ("npm", ["package-lock.json", "npm-shrinkwrap.json"]),
        ] {
            if declared.split('@').next() == Some(name) || locks.iter().any(|l| dir.join(l).is_file()) {
                return name;
            }
        }
    }
    "npm"
}

fn guess_kind(dir: &Path, command: &[String]) -> String {
    let mut words: Vec<String> = canonical(command.to_vec());
    if PACKAGE_MANAGERS.contains(&words[0].as_str())
        && let Some((_, body)) = package_scripts(dir).into_iter().find(|(name, _)| words.get(1) == Some(name))
    {
        words = body.split_whitespace().map(|w| w.trim_matches(['"', '\'']).to_owned()).collect();
    }
    words.iter().find_map(|w| scan::known_framework(base(w))).unwrap_or_default().to_owned()
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn retrouve_une_commande_a_relancer() {
        let of = |args: &[&str]| portable(argv(args)).map(|a| a.join("|"));
        assert_eq!(of(&["node", "a b.js", "--x"]).unwrap(), "node|a b.js|--x");
        assert_eq!(of(&["npm run dev", "", ""]).unwrap(), "npm|run|dev");
        assert_eq!(of(&["npm run dev --port 3001", ""]).unwrap(), "npm|run|dev|--|--port|3001");
        assert_eq!(of(&["/x/v26/bin/node", "/x/v26/bin/pnpm", "dev"]).unwrap(), "pnpm|dev");
        assert_eq!(of(&["node", r"C:\n\npm\bin\npm-cli.js", "run", "dev"]).unwrap(), "npm|run|dev");
        assert_eq!(of(&["/c/3.14/Python.app/Contents/MacOS/Python", "a.py"]).unwrap(), "python3|a.py");
        assert_eq!(of(&["next-server (v16.1.0)", ""]), None);
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn reconnait_la_meme_commande() {
        let key = |args: &[&str]| Key::new(Path::new("/p"), &argv(args)).command;
        for same in [
            &["pnpm", "run", "dev"][..],
            &["node", "/x/bin/pnpm", "dev"],
            &["/x/bin/node", "/x/corepack/dist/pnpm.js", "run", "dev"],
            &["/bin/sh", "-c", "PORT=3001 pnpm dev"],
        ] {
            assert_eq!(key(same), "pnpm dev", "{same:?}");
        }
        assert_eq!(key(&["npm run dev --port 3001"]), key(&["npm", "run", "dev", "--", "--port", "3001"]));
        assert_eq!(key(&["python3", "-m", "http.server"]), key(&["/v/bin/python3.14", "-m", "http.server"]));
        assert_ne!(key(&["pnpm", "dev:web"]), key(&["pnpm", "dev:admin"]));
        assert_ne!(key(&["node", "a.js"]), key(&["node", "b.js"]));
    }

    #[test]
    fn decoupe_une_ligne() {
        let of = |line: &str| split(line).map(|a| a.join("|"));
        assert_eq!(of(" pnpm  run dev ").unwrap(), "pnpm|run|dev");
        assert_eq!(of("node 'a b.js' \"\"").unwrap(), "node|a b.js|");
        assert_eq!(of("  "), None);
        assert!(of("PORT=3001 pnpm dev").unwrap().ends_with("c|PORT=3001 pnpm dev"));
        assert!(of("cd api && pnpm dev").unwrap().ends_with("c|cd api && pnpm dev"));
        assert_eq!(of("vite --base=/x/").unwrap(), "vite|--base=/x/");
    }

    #[test]
    fn propose_les_commandes_d_un_projet() {
        let base = std::env::temp_dir().join(format!("vigie-lancer-{}", std::process::id()));
        let web = base.join("apps/web");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::create_dir_all(base.join(".git")).unwrap();
        std::fs::write(base.join("pnpm-lock.yaml"), "").unwrap();
        let scripts = r#"{"scripts":{"build":"vite build","dev:api":"node api.js","start":"serve","dev":"PORT=3 vite"}}"#;
        std::fs::write(web.join("package.json"), scripts).unwrap();
        std::fs::create_dir_all(base.join("page")).unwrap();
        std::fs::write(base.join("page/index.html"), "").unwrap();

        let of = |dir: &Path| suggestions(dir).iter().map(|c| c.join(" ")).collect::<Vec<_>>();
        let found = (of(&web), of(&base.join("page")), of(&base));
        let launch = Launch::parse(&web, "pnpm run dev").unwrap();
        std::fs::remove_dir_all(&base).unwrap();

        assert_eq!(found.0, ["pnpm run dev", "pnpm run start", "pnpm run dev:api"]);
        assert!(found.1.len() == 1 && found.1[0].ends_with("-m http.server 8000 --bind 127.0.0.1"));
        assert!(found.2.is_empty());
        assert_eq!(launch.details(), "Vite · apps/web · pnpm run dev");
        assert_eq!(Launch::from_json(&launch.to_json()), Some(launch));
    }
}
