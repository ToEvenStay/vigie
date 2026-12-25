//! Accès bas niveau aux processus Windows. Aucun programme externe
//! (`netstat`, `taskkill`) n'est lancé.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString, c_void};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LocalFree, STILL_ACTIVE};
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::ProcessStatus::{
    K32EnumProcesses, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess,
    OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ,
    QueryFullProcessImageNameW, TerminateProcess,
};
use windows_sys::Win32::UI::Shell::{CommandLineToArgvW, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE,
    SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
};

/// Les identifiants Windows tiennent sur 31 bits.
pub type Pid = i32;

/// Classes d'information et décalages 64 bits du PEB, absents de `windows-sys`.
const PROCESS_BASIC: i32 = 0;
const PROCESS_COMMAND_LINE: i32 = 60;
const PEB_PARAMETERS: usize = 0x20;
const PARAMETERS_CURRENT_DIRECTORY: usize = 0x38;

/// Écart entre l'époque Windows (1601) et l'époque Unix, en microsecondes.
const UNIX_EPOCH_US: u64 = 11_644_473_600_000_000;

/// Identité d'un processus. Le couple (pid, démarrage) évite de confondre
/// deux processus si Windows réutilise un pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: Pid,
    pub ppid: Pid,
    /// Heure de démarrage en microsecondes depuis l'époque Unix.
    pub started_us: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Listener {
    pub port: u16,
    pub addr: IpAddr,
}

/// Référence vers un processus, fermée automatiquement.
struct Handle(HANDLE);

impl Handle {
    fn open(pid: Pid, access: u32) -> Option<Handle> {
        // SAFETY: appel sans pointeur ; un échec renvoie un pointeur nul.
        let handle = unsafe { OpenProcess(access, 0, pid as u32) };
        (!handle.is_null()).then_some(Handle(handle))
    }

    fn query(pid: Pid) -> Option<Handle> {
        Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)
    }

    /// Champs de PROCESS_BASIC_INFORMATION : le PEB est en 1, le parent en 5.
    fn basic(&self) -> Option<[usize; 6]> {
        let mut info = [0usize; 6];
        let size = size_of_val(&info) as u32;
        // SAFETY: tampon de la taille exacte de la structure 64 bits.
        let status = unsafe {
            NtQueryInformationProcess(self.0, PROCESS_BASIC, info.as_mut_ptr().cast(), size, null_mut())
        };
        (status >= 0).then_some(info)
    }

    /// Lit `N` octets dans la mémoire du processus.
    fn read(&self, address: usize, buf: &mut [u8]) -> Option<()> {
        // SAFETY: la taille est celle du tampon ; une adresse invalide échoue proprement.
        let ok = unsafe {
            ReadProcessMemory(
                self.0,
                address as *const c_void,
                buf.as_mut_ptr().cast(),
                buf.len(),
                null_mut(),
            )
        };
        (ok != 0).then_some(())
    }

    fn read_usize(&self, address: usize) -> Option<usize> {
        let mut bytes = [0u8; 8];
        self.read(address, &mut bytes)?;
        Some(u64::from_le_bytes(bytes) as usize)
    }

    /// Jeton de l'utilisateur du processus. Le tampon contient un TOKEN_USER
    /// dont le SID pointe à l'intérieur du même tampon.
    fn user(&self) -> Option<Vec<u64>> {
        let mut token = null_mut();
        // SAFETY: le jeton est fermé par `Handle` ; la taille passée est celle du tampon.
        unsafe {
            if OpenProcessToken(self.0, TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let token = Handle(token);
            let mut buf = vec![0u64; 32];
            let mut size = 0;
            let bytes = (buf.len() * 8) as u32;
            let ok = GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), bytes, &mut size);
            (ok != 0).then_some(buf)
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: référence valide, fermée une seule fois.
        unsafe { CloseHandle(self.0) };
    }
}

fn is_mine(process: &Handle) -> bool {
    static ME: OnceLock<Option<Vec<u64>>> = OnceLock::new();
    // SAFETY: GetCurrentProcess renvoie une pseudo-référence, sans effet à fermer.
    let me = ME.get_or_init(|| Handle(unsafe { GetCurrentProcess() }).user());
    let (Some(me), Some(other)) = (me, process.user()) else {
        return false;
    };
    // SAFETY: les deux tampons contiennent un TOKEN_USER valide.
    unsafe {
        let sid = |buf: &[u64]| (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        EqualSid(sid(me), sid(&other)) != 0
    }
}

fn info(pid: Pid, process: &Handle) -> Option<Proc> {
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut a, mut b, mut c) = (zero, zero, zero, zero);
    let mut code = 0;
    // SAFETY: tous les pointeurs visent des variables locales.
    let ok = unsafe {
        GetProcessTimes(process.0, &mut created, &mut a, &mut b, &mut c) != 0
            && GetExitCodeProcess(process.0, &mut code) != 0
    };
    // Un processus terminé reste visible tant que quelqu'un en garde une référence.
    if !ok || code != STILL_ACTIVE as u32 {
        return None;
    }
    let ticks = (created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64;
    Some(Proc {
        pid,
        ppid: process.basic()?[5] as Pid,
        started_us: (ticks / 10).saturating_sub(UNIX_EPOCH_US),
    })
}

pub fn proc_info(pid: Pid) -> Option<Proc> {
    info(pid, &Handle::query(pid)?)
}

pub fn own_pid() -> Pid {
    std::process::id() as Pid
}

/// Tous les processus de l'utilisateur courant.
pub fn user_procs() -> Vec<Proc> {
    let mut pids = vec![0u32; 4096];
    let mut bytes = 0;
    // SAFETY: la taille passée est celle du tampon.
    unsafe { K32EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut bytes) };
    pids.truncate(bytes as usize / 4);
    let mut procs: Vec<Proc> = pids
        .into_iter()
        .filter(|&pid| pid != 0)
        .filter_map(|pid| {
            let process = Handle::query(pid as Pid)?;
            is_mine(&process).then(|| info(pid as Pid, &process))?
        })
        .collect();
    // Windows ne met pas à jour le parent quand il disparaît : son numéro peut
    // désigner un processus plus récent, sans aucun lien.
    let started: HashMap<Pid, u64> = procs.iter().map(|p| (p.pid, p.started_us)).collect();
    for p in &mut procs {
        if started.get(&p.ppid).is_none_or(|&parent| parent > p.started_us) {
            p.ppid = 0;
        }
    }
    procs
}

/// Ports TCP sur lesquels écoutent ces processus.
pub fn listeners(pids: impl Iterator<Item = Pid>) -> HashMap<Pid, Vec<Listener>> {
    let mut found: HashMap<Pid, Vec<Listener>> = pids.map(|pid| (pid, Vec::new())).collect();
    let mut add = |pid: u32, port: u32, addr: IpAddr| {
        // Le port est en ordre réseau dans les deux premiers octets.
        let port = u16::from_be(port as u16);
        if let Some(list) = found.get_mut(&(pid as Pid)) {
            list.push(Listener { port, addr });
        }
    };
    for row in tcp_table::<MIB_TCPROW_OWNER_PID>(AF_INET as u32) {
        add(row.dwOwningPid, row.dwLocalPort, Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).into());
    }
    for row in tcp_table::<MIB_TCP6ROW_OWNER_PID>(AF_INET6 as u32) {
        add(row.dwOwningPid, row.dwLocalPort, Ipv6Addr::from(row.ucLocalAddr).into());
    }
    found.retain(|_, list| !list.is_empty());
    for list in found.values_mut() {
        list.sort();
        list.dedup();
    }
    found
}

/// Table des ports en écoute : un nombre de lignes, puis les lignes.
fn tcp_table<Row: Copy>(family: u32) -> Vec<Row> {
    let mut size = 32 * 1024;
    // La table peut grandir entre deux appels : on recommence avec la taille indiquée.
    for _ in 0..5 {
        let mut buf = vec![0u32; size as usize / 4 + 1];
        // SAFETY: `size` ne dépasse pas la taille du tampon, aligné sur 4 octets
        // comme les deux structures lues.
        unsafe {
            let ptr = buf.as_mut_ptr();
            let class = TCP_TABLE_OWNER_PID_LISTENER;
            if GetExtendedTcpTable(ptr.cast(), &mut size, 0, family, class, 0) == 0 {
                let rows = ptr.add(1).cast::<Row>();
                return std::slice::from_raw_parts(rows, buf[0] as usize).to_vec();
            }
        }
    }
    Vec::new()
}

pub fn exe_path(pid: Pid) -> Option<PathBuf> {
    let process = Handle::query(pid)?;
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: `len` est la taille du tampon, puis la longueur écrite.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| OsString::from_wide(&buf[..len as usize]).into())
}

/// Dossier courant, lu dans les paramètres du processus. Windows n'offre pas
/// d'autre moyen. Les variables d'environnement, voisines, ne sont jamais lues.
pub fn cwd(pid: Pid) -> Option<PathBuf> {
    let process = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)?;
    let peb = process.basic()?[1];
    let parameters = process.read_usize(peb + PEB_PARAMETERS)?;
    // UNICODE_STRING : longueur en octets sur 16 bits, puis adresse du texte.
    let string = parameters + PARAMETERS_CURRENT_DIRECTORY;
    let len = process.read_usize(string)? & 0xffff;
    let mut bytes = vec![0u8; len & !1];
    process.read(process.read_usize(string + 8)?, &mut bytes)?;
    let wide: Vec<u16> = bytes.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let path = PathBuf::from(OsString::from_wide(&wide));
    // Windows garde une barre finale : `components` la retire.
    (!wide.is_empty()).then(|| path.components().collect())
}

/// Arguments de la commande.
pub fn args(pid: Pid) -> Vec<String> {
    let Some(process) = Handle::query(pid) else {
        return Vec::new();
    };
    // UNICODE_STRING suivi du texte : 64 Ko au plus.
    let mut buf = vec![0u64; 8200];
    // SAFETY: la taille passée est celle du tampon, qui reste vivant pendant la
    // lecture. Il finit par des zéros, donc le texte est bien terminé.
    unsafe {
        let ptr = buf.as_mut_ptr().cast::<c_void>();
        let size = (buf.len() * 8 - 8) as u32;
        if NtQueryInformationProcess(process.0, PROCESS_COMMAND_LINE, ptr, size, null_mut()) < 0 {
            return Vec::new();
        }
        let len = (buf[0] & 0xffff) as usize / 2;
        let text = buf[1] as *const u16;
        if len == 0 || text.is_null() {
            return Vec::new();
        }
        let mut line = std::slice::from_raw_parts(text, len).to_vec();
        line.push(0);
        let mut count = 0;
        let argv = CommandLineToArgvW(line.as_ptr(), &mut count);
        if argv.is_null() {
            return Vec::new();
        }
        let args = (0..count as usize).map(|i| from_wide_ptr(*argv.add(i))).collect();
        LocalFree(argv.cast());
        args
    }
}

/// SAFETY: `ptr` doit viser un texte UTF-16 terminé par un zéro.
unsafe fn from_wide_ptr(ptr: *const u16) -> String {
    unsafe {
        let len = (0..).take_while(|&i| *ptr.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

/// Termine le processus. Windows n'a pas d'équivalent de SIGTERM qui vise un
/// seul serveur : Ctrl+C toucherait aussi le terminal où il tourne.
pub fn end(pid: Pid, _force: bool) {
    if let Some(process) = Handle::open(pid, PROCESS_TERMINATE) {
        // SAFETY: référence valide, ouverte avec le droit nécessaire.
        unsafe { TerminateProcess(process.0, 1) };
    }
}

/// Mémoire propre au processus, en octets. La mémoire réservée mais jamais
/// utilisée, et celle partagée avec d'autres, gonfleraient chacune un des deux chiffres.
pub fn memory(pid: Pid) -> u64 {
    let Some(process) = Handle::query(pid) else {
        return 0;
    };
    let mut info = PROCESS_MEMORY_COUNTERS_EX::default();
    info.cb = size_of_val(&info) as u32;
    // SAFETY: la taille annoncée est celle de la version étendue de la structure.
    let ok = unsafe { K32GetProcessMemoryInfo(process.0, (&raw mut info).cast(), info.cb) };
    if ok != 0 { info.PrivateUsage.min(info.WorkingSetSize) as u64 } else { 0 }
}

/// Application depuis laquelle un serveur a été lancé : terminal, éditeur…
pub struct Owner {
    pub name: String,
    window: usize,
}

impl Owner {
    /// Le premier ancêtre qui possède une fenêtre visible.
    pub fn of(pid: Pid) -> Option<Owner> {
        let windows = visible_windows();
        let mut current = proc_info(pid)?;
        for _ in 0..32 {
            let parent = proc_info(current.ppid)?;
            // Un numéro réutilisé par un processus plus récent n'est pas un parent.
            if parent.started_us > current.started_us {
                return None;
            }
            current = parent;
            // Relancé par Vigie : la console n'a alors pas d'autre parent.
            if current.pid == own_pid() {
                return None;
            }
            let name = exe_path(current.pid)?.file_stem()?.to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("explorer") {
                return None;
            }
            if let Some(&(_, window)) = windows.iter().find(|(pid, _)| *pid == current.pid) {
                let name = match name.to_lowercase().as_str() {
                    "windowsterminal" => "Terminal".into(),
                    "code" => "VS Code".into(),
                    "powershell" | "pwsh" => "PowerShell".into(),
                    _ => name,
                };
                return Some(Owner { name, window });
            }
        }
        None
    }

    pub fn show(&self) -> bool {
        let window = self.window as HWND;
        // SAFETY: une fenêtre fermée entre-temps fait seulement échouer l'appel.
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window) != 0
        }
    }
}

/// Fenêtres visibles et processus qui les possèdent, de la plus proche à la plus lointaine.
fn visible_windows() -> Vec<(Pid, usize)> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` est le vecteur passé à EnumWindows, qui attend la fin.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            if IsWindowVisible(window) != 0 && GetWindowTextLengthW(window) > 0 {
                (*(list as *mut Vec<(Pid, usize)>)).push((pid as Pid, window as usize));
            }
        }
        1
    }
    let mut list = Vec::new();
    // SAFETY: `add` ne garde pas le pointeur après l'appel.
    unsafe { EnumWindows(Some(add), (&raw mut list) as LPARAM) };
    list
}

/// Lance une commande dans une nouvelle console, qui reste ouverte à la fin
/// pour laisser lire une éventuelle erreur.
pub fn run_in_terminal(dir: &Path, command: &[String]) -> bool {
    use std::os::windows::process::CommandExt;
    let shell = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
    std::process::Command::new(shell)
        .raw_arg(format!("/s /k \"{}\"", command_line(command)))
        .current_dir(dir)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .is_ok()
}

/// Les guillemets protègent aussi `&` et `|`, que cmd interpréterait.
fn command_line(command: &[String]) -> String {
    let safe = |c: char| c.is_alphanumeric() || "\\/:.-_=@+,".contains(c);
    let quote = |a: &String| {
        if !a.is_empty() && a.chars().all(safe) {
            return a.clone();
        }
        // Une barre finale annulerait le guillemet fermant.
        let slashes = a.len() - a.trim_end_matches('\\').len();
        format!("\"{}{}\"", a.replace('"', "\\\""), "\\".repeat(slashes))
    };
    command.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// Texte UTF-16 terminé par un zéro, pour les fonctions Windows.
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn open(target: &OsStr) -> bool {
    let target = wide(target);
    // SAFETY: textes terminés par un zéro, vivants pendant l'appel.
    let result = unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL)
    };
    // La documentation fixe 32 comme limite entre erreurs et succès.
    result as usize > 32
}

/// Dossier où garder les favoris.
pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Vigie"))
}

/// Langue préférée, par exemple `fr-FR`.
pub fn language() -> String {
    let (mut count, mut len) = (0, 512);
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `len` est la taille du tampon.
    let ok =
        unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len) };
    let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    if ok != 0 { String::from_utf16_lossy(&buf[..end]) } else { String::new() }
}

/// Permet à `vigie --list` d'écrire dans le terminal qui l'a lancé.
pub fn attach_console() {
    if std::env::args().len() > 1 {
        // SAFETY: appel sans pointeur ; sans terminal parent, il échoue sans effet.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

/// Dossiers où Windows et les applications s'installent.
fn install_dirs() -> &'static [PathBuf] {
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DIRS.get_or_init(|| {
        ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
            .iter()
            .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
            .collect()
    })
}

fn is_under(path: &Path, dir: &Path) -> bool {
    // Windows ignore la casse dans les chemins.
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(dir))
}

/// Exécutable embarqué dans une application. Rien ne le distingue par son
/// chemin sous Windows : c'est son dossier de travail qui le trahit.
pub fn is_embedded(_exe: &Path) -> bool {
    false
}

/// Programme installé, qui ne vient donc pas d'un projet.
pub fn is_installed(exe: &Path) -> bool {
    if install_dirs().iter().any(|d| is_under(exe, d)) {
        return true;
    }
    // `go run` compile dans le dossier temporaire, lui-même dans AppData.
    let temp = std::env::temp_dir();
    let data = ["LOCALAPPDATA", "APPDATA"].iter().filter_map(std::env::var_os);
    !is_under(exe, &temp) && data.into_iter().any(|d| is_under(exe, Path::new(&d)))
}

/// Dossier de travail d'un service ou d'une application installée.
pub fn is_system_dir(cwd: &Path) -> bool {
    install_dirs().iter().any(|d| is_under(cwd, d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn voit_ses_propres_ports() {
        let v4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = TcpListener::bind("[::1]:0").unwrap();
        let found = &listeners([own_pid()].into_iter())[&own_pid()];
        for l in [&v4, &v6] {
            let a = l.local_addr().unwrap();
            assert!(found.contains(&Listener { port: a.port(), addr: a.ip() }), "{a} dans {found:?}");
        }
    }

    #[test]
    fn relance_sans_deformer_la_commande() {
        let command = [r"C:\Program Files\nodejs\node.exe", "a&b", "--port=3", r"c d\"].map(str::to_owned);
        assert_eq!(command_line(&command), r#""C:\Program Files\nodejs\node.exe" "a&b" --port=3 "c d\\""#);
    }

    #[test]
    fn mesure_sa_memoire() {
        assert!((1..500).contains(&(memory(own_pid()) / 1_000_000)));
    }

    #[test]
    fn lit_son_propre_processus() {
        assert_eq!(cwd(own_pid()), std::env::current_dir().ok());
        assert_eq!(args(own_pid()), std::env::args().collect::<Vec<_>>());
        assert_eq!(exe_path(own_pid()), std::env::current_exe().ok());
        let me = proc_info(own_pid()).unwrap();
        let age = crate::scan::now_secs() - me.started_us / 1_000_000;
        assert!(age < 600, "démarré il y a {age} s");
        assert!(user_procs().iter().any(|p| p.pid == me.pid && p.started_us == me.started_us));
    }
}
