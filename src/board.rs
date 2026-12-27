//! Ce que montre la liste, commun aux deux systèmes : les favoris d'abord, en
//! marche ou non, puis les autres serveurs, puis ceux arrêtés depuis Vigie.

use crate::lang::{self, t};
use crate::launch::{Key, Launch};
use crate::scan::{self, Server};
use crate::sys::{self, Pid};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Au-delà, un favori lancé qui n'écoute toujours pas a sans doute échoué.
const START_LIMIT: Duration = Duration::from_secs(60);

/// Nombre de serveurs arrêtés gardés en mémoire.
const STOPPED_KEPT: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Server { server: Server, favorite: bool, stopping: bool },
    Launch { launch: Launch, id: LaunchId, state: State },
}

/// Un favori, et au besoin un de ses serveurs quand il en lance plusieurs.
type Place = (usize, Option<usize>);

/// Désigne un favori ou un serveur arrêté, par sa place dans sa liste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchId {
    Favorite(usize),
    /// Un des serveurs d'un favori qui en lance plusieurs.
    Part(usize, usize),
    Stopped(usize),
}

/// Texte du bouton qui lance cette ligne.
pub fn start_label(id: LaunchId, launch: &Launch) -> &'static str {
    match id {
        LaunchId::Favorite(_) if !launch.parts.is_empty() => t("Tout lancer", "Start all"),
        LaunchId::Favorite(_) | LaunchId::Part(..) => t("Lancer", "Start"),
        LaunchId::Stopped(_) => t("Relancer", "Restart"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Starting,
    /// Lancé, mais toujours aucun serveur : le terminal dit pourquoi.
    Late,
}

impl Row {
    pub fn title(&self) -> &str {
        match self {
            Row::Server { server, .. } => &server.project,
            Row::Launch { launch, .. } => &launch.project,
        }
    }

    pub fn info(&self) -> String {
        match self {
            Row::Server { server, .. } => server.summary(),
            Row::Launch { launch, state, .. } => {
                let state = match state {
                    State::Stopped => t("Arrêté", "Stopped"),
                    State::Starting => t("Lancé dans le terminal", "Started in the terminal"),
                    State::Late => t("Pas démarré, voir le terminal", "Not started, see the terminal"),
                };
                format!("{state} · {}", launch.details())
            }
        }
    }

    pub fn is_favorite(&self) -> bool {
        matches!(
            self,
            Row::Server { favorite: true, .. }
                | Row::Launch { id: LaunchId::Favorite(_) | LaunchId::Part(..), .. }
        )
    }

    /// Texte du bouton étoile, qui n'a sinon qu'un dessin.
    pub fn star_label(&self) -> String {
        let name = self.title();
        match (lang::french(), self.is_favorite()) {
            (true, false) => format!("Ajouter {name} aux favoris"),
            (true, true) => format!("Retirer {name} des favoris"),
            (false, false) => format!("Add {name} to favorites"),
            (false, true) => format!("Remove {name} from favorites"),
        }
    }
}

#[derive(Default)]
pub struct Board {
    servers: Vec<Server>,
    favorites: Vec<Launch>,
    stopped: Vec<Launch>,
    /// Serveurs en cours d'arrêt ; vrai pour un favori.
    stopping: HashMap<Pid, bool>,
    /// Favoris lancés, en attente de leur serveur.
    starting: Vec<(Key, Instant)>,
    /// Où garder les favoris.
    file: Option<PathBuf>,
}

impl Board {
    pub fn load() -> Board {
        let file = sys::data_dir().map(|d| d.join("favorites.json"));
        Board { favorites: file.as_deref().map(read).unwrap_or_default(), file, ..Board::default() }
    }

    fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        write(file, &self.favorites)
            .map_err(|e| format!("{} {e}", t("Favoris non enregistrés :", "Favorites not saved:")))
    }

    pub fn servers(&self) -> &[Server] {
        &self.servers
    }

    /// Prend en compte un nouveau scan.
    pub fn update(&mut self, mut servers: Vec<Server>) {
        scan::steady_memory(&self.servers, &mut servers);
        self.servers = servers;

        let mut learned = self.learn_parts();
        let owners = self.owners();
        let mut starting = std::mem::take(&mut self.starting);
        starting.retain(|(key, at)| !self.started(key, *at, &owners));
        self.starting = starting;

        // Un projet ajouté avant d'avoir tourné : son serveur dit enfin ce qu'il est.
        for (server, owner) in self.servers.iter().zip(&owners) {
            if let Some((i, None)) = *owner
                && self.favorites[i].kind.is_empty()
            {
                self.favorites[i].kind = server.kind.clone();
                learned = true;
            }
        }
        if learned {
            // Sans gravité : ce sera retrouvé au prochain lancement.
            let _ = self.save();
        }
    }

    /// Vrai quand il n'y a plus rien à attendre de ce lancement.
    fn started(&self, key: &Key, at: Instant, owners: &[Option<Place>]) -> bool {
        let runs = |place: Place| owners.contains(&Some(place));
        self.places().any(|(place, launch)| {
            let (i, part) = place;
            if launch.key() != *key {
                return false;
            }
            if part.is_some() || launch.parts.is_empty() {
                return runs(place);
            }
            // Ses serveurs arrivent l'un après l'autre.
            let any = owners.iter().flatten().any(|o| o.0 == i);
            any && (at.elapsed() >= START_LIMIT || (0..launch.parts.len()).all(|j| runs((i, Some(j)))))
        })
    }

    /// Retient les serveurs d'un favori qui en lance plusieurs, pour que chacun
    /// garde sa ligne et puisse être lancé seul. Vrai si quelque chose a changé.
    fn learn_parts(&mut self) -> bool {
        let owners = self.owners();
        let mut found = Vec::new();
        for (server, owner) in self.servers.iter().zip(&owners) {
            let Some((i, None)) = *owner else {
                continue;
            };
            let favorite = &self.favorites[i];
            let key = favorite.key();
            let Some(shared) = server.chain.iter().position(|k| *k == key) else {
                continue;
            };
            let several = self.servers.iter().filter(|s| s.chain.contains(&key)).count() > 1;
            if !several && favorite.parts.is_empty() {
                continue;
            }
            // Sa propre commande est sous le lanceur commun, sinon elle relancerait tout.
            let own = Launch::of(server).filter(|own| {
                let own_key = own.key();
                let place = server.chain.iter().position(|k| *k == own_key);
                own_key != key && place.map_or(own.dir != favorite.dir, |p| p < shared)
            });
            found.extend(own.map(|own| (i, own)));
        }
        let mut changed = false;
        for (i, own) in found {
            let parts = &mut self.favorites[i].parts;
            if parts.iter().any(|p| p.key() == own.key()) {
                continue;
            }
            // Même outil au même endroit, mais éteint : sa commande a changé depuis.
            let runs = |j: usize| owners.contains(&Some((i, Some(j))));
            let old =
                (0..parts.len()).find(|&j| !runs(j) && parts[j].kind == own.kind && parts[j].dir == own.dir);
            match old {
                Some(j) => parts[j] = own,
                None => parts.push(own),
            }
            changed = true;
        }
        changed
    }

    /// Les favoris, puis les serveurs de ceux qui en lancent plusieurs.
    fn places(&self) -> impl Iterator<Item = (Place, &Launch)> {
        let favorites = self.favorites.iter().enumerate();
        let parts = favorites
            .clone()
            .flat_map(|(i, f)| f.parts.iter().enumerate().map(move |(j, part)| ((i, Some(j)), part)));
        favorites.map(|(i, f)| ((i, None), f)).chain(parts)
    }

    /// Pour chaque serveur, le favori qui lui correspond.
    fn owners(&self) -> Vec<Option<Place>> {
        let places: Vec<(Place, &Launch, Key)> = self.places().map(|(p, l)| (p, l, l.key())).collect();
        let mut owners: Vec<Option<Place>> = self
            .servers
            .iter()
            .map(|s| s.chain.iter().find_map(|k| places.iter().find(|p| p.2 == *k)).map(|p| p.0))
            .collect();
        // Même projet lancé par une autre commande : c'est lui, s'il n'y a pas de doute possible.
        let single = |l: &Launch| !l.kind.is_empty() && l.parts.is_empty();
        for (place, launch, key) in places.iter().filter(|p| single(p.1)) {
            let same = |l: &Launch| single(l) && l.kind == launch.kind && l.dir == launch.dir;
            if owners.contains(&Some(*place)) || places.iter().filter(|p| same(p.1)).count() > 1 {
                continue;
            }
            let here = |s: &Server| {
                s.kind == launch.kind
                    && s.chain.iter().any(|k| k.dir == key.dir)
                    && !is_sibling(s, launch, key)
            };
            let mut found = (0..self.servers.len()).filter(|&s| here(&self.servers[s]));
            if let (Some(only), None) = (found.next(), found.next())
                && owners[only].is_none()
            {
                owners[only] = Some(*place);
            }
        }
        owners
    }

    fn state(&self, launch: &Launch) -> State {
        let started = self.starting.iter().find(|(key, _)| *key == launch.key());
        started.map_or(
            State::Stopped,
            |(_, at)| {
                if at.elapsed() < START_LIMIT { State::Starting } else { State::Late }
            },
        )
    }

    pub fn rows(&self) -> Vec<Row> {
        let owners = self.owners();
        let server = |i: usize| Row::Server {
            favorite: owners[i].is_some(),
            stopping: self.stopping.contains_key(&self.servers[i].main.pid),
            server: self.servers[i].clone(),
        };
        let owned = |by: Option<Place>| {
            let owners = &owners;
            (0..owners.len()).filter(move |&i| owners[i] == by)
        };
        let mut rows = Vec::new();
        for (i, launch) in self.favorites.iter().enumerate() {
            let state = self.state(launch);
            // La commande commune relancerait aussi ceux qui tournent déjà.
            let running = owners.iter().flatten().any(|o| o.0 == i);
            if !running && !launch.parts.iter().any(|p| self.state(p) == State::Starting) {
                rows.push(Row::Launch { launch: launch.clone(), id: LaunchId::Favorite(i), state });
            }
            for (j, part) in launch.parts.iter().enumerate() {
                let before = rows.len();
                rows.extend(owned(Some((i, Some(j)))).map(server));
                if rows.len() == before {
                    let state = if state == State::Starting { state } else { self.state(part) };
                    rows.push(Row::Launch { launch: part.clone(), id: LaunchId::Part(i, j), state });
                }
            }
            rows.extend(owned(Some((i, None))).map(server));
        }
        rows.extend(owned(None).map(server));
        for (i, launch) in self.stopped.iter().enumerate() {
            let key = launch.key();
            // Relancé depuis, ou devenu favori : il est déjà plus haut.
            let shown = self.places().any(|(_, l)| l.key() == key)
                || self.servers.iter().any(|s| s.chain.contains(&key));
            if !shown {
                let (launch, id) = (launch.clone(), LaunchId::Stopped(i));
                rows.push(Row::Launch { launch, id, state: State::Stopped });
            }
        }
        rows
    }

    pub fn launch(&self, id: LaunchId) -> Option<&Launch> {
        match id {
            LaunchId::Favorite(i) => self.favorites.get(i),
            LaunchId::Part(i, j) => self.favorites.get(i)?.parts.get(j),
            LaunchId::Stopped(i) => self.stopped.get(i),
        }
    }

    /// Note qu'un lancement commence et renvoie ce qu'il faut lancer.
    pub fn start(&mut self, id: LaunchId) -> Option<Launch> {
        if let LaunchId::Stopped(i) = id {
            return (i < self.stopped.len()).then(|| self.stopped.remove(i));
        }
        let launch = self.launch(id)?.clone();
        let key = launch.key();
        self.starting.retain(|(k, at)| *k != key || at.elapsed() < START_LIMIT);
        // Double clic : le premier suffit.
        if self.starting.iter().any(|(k, _)| *k == key) {
            return None;
        }
        self.starting.push((key, Instant::now()));
        Some(launch)
    }

    /// Le terminal n'a pas pu s'ouvrir.
    pub fn start_failed(&mut self, launch: &Launch) {
        let key = launch.key();
        self.starting.retain(|(k, _)| *k != key);
    }

    /// Ajoute ou retire l'étoile d'un serveur en marche. Lancé avec d'autres par
    /// un favori, c'est ce favori entier qui est retiré.
    pub fn toggle_server(&mut self, server: &Server) -> Result<(), String> {
        let owners = self.owners();
        let place = self.servers.iter().position(|s| s.main == server.main);
        if let Some((i, _)) = place.and_then(|p| owners[p]) {
            self.favorites.remove(i);
            return self.save();
        }
        let launch = Launch::of(server).ok_or_else(|| {
            t(
                "Sa commande est illisible. Ajoutez plutôt son dossier avec « Ajouter un projet… ».",
                "Its command cannot be read. Add its folder with “Add a project…” instead.",
            )
            .to_owned()
        })?;
        self.add(launch)
    }

    /// Ajoute ou retire l'étoile d'une ligne arrêtée. Un favori retiré reste
    /// dans la liste, pour se raviser.
    pub fn toggle_launch(&mut self, id: LaunchId) -> Result<(), String> {
        match id {
            LaunchId::Favorite(i) if i < self.favorites.len() => {
                let launch = self.favorites.remove(i);
                self.remember(launch);
                self.save()
            }
            LaunchId::Part(i, j) if self.launch(id).is_some() => {
                let launch = self.favorites[i].parts.remove(j);
                self.remember(launch);
                self.save()
            }
            LaunchId::Stopped(i) if i < self.stopped.len() => {
                let launch = self.stopped.remove(i);
                self.add(launch)
            }
            _ => Ok(()),
        }
    }

    pub fn add(&mut self, launch: Launch) -> Result<(), String> {
        if self.favorites.iter().any(|f| f.key() == launch.key()) {
            return Ok(());
        }
        // Il a désormais sa propre ligne.
        let key = launch.key();
        self.favorites.iter_mut().for_each(|f| f.parts.retain(|p| p.key() != key));
        self.favorites.push(launch);
        self.save()
    }

    /// Windows ne montre ces serveurs que dans un menu, sans de quoi les retirer.
    #[cfg(any(target_os = "macos", test))]
    pub fn forget(&mut self, id: LaunchId) {
        if let LaunchId::Stopped(i) = id
            && i < self.stopped.len()
        {
            self.stopped.remove(i);
        }
    }

    /// Faux si l'arrêt est déjà en cours.
    pub fn stop_begins(&mut self, server: &Server) -> bool {
        if self.stopping.contains_key(&server.main.pid) {
            return false;
        }
        let owners = self.owners();
        let place = self.servers.iter().position(|s| s.main == server.main);
        let owner = place.and_then(|p| owners[p]);
        self.stopping.insert(server.main.pid, owner.is_some());
        if let Some((i, _)) = owner {
            // Arrêté pendant que les autres démarrent : on ne l'attend plus.
            let key = self.favorites[i].key();
            self.starting.retain(|(k, _)| *k != key);
        }
        true
    }

    pub fn stop_ends(&mut self, server: &Server, stopped: Option<Launch>) {
        let favorite = self.stopping.remove(&server.main.pid) == Some(true);
        // Un favori a déjà sa ligne.
        if !favorite && let Some(launch) = stopped {
            self.remember(launch);
        }
    }

    /// Ajoute en tête, sans doublon, et oublie les plus anciens.
    fn remember(&mut self, launch: Launch) {
        let key = launch.key();
        self.stopped.retain(|s| s.key() != key);
        self.stopped.insert(0, launch);
        self.stopped.truncate(STOPPED_KEPT);
    }
}

/// Vrai pour une autre app du même projet : autre script (`dev:web` et
/// `dev:admin`) ou autre sous-dossier (`apps/web` et `apps/admin`).
fn is_sibling(server: &Server, launch: &Launch, key: &Key) -> bool {
    let mut scripts = server.chain.iter().filter(|k| k.dir == key.dir).filter_map(Key::script).peekable();
    let other_script =
        key.script().is_some_and(|script| scripts.peek().is_some() && scripts.all(|s| s != script));
    let other_dir = matches!((&server.subdir, &launch.subdir), (Some(a), Some(b)) if a != b);
    other_script || other_dir
}

fn read(file: &Path) -> Vec<Launch> {
    let Ok(bytes) = std::fs::read(file) else {
        return Vec::new();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Array(list)) => list.iter().filter_map(Launch::from_json).collect(),
        _ => {
            // Illisible : on le met de côté plutôt que de l'écraser.
            let _ = std::fs::rename(file, file.with_extension("old"));
            Vec::new()
        }
    }
}

/// Écrit à côté puis remplace : une coupure ne laisse jamais un fichier tronqué.
fn write(file: &Path, favorites: &[Launch]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let list: Vec<Value> = favorites.iter().map(Launch::to_json).collect();
    let new = file.with_extension("new");
    // Une commande peut contenir un secret : lisible par l'utilisateur seul.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&new)?, format!("{:#}\n", Value::Array(list)).as_bytes())?;
    std::fs::rename(new, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Port;
    use crate::sys::Proc;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    fn server(pid: Pid, dir: &str, kind: &str, line: &str) -> Server {
        let proc = Proc { pid, ppid: 1, started_us: pid as u64 };
        Server {
            main: proc,
            stop: proc,
            project: dir.trim_start_matches('/').into(),
            subdir: None,
            branch: None,
            kind: kind.into(),
            dir: dir.into(),
            ports: vec![Port { number: 3000, host: "localhost".into() }],
            web: true,
            memory: 1,
            launch_dir: dir.into(),
            args: args(line),
            chain: vec![Key::new(Path::new(dir), &args(line))],
        }
    }

    fn shown(board: &Board) -> Vec<String> {
        let show = |r: &Row| match r {
            Row::Server { server, favorite, .. } => {
                format!("{}{}", if *favorite { "*" } else { "" }, server.main.pid)
            }
            Row::Launch { launch, id, state } => {
                let star = if matches!(id, LaunchId::Stopped(_)) { "" } else { "*" };
                format!("{star}{} {state:?}", launch.project)
            }
        };
        board.rows().iter().map(show).collect()
    }

    #[test]
    fn un_favori_garde_sa_place() {
        let mut board = Board::default();
        let (a, b) = (server(10, "/a", "Vite", "npm run dev"), server(20, "/b", "Next.js", "pnpm dev"));
        board.update(vec![a.clone(), b.clone()]);
        board.toggle_server(&b).unwrap();
        assert_eq!(shown(&board), ["*20", "10"]);

        // Arrêté puis relancé : toujours en haut, sans doublon parmi les arrêtés.
        assert!(board.stop_begins(&b) && !board.stop_begins(&b));
        board.stop_ends(&b, Launch::of(&b));
        board.update(vec![a.clone()]);
        assert_eq!(shown(&board), ["*b Stopped", "10"]);
        assert!(board.start(LaunchId::Favorite(0)).is_some());
        assert!(board.start(LaunchId::Favorite(0)).is_none(), "double clic");
        assert_eq!(shown(&board), ["*b Starting", "10"]);
        let again = server(30, "/b", "Next.js", "node /x/bin/pnpm run dev");
        board.update(vec![a.clone(), again.clone()]);
        assert_eq!(shown(&board), ["*30", "10"]);

        // Arrêté depuis son terminal, il peut repartir aussitôt.
        board.update(vec![a.clone()]);
        assert_eq!(shown(&board), ["*b Stopped", "10"]);
        board.toggle_launch(LaunchId::Favorite(0)).unwrap();
        assert_eq!(shown(&board), ["10", "b Stopped"]);
        board.toggle_launch(LaunchId::Stopped(0)).unwrap();
        assert_eq!(shown(&board), ["*b Stopped", "10"]);

        // Un serveur ordinaire arrêté rejoint le bas de la liste.
        board.stop_begins(&a);
        board.stop_ends(&a, Launch::of(&a));
        board.update(vec![]);
        assert_eq!(shown(&board), ["*b Stopped", "a Stopped"]);
        board.forget(LaunchId::Stopped(0));
        assert_eq!(shown(&board), ["*b Stopped"]);
    }

    #[test]
    fn reconnait_un_favori_lance_autrement() {
        let mut board = Board::default();
        let mut favorite = Launch::of(&server(1, "/a", "Vite", "pnpm dev")).unwrap();
        board.add(favorite.clone()).unwrap();
        let direct = server(2, "/a", "Vite", "node /a/node_modules/.bin/vite --port 4000");
        board.update(vec![direct.clone()]);
        assert_eq!(shown(&board), ["*2"]);
        // Un autre outil du même dossier, ou un doute entre deux : ce n'est pas lui.
        board.update(vec![server(3, "/a", "Wrangler", "wrangler dev")]);
        assert_eq!(shown(&board), ["*a Stopped", "3"]);
        board.update(vec![direct.clone(), server(4, "/a", "Vite", "node vite.js")]);
        assert_eq!(shown(&board), ["*a Stopped", "2", "4"]);

        // Un lanceur commun à deux serveurs (`turbo dev`) les tient tous les deux.
        let (mut x, mut y) =
            (server(5, "/a/x", "Vite", "node vite"), server(6, "/a/y", "Astro", "node astro"));
        for s in [&mut x, &mut y] {
            s.chain.push(favorite.key());
        }
        board.update(vec![x, y]);
        assert_eq!(shown(&board), ["*5", "*6"]);

        // Le type inconnu à l'ajout est appris du serveur.
        favorite.kind.clear();
        board = Board::default();
        board.add(favorite).unwrap();
        board.update(vec![server(7, "/a", "Vite", "pnpm dev")]);
        assert_eq!(board.favorites[0].kind, "Vite");
    }

    #[test]
    fn ne_confond_pas_deux_apps_du_meme_projet() {
        let web = server(1, "/a", "Vite", "pnpm dev:web");
        let admin = server(2, "/a", "Vite", "pnpm run dev:admin");
        let mut board = Board::default();
        board.add(Launch::of(&web).unwrap()).unwrap();
        board.update(vec![admin.clone()]);
        assert_eq!(shown(&board), ["*a Stopped", "2"]);
        // Son étoile l'ajoute, sans retirer l'autre.
        board.toggle_server(&admin).unwrap();
        assert_eq!(shown(&board), ["*a Stopped", "*2"]);
        board.update(vec![]);
        assert_eq!(shown(&board), ["*a Stopped", "*a Stopped"]);
        // Seul en favori, le même script lancé par un autre outil est reconnu.
        board.toggle_launch(LaunchId::Favorite(1)).unwrap();
        board.update(vec![server(3, "/a", "Vite", "npm run dev:web")]);
        assert_eq!(shown(&board), ["*3", "a Stopped"]);

        // Lancées sans script, elles se distinguent par leur sous-dossier.
        let mut web = server(4, "/a", "Vite", "node vite.js web");
        let mut admin = server(5, "/a", "Vite", "node vite.js admin");
        (web.subdir, admin.subdir) = (Some("apps/web".into()), Some("apps/admin".into()));
        board = Board::default();
        board.add(Launch::of(&web).unwrap()).unwrap();
        board.update(vec![admin]);
        assert_eq!(shown(&board), ["*a Stopped", "5"]);
    }

    #[test]
    fn un_favori_montre_ses_serveurs_un_par_un() {
        let mut board = Board::default();
        let all = Launch::of(&server(1, "/a", "", "turbo dev")).unwrap();
        board.add(all.clone()).unwrap();
        let part = |pid, dir, kind| {
            let mut s = server(pid, dir, kind, "pnpm run dev");
            s.chain.push(all.key());
            s
        };
        let (x, y) = (part(5, "/a/x", "Vite"), part(6, "/a/y", "Astro"));
        // Le premier arrivé semble seul : son lanceur n'est pas encore partagé.
        let mut alone = x.clone();
        (alone.launch_dir, alone.args) = ("/a".into(), args("turbo dev"));
        board.update(vec![alone]);
        assert_eq!(shown(&board), ["*5"]);
        board.update(vec![x.clone(), y.clone()]);
        assert_eq!(shown(&board), ["*5", "*6"]);

        // Chacun garde sa ligne une fois arrêté, et repart seul.
        board.stop_begins(&x);
        board.stop_ends(&x, Launch::of(&x));
        board.update(vec![y.clone()]);
        assert_eq!(shown(&board), ["*a/x Stopped", "*6"]);
        assert_eq!(board.start(LaunchId::Part(0, 0)).unwrap().dir, Path::new("/a/x"));
        assert_eq!(shown(&board), ["*a/x Starting", "*6"]);
        let x = server(7, "/a/x", "Vite", "pnpm run dev");
        board.update(vec![y, x]);
        assert_eq!(shown(&board), ["*7", "*6"]);

        // Tout est arrêté : tout lancer, ou un seul.
        board.update(vec![]);
        assert_eq!(shown(&board), ["*a Stopped", "*a/x Stopped", "*a/y Stopped"]);
        assert_eq!(Launch::from_json(&board.favorites[0].to_json()).as_ref(), Some(&board.favorites[0]));
        assert!(board.start(LaunchId::Favorite(0)).is_some());
        board.update(vec![part(8, "/a/x", "Vite")]);
        assert_eq!(shown(&board), ["*8", "*a/y Starting"]);
        board.update(vec![part(8, "/a/x", "Vite"), part(9, "/a/y", "Astro")]);
        assert!(board.starting.is_empty());

        // Une commande modifiée remplace l'ancienne.
        let mut changed = server(10, "/a/y", "Astro", "pnpm run dev --port 4000");
        changed.chain.push(all.key());
        board.update(vec![part(8, "/a/x", "Vite"), changed]);
        assert_eq!(shown(&board), ["*8", "*10"]);

        // Retirer un serveur arrêté laisse les autres en favori.
        board.update(vec![]);
        board.toggle_launch(LaunchId::Part(0, 1)).unwrap();
        assert_eq!(shown(&board), ["*a Stopped", "*a/x Stopped", "a/y Stopped"]);
        board.toggle_launch(LaunchId::Stopped(0)).unwrap();
        assert_eq!(shown(&board), ["*a Stopped", "*a/x Stopped", "*a/y Stopped"]);
        assert_eq!(board.favorites.len(), 2);
    }

    #[test]
    fn garde_les_favoris_sur_le_disque() {
        let dir = std::env::temp_dir().join(format!("vigie-favoris-{}", sys::own_pid()));
        let file = dir.join("favorites.json");
        assert!(read(&file).is_empty());
        let mut board = Board { file: Some(file.clone()), ..Board::default() };
        board.add(Launch::of(&server(1, "/é \"a\"", "Vite", "pnpm dev")).unwrap()).unwrap();
        let kept = read(&file);
        std::fs::write(&file, "[{").unwrap();
        let broken = read(&file);
        let saved = file.with_extension("old").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(kept, board.favorites);
        assert!(broken.is_empty() && saved);
    }
}
