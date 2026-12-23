//! Interface Windows : icône dans la zone de notification et fenêtre, avec les
//! contrôles du système pour garder le clavier et les lecteurs d'écran.

use crate::actions::{self, Stopped};
use crate::lang::{self, t};
use crate::login;
use crate::scan::{self, Port, Server, now_secs};
use crate::sys::{Owner, Pid, wide};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, COLOR_BTNFACE, COLOR_GRAYTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateFontIndirectW,
    DeleteObject, EndPaint, FW_SEMIBOLD, FillRect, GetDC, GetSysColor, GetSysColorBrush,
    GetTextExtentPoint32W, HDC, HFONT, PAINTSTRUCT, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow,
    ReleaseDC, ScreenToClient, SelectObject, SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, SetScrollInfo,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Page de Vigie, où trouver la dernière version.
const WEBSITE: &str = "https://vigie.toevenstay.com";

/// Intervalle entre deux scans, en millisecondes. L'ouverture du menu en
/// déclenche toujours un : l'intervalle long ne concerne que l'info-bulle.
const REFRESH_VISIBLE: u32 = 2_000;
const REFRESH_HIDDEN: u32 = 10_000;

const TIMER: usize = 1;
const TRAY: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const RUN: u32 = WM_APP + 3;

/// Sélection au clavier de l'icône (NINF_KEY | NIN_SELECT).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// Styles de texte, définis par `windows-sys` dans un module sans rapport.
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTER: u32 = 0x1;
const SS_RIGHT: u32 = 0x2;
const SS_CENTERIMAGE: u32 = 0x200;
const SS_ENDELLIPSIS: u32 = 0x4000;
const CF_UNICODETEXT: u32 = 13;

/// Numéro du premier bouton ; les petits numéros sont réservés par Windows.
const FIRST_ID: usize = 100;

/// Dimensions pour un écran à 100 %.
const ROW: i32 = 58;
const MARGIN: i32 = 16;
const GAP: i32 = 8;
const BUTTON: i32 = 30;
const MIN_TEXT: i32 = 150;

#[derive(Clone)]
enum Action {
    Show,
    StopAll,
    Login,
    Website,
    Quit,
    Open(Server, Port),
    Copy(Server, Port),
    Folder(Server),
    Stop(Server),
    ShowOwner(Server),
    Restart(Stopped),
}

impl Action {
    /// Ce que fait un bouton, indépendamment des détails du serveur : sert à
    /// rendre le clavier au même bouton quand la liste est redessinée.
    fn key(&self) -> (u8, Pid, u16) {
        match self {
            Action::Open(s, p) => (1, s.main.pid, p.number),
            Action::Copy(s, p) => (2, s.main.pid, p.number),
            Action::Folder(s) => (3, s.main.pid, 0),
            Action::Stop(s) => (4, s.main.pid, 0),
            _ => (0, 0, 0),
        }
    }
}

struct State {
    hwnd: Cell<HWND>,
    servers: RefCell<Vec<Server>>,
    stopping: RefCell<HashSet<Pid>>,
    stopped: RefCell<Vec<Stopped>>,
    /// Contrôles de la liste, recréés quand elle change.
    controls: RefCell<Vec<HWND>>,
    /// Textes en gris, dont les durées avancent chaque minute.
    infos: RefCell<Vec<HWND>>,
    actions: RefCell<Vec<Action>>,
    font: Cell<HFONT>,
    bold: Cell<HFONT>,
    scroll: Cell<i32>,
    drawn_minute: Cell<u64>,
    taskbar_created: Cell<u32>,
    rebuilding: Cell<bool>,
}

/// La même fenêtre que `State::hwnd`, pour les threads qui n'ont pas accès à `STATE`.
static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

thread_local! {
    /// N'existe que sur le thread de l'interface.
    static STATE: State = State {
        hwnd: Cell::new(null_mut()),
        servers: RefCell::new(Vec::new()),
        stopping: RefCell::new(HashSet::new()),
        stopped: RefCell::new(Vec::new()),
        controls: RefCell::new(Vec::new()),
        infos: RefCell::new(Vec::new()),
        actions: RefCell::new(Vec::new()),
        font: Cell::new(null_mut()),
        bold: Cell::new(null_mut()),
        scroll: Cell::new(0),
        drawn_minute: Cell::new(0),
        taskbar_created: Cell::new(0),
        rebuilding: Cell::new(false),
    };
}

fn with<R>(f: impl FnOnce(&State) -> R) -> R {
    STATE.with(f)
}

fn hwnd() -> HWND {
    with(|s| s.hwnd.get())
}

pub fn run() {
    // SAFETY: appels Win32 depuis un seul thread, avec des textes terminés par
    // un zéro et des structures remplies avant usage.
    unsafe {
        let class = wide("VigieWindow");
        // Une seule Vigie à la fois : relancer l'app ramène la fenêtre existante.
        let mutex = CreateMutexW(null(), 0, wide("Local\\VigieInstance").as_ptr());
        if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            let other = FindWindowW(class.as_ptr(), null());
            if !other.is_null() {
                let mut pid = 0;
                GetWindowThreadProcessId(other, &mut pid);
                AllowSetForegroundWindow(pid);
                PostMessageW(other, SHOW, 0, 0);
            }
            return;
        }

        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&controls);

        let instance = GetModuleHandleW(null());
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(instance, 1 as _),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&window_class);
        let hwnd = CreateWindowExW(
            WS_EX_COMPOSITED | WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("Vigie").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VSCROLL,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        assert!(!hwnd.is_null(), "la fenêtre n'a pas pu être créée");
        WINDOW.store(hwnd, Ordering::Release);
        with(|s| {
            s.hwnd.set(hwnd);
            // L'explorateur prévient quand il redémarre : l'icône est alors à remettre.
            s.taskbar_created.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        });
        load_fonts();
        SetWindowPos(hwnd, null_mut(), 0, 0, px(720), px(460), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        tray(NIM_ADD);

        // Ouverte avec la session, l'app reste discrète : l'icône suffit.
        if login::launched_at_login() {
            refresh();
            SetTimer(hwnd, TIMER, REFRESH_HIDDEN, None);
        } else {
            show_window();
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            // Tab, flèches, Entrée et Échap se comportent comme dans un dialogue.
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Aucun emprunt de `STATE` ne doit traverser un appel qui relance la boucle
    // de messages (menu, alerte) : `window_proc` serait rappelée.
    unsafe {
        match msg {
            WM_TIMER => refresh(),
            SHOW => show_window(),
            RUN => {
                // SAFETY: seul `on_main` envoie RUN, avec un `Box` cédé ici.
                let work = Box::from_raw(l as *mut Box<dyn FnOnce()>);
                work();
            }
            TRAY => match (l & 0xffff) as u32 {
                NIN_SELECT | NIN_KEYSELECT => show_window(),
                WM_CONTEXTMENU => show_menu((w & 0xffff) as i16 as i32, (w >> 16 & 0xffff) as i16 as i32),
                _ => {}
            },
            WM_COMMAND => command(w & 0xffff, (w >> 16 & 0xffff) as u32),
            WM_CONTEXTMENU => show_row_menu((l & 0xffff) as i16 as i32, (l >> 16 & 0xffff) as i16 as i32),
            WM_SIZE => rebuild(),
            WM_VSCROLL => scroll_bar((w & 0xffff) as i32),
            WM_MOUSEWHEEL => {
                let notches = (w >> 16 & 0xffff) as i16 as i32;
                scroll_to(with(|s| s.scroll.get()) - notches * px(ROW) / 120);
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(l as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: px(480), y: px(240) };
            }
            WM_DPICHANGED => {
                let r = &*(l as *const RECT);
                let (width, height) = (r.right - r.left, r.bottom - r.top);
                SetWindowPos(hwnd, null_mut(), r.left, r.top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                load_fonts();
                tray(NIM_MODIFY);
            }
            WM_PAINT => paint(),
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let gray = with(|s| s.infos.borrow().contains(&(l as HWND)));
                let hdc = w as HDC;
                SetTextColor(hdc, GetSysColor(if gray { COLOR_GRAYTEXT } else { COLOR_WINDOWTEXT }));
                SetBkColor(hdc, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
            WM_SYSCOLORCHANGE | WM_SETTINGCHANGE => load_fonts(),
            // Fermer la fenêtre laisse l'icône dans la zone de notification.
            WM_CLOSE => {
                ShowWindow(hwnd, SW_HIDE);
                SetTimer(hwnd, TIMER, REFRESH_HIDDEN, None);
            }
            // L'installateur et la fin de session passent par là.
            WM_ENDSESSION if w != 0 => {
                DestroyWindow(hwnd);
            }
            WM_DESTROY => {
                tray(NIM_DELETE);
                PostQuitMessage(0);
            }
            _ if msg != 0 && msg == with(|s| s.taskbar_created.get()) => tray(NIM_ADD),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}

/// Convertit une dimension pour l'échelle de l'écran où se trouve la fenêtre.
fn px(value: i32) -> i32 {
    // SAFETY: une fenêtre absente donne 0, remplacé par l'échelle normale.
    let dpi = unsafe { GetDpiForWindow(hwnd()) };
    value * if dpi == 0 { 96 } else { dpi as i32 } / 96
}

/// Police du système à la bonne échelle, en normal et en demi-gras. Redessine la liste.
fn load_fonts() {
    // SAFETY: structure de la taille annoncée ; les anciennes polices ne sont
    // libérées qu'après avoir été remplacées dans les contrôles.
    unsafe {
        let mut metrics: NONCLIENTMETRICSW = zeroed();
        metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        let ptr = (&raw mut metrics).cast();
        let dpi = GetDpiForWindow(hwnd()).max(96);
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, metrics.cbSize, ptr, 0, dpi);
        let mut font = metrics.lfMessageFont;
        let normal = CreateFontIndirectW(&font);
        font.lfWeight = FW_SEMIBOLD as i32;
        font.lfHeight = font.lfHeight * 7 / 6;
        let bold = CreateFontIndirectW(&font);
        let old_fonts = with(|s| [s.font.replace(normal), s.bold.replace(bold)]);
        rebuild();
        for old in old_fonts {
            DeleteObject(old);
        }
    }
}

fn show_window() {
    refresh();
    // SAFETY: fenêtre valide pendant toute la vie de l'app.
    unsafe {
        let hwnd = hwnd();
        ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, TIMER, REFRESH_VISIBLE, None);
    }
    draw();
}

/// Rescanne et ne redessine que si quelque chose a changé.
fn refresh() {
    let mut servers = scan::scan();
    with(|s| scan::steady_memory(&s.servers.borrow(), &mut servers));
    let (changed, minute) = with(|s| {
        s.stopping.borrow_mut().retain(|pid| servers.iter().any(|s| s.main.pid == *pid));
        let changed = *s.servers.borrow() != servers;
        if changed {
            s.servers.replace(servers);
        }
        (changed, s.drawn_minute.replace(now_secs() / 60) != now_secs() / 60)
    });
    if changed {
        draw();
    } else if minute {
        // Les durées avancent sans recréer les boutons.
        let texts = with(|s| {
            let servers = s.servers.borrow();
            let infos = s.infos.borrow();
            let texts = servers.iter().map(Server::summary).collect::<Vec<_>>();
            infos.iter().copied().zip(texts).collect::<Vec<_>>()
        });
        for (label, text) in texts {
            set_text(label, &text);
        }
    }
}

fn draw() {
    let count = with(|s| s.servers.borrow().len());
    set_text(hwnd(), &format!("Vigie – {}", lang::count(count)));
    tray(NIM_MODIFY);
    rebuild();
}

fn set_text(window: HWND, text: &str) {
    // SAFETY: texte terminé par un zéro, copié par Windows.
    unsafe { SetWindowTextW(window, wide(text).as_ptr()) };
}

/// Recrée les lignes de la liste.
fn rebuild() {
    let hwnd = hwnd();
    // SAFETY: tous les contrôles sont créés et détruits sur ce thread.
    unsafe {
        if hwnd.is_null() || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return;
        }
        // La barre de défilement change la taille utile, ce qui rappelle cette fonction.
        if with(|s| s.rebuilding.replace(true)) {
            return;
        }
        let focused = GetDlgCtrlID(GetFocus()) as usize;
        let focused = with(|s| s.actions.borrow().get(focused.wrapping_sub(FIRST_ID)).map(Action::key));

        SendMessageW(hwnd, WM_SETREDRAW, 0, 0);
        let old = with(|s| {
            s.infos.borrow_mut().clear();
            s.actions.borrow_mut().clear();
            s.controls.take()
        });
        for control in old {
            DestroyWindow(control);
        }

        let (servers, stopping) = with(|s| (s.servers.borrow().clone(), s.stopping.borrow().clone()));
        let height = servers.len() as i32 * px(ROW);
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let top = with(|s| s.scroll.get()).clamp(0, (height - client.bottom).max(0));
        with(|s| s.scroll.set(top));
        let scroll = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: height - 1,
            nPage: client.bottom.max(0) as u32,
            nPos: top,
            nTrackPos: 0,
        };
        // Afficher ou masquer la barre change la largeur : on la relit ensuite.
        SetScrollInfo(hwnd, SB_VERT, &scroll, 1);
        GetClientRect(hwnd, &mut client);

        if servers.is_empty() {
            empty_state(client);
        }
        for (i, server) in servers.iter().enumerate() {
            let y = i as i32 * px(ROW) - top;
            row(server, stopping.contains(&server.main.pid), y, client.right);
        }

        SendMessageW(hwnd, WM_SETREDRAW, 1, 0);
        RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);

        if let Some(key) = focused {
            let same = with(|s| s.actions.borrow().iter().position(|a| a.key() == key));
            // Le serveur a disparu : la fenêtre garde le clavier, Tab repart du début.
            let target = same.map_or(hwnd, |i| GetDlgItem(hwnd, (FIRST_ID + i) as i32));
            SetFocus(target);
        }
    }
    with(|s| s.rebuilding.set(false));
}

fn empty_state(client: RECT) {
    let (width, middle) = (client.right, client.bottom / 2);
    let title = t("Aucun serveur de développement", "No dev servers running");
    let hint = t("Lancez-en un : il apparaîtra ici tout seul.", "Start one and it will show up here.");
    label(title, true, SS_CENTER, [0, middle - px(26), width, px(26)]);
    label(hint, false, SS_CENTER, [0, middle + px(2), width, px(22)]);
}

/// Une ligne : le texte à gauche, les boutons alignés à droite.
fn row(server: &Server, stopping: bool, y: i32, width: i32) {
    let button_y = y + (px(ROW) - px(BUTTON)) / 2;
    let mut right = width - px(MARGIN);
    let mut place = |w: i32| {
        right -= w;
        let x = right;
        right -= px(GAP);
        [x, button_y, w, px(BUTTON)]
    };

    // Créés de gauche à droite pour l'ordre de Tab, donc placés d'abord.
    let mut controls: Vec<([i32; 4], String, Option<Action>)> = Vec::new();
    if stopping {
        controls.push((place(px(140)), t("Arrêt en cours…", "Stopping…").into(), None));
    } else {
        let stop = t("Arrêter", "Stop");
        let copy = t("Copier", "Copy");
        controls.push((place(button_width(stop)), stop.into(), Some(Action::Stop(server.clone()))));
        let first = server.ports[0].clone();
        controls.push((place(button_width(copy)), copy.into(), Some(Action::Copy(server.clone(), first))));
        // Le port principal reste toujours visible, à gauche des autres.
        let mut room = width - px(MARGIN) - px(MIN_TEXT) - button_width(stop) - button_width(copy);
        let shown = server.ports.iter().enumerate().take_while(|(i, p)| {
            room -= button_width(&p.address()) + px(GAP);
            *i == 0 || room > 0
        });
        let shown = shown.count();
        for port in server.ports[..shown].iter().rev() {
            let address = port.address();
            let action = server.web.then(|| Action::Open(server.clone(), port.clone()));
            controls.push((place(button_width(&address)), address, action));
        }
    }

    let text = right - px(MARGIN);
    label(&server.project, true, SS_ENDELLIPSIS, [px(MARGIN), y + px(9), text, px(21)]);
    label(&server.summary(), false, SS_ENDELLIPSIS, [px(MARGIN), y + px(31), text, px(18)]);
    for (rect, text, action) in controls.into_iter().rev() {
        match action {
            Some(action) => button(&text, action, rect),
            None => {
                // Texte seul : ajouté sans être compté parmi les durées à mettre à jour.
                let style = SS_CENTERIMAGE | if stopping { SS_RIGHT } else { SS_CENTER };
                control("STATIC", &text, SS_NOPREFIX | style, 0, rect, false);
            }
        }
    }
}

/// Un texte. Les textes secondaires sont en gris.
fn label(text: &str, primary: bool, style: u32, rect: [i32; 4]) {
    let label = control("STATIC", text, SS_NOPREFIX | style, 0, rect, primary);
    if !primary {
        with(|s| s.infos.borrow_mut().push(label));
    }
}

fn button(text: &str, action: Action, rect: [i32; 4]) {
    let id = with(|s| {
        s.actions.borrow_mut().push(action);
        FIRST_ID + s.actions.borrow().len() - 1
    });
    let style = WS_TABSTOP | BS_PUSHBUTTON as u32 | BS_NOTIFY as u32;
    control("BUTTON", &text.replace('&', "&&"), style, id, rect, false);
}

fn control(class: &str, text: &str, style: u32, id: usize, [x, y, w, h]: [i32; 4], bold: bool) -> HWND {
    // SAFETY: textes terminés par un zéro ; l'identifiant passe par le paramètre
    // de menu, comme le veut Windows pour un contrôle enfant.
    unsafe {
        let (class, text) = (wide(class), wide(text));
        let instance = GetModuleHandleW(null());
        let style = WS_CHILD | WS_VISIBLE | style;
        let (class, text) = (class.as_ptr(), text.as_ptr());
        let control = CreateWindowExW(0, class, text, style, x, y, w, h, hwnd(), id as _, instance, null());
        let font = with(|s| {
            s.controls.borrow_mut().push(control);
            if bold { s.bold.get() } else { s.font.get() }
        });
        SendMessageW(control, WM_SETFONT, font as usize, 0);
        control
    }
}

fn button_width(text: &str) -> i32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE { cx: 0, cy: 0 };
    // SAFETY: le contexte est rendu avec sa police d'origine.
    unsafe {
        let hdc = GetDC(hwnd());
        let old = SelectObject(hdc, with(|s| s.font.get()));
        GetTextExtentPoint32W(hdc, text.as_ptr(), text.len() as i32, &mut size);
        SelectObject(hdc, old);
        ReleaseDC(hwnd(), hdc);
    }
    size.cx + px(26)
}

/// Traits entre les lignes. Le reste est dessiné par les contrôles.
fn paint() {
    let hwnd = hwnd();
    let (rows, top) = with(|s| (s.servers.borrow().len() as i32, s.scroll.get()));
    // SAFETY: BeginPaint et EndPaint vont par paire.
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        for i in 1..=rows {
            let y = i * px(ROW) - top;
            let line = RECT { left: px(MARGIN), top: y - 1, right: client.right - px(MARGIN), bottom: y };
            FillRect(hdc, &line, GetSysColorBrush(COLOR_BTNFACE));
        }
        EndPaint(hwnd, &ps);
    }
}

fn scroll_bar(request: i32) {
    let hwnd = hwnd();
    // SAFETY: structure de la taille annoncée.
    let info = unsafe {
        let mut info: SCROLLINFO = zeroed();
        info.cbSize = size_of::<SCROLLINFO>() as u32;
        info.fMask = SIF_ALL;
        GetScrollInfo(hwnd, SB_VERT, &mut info);
        info
    };
    scroll_to(match request {
        SB_LINEUP => info.nPos - px(ROW),
        SB_LINEDOWN => info.nPos + px(ROW),
        SB_PAGEUP => info.nPos - info.nPage as i32,
        SB_PAGEDOWN => info.nPos + info.nPage as i32,
        SB_THUMBTRACK | SB_THUMBPOSITION => info.nTrackPos,
        SB_TOP => 0,
        SB_BOTTOM => info.nMax,
        _ => return,
    });
}

fn scroll_to(target: i32) {
    let hwnd = hwnd();
    // SAFETY: les contrôles enfants suivent le défilement (SW_SCROLLCHILDREN).
    unsafe {
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let height = with(|s| s.servers.borrow().len()) as i32 * px(ROW);
        let target = target.clamp(0, (height - client.bottom).max(0));
        let delta = with(|s| s.scroll.replace(target)) - target;
        if delta != 0 {
            let info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_POS,
                nPos: target,
                ..zeroed()
            };
            SetScrollInfo(hwnd, SB_VERT, &info, 1);
            let flags = SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE;
            ScrollWindowEx(hwnd, 0, delta, null(), null(), null_mut(), null_mut(), flags);
        }
    }
}

fn command(id: usize, event: u32) {
    // SAFETY: simples lectures de contrôles de cette fenêtre.
    unsafe {
        match id as i32 {
            IDCANCEL => {
                SendMessageW(hwnd(), WM_CLOSE, 0, 0);
                return;
            }
            // Entrée active le bouton qui a le clavier.
            IDOK => return command(GetDlgCtrlID(GetFocus()) as usize, BN_CLICKED),
            _ => {}
        }
        let Some(index) = id.checked_sub(FIRST_ID) else {
            return;
        };
        match event {
            // Reporté : l'action peut détruire le bouton, encore en plein clic.
            BN_CLICKED => {
                if let Some(action) = with(|s| s.actions.borrow().get(index).cloned()) {
                    on_main(move || perform(action));
                }
            }
            // Tab vers une ligne masquée la fait défiler jusqu'à elle.
            BN_SETFOCUS => {
                let (mut rect, mut client): (RECT, RECT) = (zeroed(), zeroed());
                GetWindowRect(GetDlgItem(hwnd(), id as i32), &mut rect);
                let mut corner = POINT { x: rect.left, y: rect.top };
                ScreenToClient(hwnd(), &mut corner);
                GetClientRect(hwnd(), &mut client);
                let row_top = corner.y - (px(ROW) - px(BUTTON)) / 2;
                let scroll = with(|s| s.scroll.get());
                if row_top < 0 {
                    scroll_to(scroll + row_top);
                } else if row_top + px(ROW) > client.bottom {
                    scroll_to(scroll + row_top + px(ROW) - client.bottom);
                }
            }
            _ => {}
        }
    }
}

fn perform(action: Action) {
    match action {
        Action::Show => show_window(),
        Action::Open(server, port) => {
            background(move || actions::open(actions::url(&port, server.web).as_ref()));
        }
        Action::Copy(server, port) => {
            std::thread::spawn(move || {
                let url = actions::url(&port, server.web);
                on_main(move || copy(&url));
            });
        }
        Action::Folder(server) => background(move || actions::open(server.dir.as_os_str())),
        Action::Stop(server) => stop(server),
        Action::ShowOwner(server) => {
            if let Some(owner) = Owner::of(server.stop.pid) {
                owner.show();
            }
        }
        Action::Restart(server) => {
            with(|s| s.stopped.borrow_mut().retain(|other| *other != server));
            background(move || server.start());
        }
        Action::StopAll => {
            // La liste est figée avant la question : on n'arrête que ce qui a été montré.
            let servers = with(|s| s.servers.borrow().clone());
            if !servers.is_empty() && confirm_stop_all(&servers) {
                servers.into_iter().for_each(stop);
            }
        }
        Action::Login => {
            if let Err(message) = login::toggle() {
                alert(t("Réglage impossible", "Could not change this setting"), &message);
            }
        }
        Action::Website => background(|| actions::open(WEBSITE.as_ref())),
        // SAFETY: fenêtre valide ; WM_DESTROY termine la boucle de messages.
        Action::Quit => unsafe {
            DestroyWindow(hwnd());
        },
    }
}

fn stop(server: Server) {
    let pid = server.main.pid;
    if !with(|s| s.stopping.borrow_mut().insert(pid)) {
        return;
    }
    draw();
    std::thread::spawn(move || {
        let result = actions::stop(&server);
        on_main(move || {
            with(|s| s.stopping.borrow_mut().remove(&pid));
            refresh();
            draw();
            let message = match result {
                Ok(stopped) => {
                    if let Some(stopped) = stopped {
                        with(|s| stopped.remember(&mut s.stopped.borrow_mut()));
                    }
                    None
                }
                Err(message) => Some(message),
            };
            if let Some(message) = message {
                let title = match lang::french() {
                    true => format!("« {} » n'a pas pu être arrêté", server.project),
                    false => format!("“{}” could not be stopped", server.project),
                };
                alert(&title, &message);
            }
        });
    });
}

fn confirm_stop_all(servers: &[Server]) -> bool {
    let question = match servers.len() {
        1 => t("Arrêter le serveur ?", "Stop the server?").to_owned(),
        n if lang::french() => format!("Arrêter les {n} serveurs ?"),
        n => format!("Stop all {n} servers?"),
    };
    let list: Vec<String> =
        servers.iter().map(|s| format!("{} ({})", s.project, s.ports[0].address())).collect();
    // Entrée ne doit pas tout arrêter par réflexe : « Annuler » est le choix par défaut.
    let style = MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING;
    message_box(&format!("{question}\n\n{}", list.join("\n")), style) == IDOK
}

fn alert(title: &str, message: &str) {
    message_box(&format!("{title}\n\n{message}"), MB_OK | MB_ICONWARNING);
}

fn message_box(text: &str, style: u32) -> i32 {
    // SAFETY: textes terminés par un zéro, vivants pendant l'appel.
    unsafe {
        SetForegroundWindow(hwnd());
        MessageBoxW(hwnd(), wide(text).as_ptr(), wide("Vigie").as_ptr(), style)
    }
}

/// Ajoute, met à jour ou retire l'icône de la zone de notification.
fn tray(operation: u32) {
    let count = with(|s| s.servers.borrow().len());
    // SAFETY: structure de la taille annoncée ; le texte tient dans `szTip` avec son zéro.
    unsafe {
        let instance = GetModuleHandleW(null());
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd()).max(96));
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd();
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = LoadImageW(instance, 1 as _, IMAGE_ICON, size, size, LR_SHARED) as HICON;
        for (to, from) in data.szTip.iter_mut().zip(wide(format!("Vigie – {}", lang::count(count)))) {
            *to = from;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(operation, &data);
        if operation == NIM_ADD {
            Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }
}

/// Menu de l'icône. Chaque élément porte sa propre copie du serveur visé, qui
/// reste juste même si la liste bouge pendant que le menu est ouvert.
fn show_menu(x: i32, y: i32) {
    refresh();
    let (servers, stopping) = with(|s| (s.servers.borrow().clone(), s.stopping.borrow().clone()));
    let mut actions: Vec<Action> = Vec::new();
    // SAFETY: textes terminés par un zéro, copiés par Windows ; `track` détruit le menu.
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(lang::count(servers.len())).as_ptr());
        for server in &servers {
            let ports: Vec<String> = server.ports.iter().map(|p| format!(":{}", p.number)).collect();
            let title = escape(&format!("{}  {}", server.project, ports.join(" ")));
            if stopping.contains(&server.main.pid) {
                let title = format!("{title}  {}", t("Arrêt en cours…", "Stopping…"));
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(title).as_ptr());
            } else {
                let submenu = server_menu(server, &mut actions);
                AppendMenuW(menu, MF_POPUP, submenu as usize, wide(title).as_ptr());
            }
        }
        let stopped = with(|s| s.stopped.borrow().clone());
        if !stopped.is_empty() {
            separator(menu);
        }
        for server in stopped {
            let title = format!("{} {}", t("Relancer", "Restart"), server.name);
            add(menu, &title, Action::Restart(server), &mut actions);
        }
        separator(menu);
        add(menu, t("Afficher la fenêtre", "Show window"), Action::Show, &mut actions);
        SetMenuDefaultItem(menu, actions.len() as u32, 0);
        add(menu, t("Tout arrêter…", "Stop all…"), Action::StopAll, &mut actions);
        if servers.is_empty() {
            EnableMenuItem(menu, actions.len() as u32, MF_BYCOMMAND | MF_GRAYED);
        }
        separator(menu);
        add(menu, t("Ouvrir au démarrage de Windows", "Open at login"), Action::Login, &mut actions);
        if login::enabled() {
            CheckMenuItem(menu, actions.len() as u32, MF_BYCOMMAND | MF_CHECKED);
        }
        add(menu, t("Site et mises à jour", "Website and updates"), Action::Website, &mut actions);
        add(menu, t("Quitter Vigie", "Quit Vigie"), Action::Quit, &mut actions);

        track(menu, x, y)
    };
    choose(chosen, actions);
}

/// Affiche un menu et renvoie le numéro choisi, ou 0. Le premier plan puis
/// WM_NULL sont demandés par Windows pour qu'il se ferme au clic ailleurs.
unsafe fn track(menu: HMENU, x: i32, y: i32) -> usize {
    unsafe {
        SetForegroundWindow(hwnd());
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd(), null());
        PostMessageW(hwnd(), WM_NULL, 0, 0);
        // Détruire le menu détruit aussi ses sous-menus.
        DestroyMenu(menu);
        chosen as usize
    }
}

fn choose(chosen: usize, mut actions: Vec<Action>) {
    if (1..=actions.len()).contains(&chosen) {
        perform(actions.swap_remove(chosen - 1));
    }
}

/// Clic droit sur une ligne : les mêmes actions que dans la zone de notification.
fn show_row_menu(mut x: i32, mut y: i32) {
    // SAFETY: simples conversions de coordonnées dans cette fenêtre.
    let row = unsafe {
        // Au clavier (Maj+F10), Windows ne donne pas de position : on prend le bouton actif.
        if (x, y) == (-1, -1) {
            let mut rect: RECT = zeroed();
            GetWindowRect(GetFocus(), &mut rect);
            (x, y) = (rect.left, rect.bottom - 1);
        }
        let mut point = POINT { x, y };
        ScreenToClient(hwnd(), &mut point);
        (point.y + with(|s| s.scroll.get())).div_euclid(px(ROW))
    };
    let server = with(|s| s.servers.borrow().get(usize::try_from(row).ok()?).cloned());
    if let Some(server) = server.filter(|s| !with(|state| state.stopping.borrow().contains(&s.main.pid))) {
        let mut actions = Vec::new();
        // SAFETY: le menu est détruit par `track`.
        let chosen = unsafe { track(server_menu(&server, &mut actions), x, y) };
        choose(chosen, actions);
    }
}

unsafe fn server_menu(server: &Server, actions: &mut Vec<Action>) -> HMENU {
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(escape(&server.summary())).as_ptr());
        let on = |port: &Port| (server.clone(), port.clone());
        if server.web {
            for port in &server.ports {
                let (s, p) = on(port);
                let title = format!("{} {}", t("Ouvrir", "Open"), port.address());
                add(menu, &title, Action::Open(s, p), actions);
            }
        }
        for port in &server.ports {
            let (s, p) = on(port);
            let title = format!("{} {}", t("Copier l'adresse", "Copy address"), port.address());
            add(menu, &title, Action::Copy(s, p), actions);
        }
        add(menu, t("Ouvrir le dossier", "Open folder"), Action::Folder(server.clone()), actions);
        if let Some(owner) = Owner::of(server.stop.pid) {
            let title = format!("{} {}", t("Afficher", "Show"), owner.name);
            add(menu, &title, Action::ShowOwner(server.clone()), actions);
        }
        separator(menu);
        add(menu, t("Arrêter", "Stop"), Action::Stop(server.clone()), actions);
        menu
    }
}

/// Ajoute un élément dont le numéro est la position de son action, à partir de 1.
unsafe fn add(menu: HMENU, title: &str, action: Action, actions: &mut Vec<Action>) {
    actions.push(action);
    unsafe { AppendMenuW(menu, MF_STRING, actions.len(), wide(escape(title)).as_ptr()) };
}

unsafe fn separator(menu: HMENU) {
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, null()) };
}

/// Dans un menu, `&` souligne la lettre suivante.
fn escape(text: &str) -> String {
    text.replace('&', "&&")
}

fn copy(text: &str) {
    let text = wide(text);
    // SAFETY: la mémoire allouée est cédée au presse-papiers, qui la libère.
    unsafe {
        if OpenClipboard(hwnd()) == 0 {
            return;
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
        let target = GlobalLock(memory).cast::<u16>();
        if !target.is_null() {
            target.copy_from_nonoverlapping(text.as_ptr(), text.len());
            GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT, memory);
        }
        CloseClipboard();
    }
}

fn background(work: impl FnOnce() -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(message) = work() {
            on_main(move || alert(t("Ouverture impossible", "Could not open"), &message));
        }
    });
}

/// Exécute `work` sur le thread de l'interface, au prochain message.
fn on_main(work: impl FnOnce() + Send + 'static) {
    let work: Box<Box<dyn FnOnce()>> = Box::new(Box::new(work));
    // SAFETY: le `Box` est repris par `window_proc` ; en cas d'échec il est perdu, sans danger.
    unsafe { PostMessageW(WINDOW.load(Ordering::Acquire), RUN, 0, Box::into_raw(work) as LPARAM) };
}
