//! Interface : icône de barre de menus et fenêtre, dans un seul processus.

use crate::actions::{self, Stopped};
use crate::lang::{self, t};
use crate::scan::{self, Port, Server, now_secs};
use crate::sys::Owner;
use crate::{login, menu, window};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSCellImagePosition, NSControlTextEditingDelegate, NSImage, NSMenu,
    NSMenuDelegate, NSMenuItem, NSPasteboard, NSPasteboardTypeString, NSStatusBar, NSStatusItem,
    NSTableColumn, NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSVariableStatusItemLength,
    NSView, NSWindowDelegate,
};
use objc2_foundation::{NSInteger, NSNotification, NSObject, NSObjectProtocol, NSString, NSTimer, ns_string};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;

/// Page de Vigie, où trouver la dernière version.
const WEBSITE: &str = "https://vigie.toevenstay.com";

/// Intervalle entre deux scans, en secondes. L'ouverture du menu en déclenche
/// toujours un : l'intervalle long ne concerne que le compteur de l'icône.
const REFRESH_VISIBLE: f64 = 2.0;
const REFRESH_HIDDEN: f64 = 10.0;

thread_local! {
    /// N'existe que sur le thread principal, pour les retours d'actions.
    static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
}

#[derive(Default)]
pub struct State {
    servers: RefCell<Vec<Server>>,
    stopping: RefCell<HashSet<i32>>,
    stopped: RefCell<Vec<Stopped>>,
    status_item: OnceCell<Retained<NSStatusItem>>,
    window: OnceCell<window::Window>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    drawn_minute: Cell<u64>,
}

define_class!(
    // SAFETY: NSObject n'impose rien à ses sous-classes, et `Delegate`
    // n'implémente pas `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            self.launch();
        }

        /// Relancer l'app depuis le Finder ou Spotlight ramène la fenêtre.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _: &NSApplication, _: bool) -> bool {
            self.show_window();
            false
        }
    }

    unsafe impl NSMenuDelegate for Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            self.refresh();
            let state = self.ivars();
            let (servers, stopping) = (state.servers.borrow(), state.stopping.borrow());
            menu::fill(menu, self, &servers, &stopping, &state.stopped.borrow());
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        /// Sans fenêtre, l'app quitte le Dock et reste dans la barre de menus.
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            let app = NSApplication::sharedApplication(self.mtm());
            app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            self.schedule(REFRESH_HIDDEN);
        }
    }

    unsafe impl NSTableViewDataSource for Delegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> NSInteger {
            self.ivars().servers.borrow().len() as NSInteger
        }
    }

    unsafe impl NSControlTextEditingDelegate for Delegate {}

    unsafe impl NSTableViewDelegate for Delegate {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(
            &self,
            _: &NSTableView,
            _: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            self.row_view(row)
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn should_select_row(&self, _: &NSTableView, _: NSInteger) -> bool {
            false
        }
    }

    impl Delegate {
        #[unsafe(method(tick:))]
        fn tick(&self, _: &NSTimer) {
            self.refresh();
        }

        #[unsafe(method(refreshNow:))]
        fn refresh_now(&self, _: Option<&AnyObject>) {
            self.refresh();
        }

        #[unsafe(method(showWindow:))]
        fn show_window_action(&self, _: Option<&AnyObject>) {
            self.show_window();
        }

        #[unsafe(method(openPort:))]
        fn open_port(&self, sender: &AnyObject) {
            if let Some((server, port)) = self.target(sender) {
                background(move || actions::open(actions::url(&port, server.web).as_ref()));
            }
        }

        #[unsafe(method(copyPort:))]
        fn copy_port(&self, sender: &AnyObject) {
            if let Some((server, port)) = self.target(sender) {
                std::thread::spawn(move || {
                    let url = actions::url(&port, server.web);
                    on_main(move |_| copy(&url));
                });
            }
        }

        #[unsafe(method(openFolder:))]
        fn open_folder(&self, sender: &AnyObject) {
            if let Some((server, _)) = self.target(sender) {
                background(move || actions::open(server.dir.as_os_str()));
            }
        }

        #[unsafe(method(showOwner:))]
        fn show_owner(&self, sender: &AnyObject) {
            if let Some(owner) = self.target(sender).and_then(|(s, _)| Owner::of(s.stop.pid)) {
                std::thread::spawn(move || owner.show());
            }
        }

        #[unsafe(method(restart:))]
        fn restart(&self, sender: &NSMenuItem) {
            let mut stopped = self.ivars().stopped.borrow_mut();
            let index = sender.tag() as usize;
            if index < stopped.len() {
                let server = stopped.remove(index);
                background(move || server.start());
            }
        }

        #[unsafe(method(stopServer:))]
        fn stop_server(&self, sender: &AnyObject) {
            if let Some((server, _)) = self.target(sender) {
                self.stop(server);
            }
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, _: Option<&AnyObject>) {
            if let Err(message) = login::toggle() {
                self.alert(t("Réglage impossible", "Could not change this setting"), &message);
            }
        }

        #[unsafe(method(openWebsite:))]
        fn open_website(&self, _: Option<&AnyObject>) {
            background(|| actions::open(WEBSITE.as_ref()));
        }

        #[unsafe(method(stopAll:))]
        fn stop_all(&self, _: Option<&AnyObject>) {
            // La liste est figée avant la question : on n'arrête que ce qui a été montré.
            let servers = self.ivars().servers.borrow().clone();
            if self.confirm_stop_all(&servers) {
                servers.into_iter().for_each(|s| self.stop(s));
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(State::default());
        // SAFETY: signature correcte de `-[NSObject init]`.
        unsafe { msg_send![super(this), init] }
    }

    fn row_view(&self, row: NSInteger) -> Option<Retained<NSView>> {
        let state = self.ivars();
        let servers = state.servers.borrow();
        let server = servers.get(usize::try_from(row).ok()?)?;
        let stopping = state.stopping.borrow().contains(&server.main.pid);
        Some(window::row(self, server, stopping))
    }

    fn launch(&self) {
        let mtm = self.mtm();
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&menu::main_menu(self)));

        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("server.rack"),
                Some(&NSString::from_str(t("Serveurs de développement", "Dev servers"))),
            );
            button.setImage(image.as_deref());
            button.setImagePosition(NSCellImagePosition::ImageLeading);
        }
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        item.setMenu(Some(&menu));
        let _ = self.ivars().status_item.set(item);

        // Ouverte avec la session, l'app reste discrète : l'icône suffit.
        if login::launched_at_login() {
            self.refresh();
            self.schedule(REFRESH_HIDDEN);
        } else {
            self.show_window();
        }
    }

    fn show_window(&self) {
        let app = NSApplication::sharedApplication(self.mtm());
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let window = self.ivars().window.get_or_init(|| window::Window::new(self));
        self.refresh();
        self.draw();
        window.window.makeKeyAndOrderFront(None);
        app.activate();
        self.schedule(REFRESH_VISIBLE);
    }

    fn schedule(&self, seconds: f64) {
        // SAFETY: `tick:` existe et accepte un NSTimer.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                seconds,
                self,
                sel!(tick:),
                None,
                true,
            )
        };
        // Laisse macOS regrouper nos réveils avec d'autres, pour la batterie.
        timer.setTolerance(seconds / 4.0);
        if let Some(old) = self.ivars().timer.replace(Some(timer)) {
            old.invalidate();
        }
    }

    /// Rescanne et ne redessine que si quelque chose a changé.
    fn refresh(&self) {
        let state = self.ivars();
        let mut servers = scan::scan();
        scan::steady_memory(&state.servers.borrow(), &mut servers);
        state.stopping.borrow_mut().retain(|pid| servers.iter().any(|s| s.main.pid == *pid));
        let changed = *state.servers.borrow() != servers;
        if changed {
            state.servers.replace(servers);
        }
        // Les durées affichées avancent d'une minute à la fois.
        if changed || state.drawn_minute.get() != now_secs() / 60 {
            self.draw();
        }
    }

    fn draw(&self) {
        let state = self.ivars();
        state.drawn_minute.set(now_secs() / 60);
        let count = state.servers.borrow().len();
        if let Some(button) = state.status_item.get().and_then(|i| i.button(self.mtm())) {
            let title = if count == 0 { String::new() } else { count.to_string() };
            button.setTitle(&NSString::from_str(&title));
        }
        // Aucun `borrow_mut` ici : la table relit l'état pendant `reload`.
        if let Some(window) = state.window.get() {
            window.reload(count);
        }
    }

    /// Retrouve le serveur visé par un bouton ou un élément de menu.
    fn target(&self, sender: &AnyObject) -> Option<(Server, Port)> {
        // SAFETY: nos actions ne sont reliées qu'à des NSButton et NSMenuItem,
        // qui ont tous deux `-tag`.
        let tag: NSInteger = unsafe { msg_send![sender, tag] };
        let (pid, number) = ((tag >> 16) as i32, (tag & 0xffff) as u16);
        let servers = self.ivars().servers.borrow();
        let server = servers.iter().find(|s| s.main.pid == pid)?;
        let port = server.ports.iter().find(|p| p.number == number).or(server.ports.first())?;
        Some((server.clone(), port.clone()))
    }

    fn stop(&self, server: Server) {
        let pid = server.main.pid;
        if !self.ivars().stopping.borrow_mut().insert(pid) {
            return;
        }
        self.draw();
        std::thread::spawn(move || {
            let result = actions::stop(&server);
            on_main(move |app| {
                app.ivars().stopping.borrow_mut().remove(&pid);
                app.refresh();
                app.draw();
                let message = match result {
                    Ok(stopped) => {
                        if let Some(stopped) = stopped {
                            stopped.remember(&mut app.ivars().stopped.borrow_mut());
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
                    app.alert(&title, &message);
                }
            });
        });
    }

    fn confirm_stop_all(&self, servers: &[Server]) -> bool {
        let list: Vec<String> =
            servers.iter().map(|s| format!("{} ({})", s.project, s.ports[0].address())).collect();
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&match servers.len() {
            1 => t("Arrêter le serveur ?", "Stop the server?").to_owned(),
            n if lang::french() => format!("Arrêter les {n} serveurs ?"),
            n => format!("Stop all {n} servers?"),
        }));
        alert.setInformativeText(&NSString::from_str(&list.join("\n")));
        let stop = alert.addButtonWithTitle(&NSString::from_str(t("Tout arrêter", "Stop all")));
        stop.setHasDestructiveAction(true);
        // Entrée ne doit pas tout arrêter par réflexe ; Échap annule.
        stop.setKeyEquivalent(ns_string!(""));
        alert
            .addButtonWithTitle(&NSString::from_str(t("Annuler", "Cancel")))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        NSApplication::sharedApplication(self.mtm()).activate();
        alert.runModal() == NSAlertFirstButtonReturn
    }

    fn alert(&self, title: &str, message: &str) {
        let alert = NSAlert::new(self.mtm());
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        NSApplication::sharedApplication(self.mtm()).activate();
        alert.runModal();
    }
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("l'interface démarre sur le thread principal");
    let app = NSApplication::sharedApplication(mtm);
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with(|d| d.set(delegate).ok());
    app.run();
}

/// Identifie un serveur, et au besoin un de ses ports, dans le `tag` d'un contrôle.
/// Un pid reste juste même si la liste a bougé entre l'affichage et le clic.
pub fn tag(server: &Server, port: u16) -> NSInteger {
    ((server.main.pid as NSInteger) << 16) | port as NSInteger
}

fn copy(text: &str) {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    // SAFETY: constante exportée par AppKit.
    let kind = unsafe { NSPasteboardTypeString };
    pasteboard.setString_forType(&NSString::from_str(text), kind);
}

fn background(work: impl FnOnce() -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(message) = work() {
            on_main(move |app| app.alert(t("Ouverture impossible", "Could not open"), &message));
        }
    });
}

fn on_main(work: impl FnOnce(&Delegate) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        DELEGATE.with(|d| {
            if let Some(app) = d.get() {
                work(app);
            }
        });
    });
}
