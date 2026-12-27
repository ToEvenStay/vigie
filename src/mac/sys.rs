//! Accès bas niveau aux processus macOS via libproc et sysctl.
//! Aucun programme externe (`lsof`, `ps`) n'est lancé.

use libc::{c_int, c_void, pid_t};
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
use objc2_foundation::NSLocale;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub type Pid = pid_t;

const PROC_PIDFDSOCKETINFO: c_int = 3;
const PROX_FDTYPE_SOCKET: u32 = 2;

/// Décalages dans `struct socket_fdinfo` (<sys/proc_info.h>), que la crate
/// `libc` n'expose pas. Cette structure fait partie de l'ABI publique de macOS.
mod socket_fdinfo {
    pub const SIZE: usize = 792;
    pub const KIND: usize = 256;
    pub const LOCAL_PORT: usize = 268;
    pub const VFLAG: usize = 288;
    pub const LOCAL_ADDR: usize = 312;
    pub const TCP_STATE: usize = 344;

    pub const KIND_TCP: i32 = 2;
    pub const STATE_LISTEN: i32 = 1;
    pub const VFLAG_IPV4: u8 = 1;
}

/// Identité d'un processus. Le couple (pid, démarrage) évite de confondre
/// deux processus si macOS réutilise un pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: pid_t,
    pub ppid: pid_t,
    /// Heure de démarrage en microsecondes depuis l'époque Unix.
    pub started_us: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Listener {
    pub port: u16,
    pub addr: IpAddr,
}

pub fn proc_info(pid: pid_t) -> Option<Proc> {
    Some(proc_of(&bsd_info(pid)?))
}

fn proc_of(info: &libc::proc_bsdinfo) -> Proc {
    let started_us = info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec;
    Proc { pid: info.pbi_pid as pid_t, ppid: info.pbi_ppid as pid_t, started_us }
}

fn bsd_info(pid: pid_t) -> Option<libc::proc_bsdinfo> {
    const SIZE: c_int = size_of::<libc::proc_bsdinfo>() as c_int;
    // SAFETY: `proc_bsdinfo` est une structure C sans invariant, et la taille
    // passée est celle du tampon.
    let (n, info) = unsafe {
        let mut info: libc::proc_bsdinfo = zeroed();
        let ptr = (&raw mut info).cast::<c_void>();
        let n = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, ptr, SIZE);
        (n, info)
    };
    // Un zombie n'attend plus que d'être ramassé par son parent : il est mort.
    (n == SIZE && info.pbi_status != libc::SZOMB).then_some(info)
}

pub fn own_pid() -> Pid {
    std::process::id() as Pid
}

/// Tous les processus de l'utilisateur courant.
pub fn user_procs() -> Vec<Proc> {
    user_infos().map(|info| proc_of(&info)).collect()
}

fn user_infos() -> impl Iterator<Item = libc::proc_bsdinfo> {
    // SAFETY: appels libproc avec des tampons dont la taille est exacte.
    let pids = unsafe {
        let estimate = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize;
        let mut pids: Vec<pid_t> = vec![0; estimate + 64];
        let bytes = (pids.len() * size_of::<pid_t>()) as c_int;
        let n = libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes).max(0) as usize;
        pids.truncate(n);
        pids
    };
    let uid = unsafe { libc::getuid() };
    pids.into_iter().filter(|&pid| pid > 0).filter_map(bsd_info).filter(move |info| info.pbi_uid == uid)
}

/// Un programme en cours : le nom change si le processus en exécute un autre.
#[derive(PartialEq)]
struct Program {
    started_us: u64,
    name: [libc::c_char; 16],
}

thread_local! {
    /// Programmes déjà triés par `listening`, et s'ils sont gardés.
    static SORTED: RefCell<HashMap<Pid, (Program, bool)>> = RefCell::default();
}

/// Ports TCP en écoute, pour les seuls programmes dont `keep` accepte le chemin.
/// Lire les chemins et les fichiers ouverts est de loin le plus coûteux : chaque
/// programme n'est trié qu'une fois, et un navigateur n'est jamais fouillé.
/// `keep` doit donc toujours donner la même réponse.
pub fn listening(keep: fn(&Path) -> bool) -> Vec<(Pid, Listener)> {
    SORTED.with_borrow_mut(|sorted| {
        let mut before = std::mem::take(sorted);
        for info in user_infos() {
            let Proc { pid, started_us, .. } = proc_of(&info);
            let program = Program { started_us, name: info.pbi_comm };
            let known = before.remove(&pid).filter(|(p, _)| *p == program).map(|(_, kept)| kept);
            // Un chemin illisible sera relu la fois suivante.
            if let Some(kept) = known.or_else(|| Some(keep(&exe_path(pid)?))) {
                sorted.insert(pid, (program, kept));
            }
        }
        let kept = sorted.iter().filter(|(_, (_, kept))| *kept);
        kept.flat_map(|(&pid, _)| listeners_of(pid).into_iter().map(move |l| (pid, l))).collect()
    })
}

fn listeners_of(pid: pid_t) -> Vec<Listener> {
    let entry = size_of::<libc::proc_fdinfo>();
    // SAFETY: tampon dimensionné par le premier appel ; `n` borne la lecture.
    let fds = unsafe {
        let need = libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0);
        if need <= 0 {
            return Vec::new();
        }
        let mut fds: Vec<libc::proc_fdinfo> = vec![zeroed(); need as usize / entry + 16];
        let bytes = (fds.len() * entry) as c_int;
        let ptr = fds.as_mut_ptr().cast();
        let n = libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, ptr, bytes);
        fds.truncate(n.max(0) as usize / entry);
        fds
    };
    fds.iter()
        .filter(|fd| fd.proc_fdtype == PROX_FDTYPE_SOCKET)
        .filter_map(|fd| socket_listener(pid, fd.proc_fd))
        .collect()
}

fn socket_listener(pid: pid_t, fd: i32) -> Option<Listener> {
    use socket_fdinfo as s;
    // Aligné sur 8 octets comme la structure C.
    let mut words = [0u64; s::SIZE / 8];
    // SAFETY: le tampon fait exactement `SIZE` octets.
    let n = unsafe {
        let ptr = words.as_mut_ptr().cast();
        libc::proc_pidfdinfo(pid, fd, PROC_PIDFDSOCKETINFO, ptr, s::SIZE as c_int)
    };
    if n != s::SIZE as c_int {
        return None;
    }
    // SAFETY: relecture du même tampon en octets.
    let buf: &[u8; s::SIZE] = unsafe { &*words.as_ptr().cast() };
    let int = |at: usize| i32::from_ne_bytes(buf[at..at + 4].try_into().unwrap());
    if int(s::KIND) != s::KIND_TCP || int(s::TCP_STATE) != s::STATE_LISTEN {
        return None;
    }
    let port = u16::from_be_bytes([buf[s::LOCAL_PORT], buf[s::LOCAL_PORT + 1]]);
    let raw: [u8; 16] = buf[s::LOCAL_ADDR..s::LOCAL_ADDR + 16].try_into().unwrap();
    // Une socket IPv6 « double pile » porte les deux drapeaux et l'adresse `::`.
    let v6 = Ipv6Addr::from(raw);
    let addr = if buf[s::VFLAG] == s::VFLAG_IPV4 {
        IpAddr::V4(Ipv4Addr::new(raw[12], raw[13], raw[14], raw[15]))
    } else {
        IpAddr::V6(v6)
    };
    (port != 0).then_some(Listener { port, addr })
}

pub fn exe_path(pid: pid_t) -> Option<PathBuf> {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: la taille passée est celle du tampon.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| PathBuf::from(OsStr::from_bytes(&buf[..n as usize])))
}

pub fn cwd(pid: pid_t) -> Option<PathBuf> {
    const SIZE: c_int = size_of::<libc::proc_vnodepathinfo>() as c_int;
    // SAFETY: structure C sans invariant, taille exacte. `vip_path` est un
    // tableau contigu de MAXPATHLEN octets.
    unsafe {
        let mut info: libc::proc_vnodepathinfo = zeroed();
        let ptr = (&raw mut info).cast();
        if libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, ptr, SIZE) != SIZE {
            return None;
        }
        let path = &info.pvi_cdir.vip_path;
        let bytes = std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), size_of_val(path));
        let len = bytes.iter().position(|&b| b == 0)?;
        (len > 0).then(|| PathBuf::from(OsStr::from_bytes(&bytes[..len])))
    }
}

/// Arguments de la commande. Les variables d'environnement, présentes dans le
/// même tampon et parfois secrètes, ne sont jamais lues.
pub fn args(pid: pid_t) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = 0usize;
    // SAFETY: protocole sysctl habituel, taille puis contenu.
    let buf = unsafe {
        let null = std::ptr::null_mut();
        if libc::sysctl(mib.as_mut_ptr(), 3, null, &mut size, null, 0) != 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; size];
        if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut size, null, 0) != 0 {
            return Vec::new();
        }
        buf.truncate(size);
        buf
    };
    parse_args(&buf)
}

/// Format : argc (i32), chemin de l'exécutable, zéros de bourrage, arguments.
fn parse_args(buf: &[u8]) -> Vec<String> {
    let Some((argc, rest)) = buf.split_first_chunk::<4>() else {
        return Vec::new();
    };
    let argc = i32::from_ne_bytes(*argc).max(0) as usize;
    let Some(end) = rest.iter().position(|&b| b == 0) else {
        return Vec::new();
    };
    let rest = &rest[end..];
    let start = rest.iter().position(|&b| b != 0).unwrap_or(rest.len());
    rest[start..]
        .split(|&b| b == 0)
        .take(argc)
        .map(|a| String::from_utf8_lossy(a).trim_end().to_owned())
        .collect()
}

/// Demande au processus de se fermer, ou l'y force.
pub fn end(pid: Pid, force: bool) {
    // SAFETY: simple envoi de signal ; `pid` est strictement positif.
    unsafe { libc::kill(pid, if force { libc::SIGKILL } else { libc::SIGTERM }) };
}

/// Mémoire propre au processus, en octets, comme dans le Moniteur d'activité.
pub fn memory(pid: Pid) -> u64 {
    // SAFETY: `rusage_info_v0` est la structure que remplit cette version de l'appel.
    unsafe {
        let mut info: libc::rusage_info_v0 = zeroed();
        let ptr = (&raw mut info).cast();
        if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, ptr) == 0 { info.ri_phys_footprint } else { 0 }
    }
}

/// Processus que macOS tient pour responsable de celui-ci. Cette fonction n'est
/// pas documentée : si elle disparaît, seul « Afficher Terminal » disparaît.
fn responsible(pid: Pid) -> Option<Pid> {
    // SAFETY: la signature est celle de libsystem ; le pointeur est vérifié.
    let found = unsafe {
        let f = libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr());
        if f.is_null() {
            return None;
        }
        std::mem::transmute::<*mut c_void, unsafe extern "C" fn(pid_t) -> pid_t>(f)(pid)
    };
    (found > 0).then_some(found)
}

/// Application depuis laquelle un serveur a été lancé : Terminal, éditeur…
pub struct Owner {
    pub name: String,
    app: PathBuf,
}

impl Owner {
    /// Remonte les parents jusqu'à une application visible dans le Dock. Le
    /// Terminal intercale un processus de root, illisible : on suit alors
    /// l'application que macOS tient pour responsable.
    pub fn of(pid: Pid) -> Option<Owner> {
        let mut current = pid;
        for _ in 0..32 {
            if let Some(owner) = Owner::app(current) {
                return Some(owner);
            }
            current = match proc_info(current) {
                Some(p) if proc_info(p.ppid).is_some() => p.ppid,
                _ => responsible(current).filter(|&r| r != current)?,
            };
        }
        None
    }

    fn app(pid: Pid) -> Option<Owner> {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular || pid == own_pid() {
            return None;
        }
        let path = app.bundleURL()?.path()?.to_string();
        Some(Owner { name: app.localizedName()?.to_string(), app: path.into() })
    }

    pub fn show(&self) -> bool {
        open(self.app.as_os_str())
    }
}

/// Lance une commande dans le terminal par défaut, sans le mettre au premier plan.
/// Un fichier `.command` évite de demander le droit de piloter le Terminal ; il
/// s'efface en démarrant.
pub fn run_in_terminal(dir: &Path, command: &[String]) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let unique = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let file = std::env::temp_dir().join(format!("vigie-{unique}.command"));
    let script = terminal_script(dir, command);
    let mut options = std::fs::OpenOptions::new();
    let written = options
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, script.as_bytes()));
    written.is_ok() && run_open(&["-g".as_ref(), file.as_os_str()])
}

fn terminal_script(dir: &Path, command: &[String]) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
    let command: Vec<String> = command.iter().map(|a| quote(a)).collect();
    let dir = quote(&dir.to_string_lossy());
    format!("#!/bin/sh\nrm -f -- \"$0\"\ncd -- {dir} || exit 1\nexec {}\n", command.join(" "))
}

pub fn open(target: &OsStr) -> bool {
    run_open(&[target])
}

fn run_open(args: &[&OsStr]) -> bool {
    std::process::Command::new("/usr/bin/open").args(args).status().is_ok_and(|s| s.success())
}

/// Dossier où garder les favoris.
pub fn data_dir() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join("Library/Application Support/Vigie"))
}

/// Langue préférée, par exemple `fr-FR`.
pub fn language() -> String {
    NSLocale::preferredLanguages().firstObject().map(|l| l.to_string()).unwrap_or_default()
}

/// Exécutable embarqué dans une application (`Foo.app`). Python est l'exception :
/// son interpréteur se trouve lui-même dans un `Python.app`.
pub fn is_embedded(exe: &Path) -> bool {
    let exe = exe.to_string_lossy();
    exe.contains(".app/Contents/") && !exe.contains("/Python.app/Contents/MacOS/")
}

/// Programme fourni par le système, qui ne vient donc pas d'un projet.
pub fn is_installed(exe: &Path) -> bool {
    let system = ["/System", "/usr/bin", "/usr/sbin", "/usr/libexec", "/bin", "/sbin", "/Library/Apple"];
    system.iter().any(|s| exe.starts_with(s))
}

/// Dossier de travail des services, pas d'un projet.
pub fn is_system_dir(cwd: &Path) -> bool {
    cwd == Path::new("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn voit_ses_propres_ports() {
        let v4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = TcpListener::bind("[::1]:0").unwrap();
        let found = listeners_of(own_pid());
        for l in [&v4, &v6] {
            let a = l.local_addr().unwrap();
            assert!(found.contains(&Listener { port: a.port(), addr: a.ip() }), "{a} dans {found:?}");
        }
    }

    #[test]
    fn lit_son_propre_processus() {
        let pid = std::process::id() as pid_t;
        assert_eq!(cwd(pid), std::env::current_dir().ok());
        assert_eq!(args(pid), std::env::args().collect::<Vec<_>>());
        assert_eq!(proc_info(pid).unwrap().ppid, unsafe { libc::getppid() });
    }

    #[test]
    fn relance_sans_deformer_la_commande() {
        let dir = std::env::temp_dir().join(format!("vigie l'essai {}", own_pid()));
        std::fs::create_dir_all(&dir).unwrap();
        let command = ["/bin/echo", "a b", "$HOME", "l'été", "; ls"].map(str::to_owned);
        let file = dir.join("essai.command");
        std::fs::write(&file, terminal_script(&dir, &command)).unwrap();
        let out = std::process::Command::new("/bin/sh").arg(&file).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "a b $HOME l'été ; ls\n");
        assert!(!file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mesure_sa_memoire() {
        assert!((1..500).contains(&(memory(own_pid()) / 1_000_000)));
    }

    #[test]
    fn ne_lit_pas_l_environnement() {
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend(b"/bin/node\0\0\0\0node\0vite\0SECRET=1\0");
        assert_eq!(parse_args(&buf), ["node", "vite"]);
        assert!(parse_args(&[1, 0]).is_empty());
    }
}
