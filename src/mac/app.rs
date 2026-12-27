//! Interface : icône de barre de menus, son panneau et la fenêtre, dans un seul processus.

use crate::actions;
use crate::board::{Board, LaunchId, Row};
use crate::lang::{self, t};
use crate::launch::{self, Launch};
use crate::scan::{self, Listening, Port, Server, now_secs};
use crate::sys::Owner;
use crate::{dock, login, menu, window};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSApplicationDelegate,
    NSCellImagePosition, NSComboBox, NSControlTextEditingDelegate, NSEventMask, NSEventModifierFlags,
    NSEventType, NSFontWeightSemibold, NSImage, NSImageSymbolConfiguration, NSModalResponseOK, NSOpenPanel,
    NSPasteboard, NSPasteboardTypeString, NSPopoverDelegate, NSStatusBar, NSStatusItem, NSTableColumn,
    NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSVariableStatusItemLength, NSView,
    NSWindowDelegate, NSWindowOcclusionState,
};
use objc2_foundation::{
    NSInteger, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSize, NSString,
    NSTimer, ns_string,
};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::Path;
use std::time::Duration;

/// Page de Vigie, où trouver la dernière version.
const WEBSITE: &str = "https://vigie.toevenstay.com";

/// Intervalle entre deux regards, en secondes. L'ouverture du panneau déclenche
/// toujours un scan : l'intervalle long ne concerne que le compteur de l'icône.
const REFRESH_VISIBLE: f64 = 2.0;
const REFRESH_HIDDEN: f64 = 10.0;

/// Taille du symbole dans la barre de menus, en points : la hauteur des icônes de macOS.
const ICON_SIZE: f64 = 15.0;

thread_local! {
    /// N'existe que sur le thread principal, pour les retours d'actions.
    static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
}

#[derive(Default)]
pub struct State {
    board: RefCell<Board>,
    /// Ce qui est affiché, tiré de `board`.
    rows: RefCell<Vec<Row>>,
    /// Ce qui écoutait au dernier scan.
    listening: RefCell<Listening>,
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
            if !self.window_seen() {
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

        /// Fenêtre recouverte, réduite, sur un autre bureau, ou de nouveau visible.
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn window_did_change_occlusion(&self, _: &NSNotification) {
            if self.window_seen() {
                self.refresh();
                self.schedule(REFRESH_VISIBLE);
            } else if !self.panel_open() {
                self.schedule(REFRESH_HIDDEN);
            }
        }
    }

    unsafe impl NSTableViewDataSource for Delegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> NSInteger {
            self.ivars().rows.borrow().len() as NSInteger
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
            let listening = scan::listening();
            // Rien à l'écran : seul compte le nombre de serveurs.
            if self.window_seen() || self.panel_open() || *self.ivars().listening.borrow() != listening {
                self.update(listening);
            }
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

        #[unsafe(method(startLaunch:))]
        fn start_launch(&self, sender: &AnyObject) {
            let launch = launch_id(sender).and_then(|id| self.ivars().board.borrow_mut().start(id));
            self.draw();
            if let Some(launch) = launch {
                self.start(launch);
            }
        }

        #[unsafe(method(forget:))]
        fn forget(&self, sender: &AnyObject) {
            if let Some(id) = launch_id(sender) {
                self.ivars().board.borrow_mut().forget(id);
                self.draw();
            }
        }

        #[unsafe(method(toggleFavorite:))]
        fn toggle_favorite(&self, sender: &AnyObject) {
            let result = match (launch_id(sender), self.target(sender)) {
                (Some(id), _) => self.ivars().board.borrow_mut().toggle_launch(id),
                (None, Some((server, _))) => self.ivars().board.borrow_mut().toggle_server(&server),
                (None, None) => return,
            };
            self.favorites_changed(result);
        }

        #[unsafe(method(openLaunchFolder:))]
        fn open_launch_folder(&self, sender: &AnyObject) {
            let board = self.ivars().board.borrow();
            if let Some(dir) = launch_id(sender).and_then(|id| Some(board.launch(id)?.dir.clone())) {
                background(move || actions::open(dir.as_os_str()));
            }
        }

        #[unsafe(method(addProject:))]
        fn add_project(&self, _: Option<&AnyObject>) {
            let from_window = self.window_open();
            if let Some(panel) = self.ivars().panel.get() {
                panel.popover.close();
            }
            if let Some(launch) = self.ask_project() {
                let result = self.ivars().board.borrow_mut().add(launch);
                self.favorites_changed(result);
                if from_window { self.show_window() } else { self.show_panel() }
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
            let servers = self.ivars().board.borrow().servers().to_vec();
            if self.confirm_stop_all(&servers) {
                servers.into_iter().for_each(|s| self.stop(s));
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let state = State { board: RefCell::new(Board::load()), ..State::default() };
        let this = Self::alloc(mtm).set_ivars(state);
        // SAFETY: signature correcte de `-[NSObject init]`.
        unsafe { msg_send![super(this), init] }
    }

    fn row_view(&self, row: NSInteger) -> Option<Retained<NSView>> {
        Some(window::row(self, self.ivars().rows.borrow().get(usize::try_from(row).ok()?)?))
    }

    fn window_open(&self) -> bool {
        self.ivars().window.get().is_some_and(|w| w.window.isVisible())
    }

    /// Au moins une partie de la fenêtre est vraiment à l'écran.
    fn window_seen(&self) -> bool {
        self.window_open()
            && self
                .ivars()
                .window
                .get()
                .is_some_and(|w| w.window.occlusionState().contains(NSWindowOcclusionState::Visible))
    }

    fn panel_open(&self) -> bool {
        self.ivars().panel.get().is_some_and(|p| p.popover.isShown())
    }

    fn start(&self, launch: Launch) {
        std::thread::spawn(move || {
            if let Err(message) = launch.start() {
                on_main(move |app| {
                    app.ivars().board.borrow_mut().start_failed(&launch);
                    app.draw();
                    app.alert(t("Lancement impossible", "Could not start"), &message);
                });
            }
        });
    }

    fn favorites_changed(&self, result: Result<(), String>) {
        self.draw();
        if let Err(message) = result {
            self.alert(t("Favoris inchangés", "Favorites unchanged"), &message);
        }
    }

    /// Demande un dossier, puis la commande à y lancer.
    fn ask_project(&self) -> Option<Launch> {
        let mtm = self.mtm();
        NSApplication::sharedApplication(mtm).activate();
        let picker = NSOpenPanel::openPanel(mtm);
        picker.setCanChooseDirectories(true);
        picker.setCanChooseFiles(false);
        picker.setMessage(Some(&NSString::from_str(t(
            "Choisissez le dossier du projet à lancer.",
            "Choose the folder of the project to start.",
        ))));
        picker.setPrompt(Some(&NSString::from_str(t("Choisir", "Choose"))));
        if picker.runModal() != NSModalResponseOK {
            return None;
        }
        self.ask_command(Path::new(&picker.URL()?.path()?.to_string()))
    }

    fn ask_command(&self, dir: &Path) -> Option<Launch> {
        let mtm = self.mtm();
        let command = NSComboBox::initWithFrame(
            NSComboBox::alloc(mtm),
            NSRect::new(NSPoint::ZERO, NSSize::new(320.0, 26.0)),
        );
        let found: Vec<String> = launch::suggestions(dir).iter().map(|c| c.join(" ")).collect();
        for line in &found {
            // SAFETY: une liste déroulante de textes accepte des NSString.
            unsafe { command.addItemWithObjectValue(&NSString::from_str(line)) };
        }
        command.setStringValue(&NSString::from_str(found.first().map_or("", String::as_str)));
        command.setPlaceholderString(Some(ns_string!("npm run dev")));
        command.setAccessibilityLabel(Some(&NSString::from_str(t("Commande", "Command"))));

        let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(&match lang::french() {
            true => format!("Avec quelle commande lancer « {name} » ?"),
            false => format!("Which command starts “{name}”?"),
        }));
        alert.setInformativeText(&NSString::from_str(match found.is_empty() {
            true => t(
                "Vigie n'en a pas trouvé dans ce dossier. Écrivez celle que vous tapez dans le terminal.",
                "Vigie found none in this folder. Type the one you use in the terminal.",
            ),
            false => t(
                "Elle sera lancée dans ce dossier. Vous pouvez la modifier.",
                "It will run in this folder. You can edit it.",
            ),
        }));
        alert.setAccessoryView(Some(&command));
        alert.addButtonWithTitle(&NSString::from_str(t("Ajouter aux favoris", "Add to favorites")));
        alert
            .addButtonWithTitle(&NSString::from_str(t("Annuler", "Cancel")))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        alert.window().setInitialFirstResponder(Some(&command));
        let chosen = alert.runModal() == NSAlertFirstButtonReturn;
        chosen.then(|| Launch::parse(dir, &command.stringValue().to_string()))?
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
            // Par défaut, ses traits fins paraissent gris et petits à côté des icônes de macOS.
            // SAFETY: constante exportée par AppKit.
            let weight = unsafe { NSFontWeightSemibold };
            let style = NSImageSymbolConfiguration::configurationWithPointSize_weight(ICON_SIZE, weight);
            let image = image.and_then(|i| i.imageWithSymbolConfiguration(&style));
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
        let menu = menu::options(self, !self.ivars().board.borrow().servers().is_empty(), self.window_open());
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
        self.update(scan::listening());
    }

    fn update(&self, listening: Listening) {
        let state = self.ivars();
        state.board.borrow_mut().update(scan::scan(&listening));
        state.listening.replace(listening);
        let changed = *state.rows.borrow() != state.board.borrow().rows();
        // Les durées affichées avancent d'une minute à la fois.
        if changed || state.drawn_minute.get() != now_secs() / 60 {
            self.draw();
        }
    }

    fn draw(&self) {
        let state = self.ivars();
        state.drawn_minute.set(now_secs() / 60);
        let count = state.board.borrow().servers().len();
        state.rows.replace(state.board.borrow().rows());
        if let Some(button) = state.status_item.get().and_then(|i| i.button(self.mtm())) {
            let title = if count == 0 { String::new() } else { count.to_string() };
            button.setTitle(&NSString::from_str(&title));
        }
        // Aucun `borrow_mut` ici : la table relit l'état pendant `reload`.
        let rows = state.rows.borrow().len();
        if let Some(window) = state.window.get() {
            window.reload(count, rows);
        }
        if let Some(panel) = state.panel.get() {
            panel.reload(count, rows);
        }
    }

    /// Retrouve le serveur visé par un bouton ou un élément de menu.
    fn target(&self, sender: &AnyObject) -> Option<(Server, Port)> {
        let tag = tag_of(sender);
        let (pid, number) = ((tag >> 16) as i32, (tag & 0xffff) as u16);
        let board = self.ivars().board.borrow();
        let server = board.servers().iter().find(|s| s.main.pid == pid)?;
        let port = server.ports.iter().find(|p| p.number == number).or(server.ports.first())?;
        Some((server.clone(), port.clone()))
    }

    fn stop(&self, server: Server) {
        if !self.ivars().board.borrow_mut().stop_begins(&server) {
            return;
        }
        self.draw();
        std::thread::spawn(move || {
            let result = actions::stop(&server);
            on_main(move |app| {
                let (stopped, error) = match result {
                    Ok(stopped) => (stopped, None),
                    Err(message) => (None, Some(message)),
                };
                app.ivars().board.borrow_mut().stop_ends(&server, stopped);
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

/// Même chose pour un favori ou un serveur arrêté. Un pid décalé dépasse
/// toujours 65535 : les deux sortes de `tag` ne se confondent pas. Un serveur d'un
/// favori est sous -65535, un serveur arrêté juste sous zéro.
pub fn launch_tag(id: LaunchId) -> NSInteger {
    match id {
        LaunchId::Favorite(i) => i as NSInteger,
        LaunchId::Stopped(i) => -1 - i as NSInteger,
        LaunchId::Part(i, j) => -(((i as NSInteger + 1) << 16) | j as NSInteger),
    }
}

fn launch_id(sender: &AnyObject) -> Option<LaunchId> {
    match tag_of(sender) {
        tag @ 0..=0xffff => Some(LaunchId::Favorite(tag as usize)),
        tag if tag < -0xffff => Some(LaunchId::Part((-tag >> 16) as usize - 1, (-tag & 0xffff) as usize)),
        tag if tag < 0 => Some(LaunchId::Stopped((-1 - tag) as usize)),
        _ => None,
    }
}

fn tag_of(sender: &AnyObject) -> NSInteger {
    // SAFETY: nos actions ne sont reliées qu'à des NSButton et NSMenuItem,
    // qui ont tous deux `-tag`.
    unsafe { msg_send![sender, tag] }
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
