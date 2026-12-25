//! Interface : icône de barre de menus, son panneau et la fenêtre, dans un seul processus.

use crate::actions::{self, Stopped};
use crate::lang::{self, t};
use crate::scan::{self, Port, Server, now_secs};
use crate::sys::Owner;
use crate::{dock, login, menu, window};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSApplicationDelegate, NSButton,
    NSCellImagePosition, NSControlTextEditingDelegate, NSEventMask, NSEventModifierFlags, NSEventType,
    NSImage, NSPasteboard, NSPasteboardTypeString, NSPopoverDelegate, NSStatusBar, NSStatusItem,
    NSTableColumn, NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSVariableStatusItemLength,
    NSView, NSWindowDelegate,
};
use objc2_foundation::{
    NSInteger, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRectEdge, NSString, NSTimer, ns_string,
};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::time::Duration;

/// Page de Vigie, où trouver la dernière version.
const WEBSITE: &str = "https://vigie.toevenstay.com";

/// Intervalle entre deux scans, en secondes. L'ouverture du panneau en déclenche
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
    panel: OnceCell<window::Panel>,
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

        /// Relancer l'app depuis le Finder ou Spotlight, ou cliquer son icône du Dock.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _: &NSApplication, _: bool) -> bool {
            self.show();
            false
        }
    }

    unsafe impl NSPopoverDelegate for Delegate {
        #[unsafe(method(popoverDidClose:))]
        fn popover_did_close(&self, _: &NSNotification) {
            if !self.window_open() {
                self.schedule(REFRESH_HIDDEN);
            }
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        /// Sans fenêtre, l'app reste dans la barre de menus.
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            self.schedule(REFRESH_HIDDEN);
        }
    }

    unsafe impl NSTableViewDataSource for Delegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> NSInteger {
            self.rows() as NSInteger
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

        /// Clic sur l'icône : le panneau. Clic droit, ou avec Contrôle : les options.
        #[unsafe(method(clickIcon:))]
        fn click_icon(&self, sender: &NSView) {
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            let secondary = event.is_some_and(|e| {
                e.r#type() == NSEventType::RightMouseUp
                    || e.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            if secondary {
                self.show_options(sender);
            } else if let Some(panel) = self.ivars().panel.get().filter(|p| p.popover.isShown()) {
                panel.popover.close();
            } else {
                self.show_panel();
            }
        }

        #[unsafe(method(showOptions:))]
        fn show_options_action(&self, sender: &NSView) {
            self.show_options(sender);
        }

        #[unsafe(method(toggleDock:))]
        fn toggle_dock(&self, _: Option<&AnyObject>) {
            dock::toggle(self.mtm());
            // Le changement fait passer la fenêtre derrière celles des autres apps.
            if self.window_open() {
                self.show_window();
            }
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
        fn restart(&self, sender: &NSButton) {
            if let Some(server) = self.take_stopped(sender) {
                background(move || server.start());
            }
        }

        #[unsafe(method(forget:))]
        fn forget(&self, sender: &NSButton) {
            self.take_stopped(sender);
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
        let row = usize::try_from(row).ok()?;
        let Some(server) = servers.get(row) else {
            let index = row - servers.len();
            return Some(window::stopped_row(self, state.stopped.borrow().get(index)?, index));
        };
        let stopping = state.stopping.borrow().contains(&server.main.pid);
        Some(window::row(self, server, stopping))
    }

    fn window_open(&self) -> bool {
        self.ivars().window.get().is_some_and(|w| w.window.isVisible())
    }

    /// Les serveurs en cours, puis ceux arrêtés depuis Vigie.
    fn rows(&self) -> usize {
        self.ivars().servers.borrow().len() + self.ivars().stopped.borrow().len()
    }

    fn take_stopped(&self, sender: &NSButton) -> Option<Stopped> {
        let index = sender.tag() as usize;
        let mut stopped = self.ivars().stopped.borrow_mut();
        let server = (index < stopped.len()).then(|| stopped.remove(index));
        drop(stopped);
        self.draw();
        server
    }

    fn launch(&self) {
        let mtm = self.mtm();
        dock::apply(mtm);
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&menu::main_menu(self)));

        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("server.rack"),
                Some(&NSString::from_str(t("Serveurs de développement", "Dev servers"))),
            );
            button.setImage(image.as_deref());
            button.setImagePosition(NSCellImagePosition::ImageLeading);
            // SAFETY: `clickIcon:` existe, et le délégué vit autant que l'app.
            unsafe {
                button.setTarget(Some(self));
                button.setAction(Some(sel!(clickIcon:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        let _ = self.ivars().status_item.set(item);

        // Ouverte avec la session, l'app reste discrète : l'icône suffit.
        self.refresh();
        self.schedule(REFRESH_HIDDEN);
        if !login::launched_at_login() {
            // macOS place l'icône juste après le lancement : le panneau s'y accroche.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(400));
                on_main(Delegate::show);
            });
        }
    }

    /// Ce que montre un lancement : la fenêtre avec le Dock, sinon le panneau.
    fn show(&self) {
        if dock::enabled() { self.show_window() } else { self.show_panel() }
    }

    fn show_panel(&self) {
        let mtm = self.mtm();
        let button = self.ivars().status_item.get().and_then(|i| i.button(mtm));
        // Barre de menus pleine : l'icône n'est nulle part à l'écran.
        let Some(button) = button.filter(|b| b.window().is_some_and(|w| w.screen().is_some())) else {
            return self.show_window();
        };
        let panel = self.ivars().panel.get_or_init(|| window::Panel::new(self));
        self.refresh();
        self.draw();
        let app = NSApplication::sharedApplication(mtm);
        app.activate();
        // Sinon il reste clair en mode sombre.
        panel.popover.setAppearance(Some(&app.effectiveAppearance()));
        panel.popover.showRelativeToRect_ofView_preferredEdge(button.bounds(), &button, NSRectEdge::MinY);
        self.schedule(REFRESH_VISIBLE);
    }

    fn show_options(&self, view: &NSView) {
        let menu = menu::options(self, !self.ivars().servers.borrow().is_empty(), self.window_open());
        let below = if view.isFlipped() { view.bounds().size.height + 4.0 } else { -4.0 };
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, below), Some(view));
    }

    fn show_window(&self) {
        let app = NSApplication::sharedApplication(self.mtm());
        if let Some(panel) = self.ivars().panel.get() {
            panel.popover.close();
        }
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
        let rows = self.rows();
        if let Some(window) = state.window.get() {
            window.reload(count, rows);
        }
        if let Some(panel) = state.panel.get() {
            panel.reload(count, rows);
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
                let error = match result {
                    Ok(stopped) => {
                        if let Some(stopped) = stopped {
                            stopped.remember(&mut app.ivars().stopped.borrow_mut());
                        }
                        None
                    }
                    Err(message) => Some(message),
                };
                app.refresh();
                app.draw();
                if let Some(message) = error {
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
