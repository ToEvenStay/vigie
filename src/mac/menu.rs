//! Menus : options, actions d'un serveur, et menu principal de l'application.

use crate::app::{Delegate, launch_tag, tag};
use crate::board::{LaunchId, State, start_label};
use crate::lang::t;
use crate::launch::Launch;
use crate::scan::Server;
use crate::sys::Owner;
use crate::{dock, login};
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

/// Réglages et actions générales : bouton engrenage, et clic droit sur l'icône.
pub fn options(target: &Delegate, any_server: bool, window_open: bool) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let add = |title: &str, selector: Sel| {
        let item = action(target, title, selector, "");
        menu.addItem(&item);
        item
    };
    if !window_open {
        add(t("Afficher la fenêtre", "Show window"), sel!(showWindow:));
    }
    add(t("Ajouter un projet…", "Add a project…"), sel!(addProject:));
    add(t("Tout arrêter…", "Stop all…"), sel!(stopAll:)).setEnabled(any_server);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    check(&add(t("Afficher dans le Dock", "Show in Dock"), sel!(toggleDock:)), dock::enabled());
    check(&add(t("Ouvrir au démarrage du Mac", "Open at login"), sel!(toggleLogin:)), login::enabled());
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&website_item(target));
    menu.addItem(&item(t("Quitter Vigie", "Quit Vigie"), Some(sel!(terminate:)), "q", mtm));
    menu
}

fn check(item: &NSMenuItem, on: bool) {
    item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
}

fn website_item(target: &Delegate) -> Retained<NSMenuItem> {
    let title = t("Site et mises à jour", "Website and updates");
    action(target, title, sel!(openWebsite:), "")
}

pub fn server_menu(target: &Delegate, server: &Server, favorite: bool) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    let add = |title: &str, selector: Sel, port: u16| {
        let item = action(target, title, selector, "");
        item.setTag(tag(server, port));
        menu.addItem(&item);
    };
    if server.web {
        for port in &server.ports {
            add(&format!("{} {}", t("Ouvrir", "Open"), port.address()), sel!(openPort:), port.number);
        }
    }
    for port in &server.ports {
        add(
            &format!("{} {}", t("Copier l'adresse", "Copy address"), port.address()),
            sel!(copyPort:),
            port.number,
        );
    }
    add(t("Ouvrir le dossier", "Open folder"), sel!(openFolder:), 0);
    if let Some(owner) = Owner::of(server.stop.pid) {
        add(&format!("{} {}", t("Afficher", "Show"), owner.name), sel!(showOwner:), 0);
    }
    add(favorite_title(favorite), sel!(toggleFavorite:), 0);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add(t("Arrêter", "Stop"), sel!(stopServer:), 0);
    menu
}

/// Clic droit sur un favori ou un serveur arrêté.
pub fn launch_menu(target: &Delegate, launch: &Launch, id: LaunchId, state: State) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    let add = |title: &str, selector: Sel| {
        let item = action(target, title, selector, "");
        item.setTag(launch_tag(id));
        menu.addItem(&item);
    };
    if state != State::Starting {
        add(start_label(id, launch), sel!(startLaunch:));
    }
    add(t("Ouvrir le dossier", "Open folder"), sel!(openLaunchFolder:));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add(favorite_title(!matches!(id, LaunchId::Stopped(_))), sel!(toggleFavorite:));
    if matches!(id, LaunchId::Stopped(_)) {
        add(t("Retirer de la liste", "Remove from the list"), sel!(forget:));
    }
    menu
}

fn favorite_title(favorite: bool) -> &'static str {
    if favorite {
        t("Retirer des favoris", "Remove from favorites")
    } else {
        t("Ajouter aux favoris", "Add to favorites")
    }
}

/// Menu en haut de l'écran quand la fenêtre est au premier plan.
pub fn main_menu(target: &Delegate) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let bar = NSMenu::new(mtm);
    let add = |title: &str, items: &[Retained<NSMenuItem>]| {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        items.iter().for_each(|i| menu.addItem(i));
        let holder = item(title, None, "", mtm);
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
    };
    add(
        "Vigie",
        &[
            item(t("À propos de Vigie", "About Vigie"), Some(sel!(orderFrontStandardAboutPanel:)), "", mtm),
            website_item(target),
            NSMenuItem::separatorItem(mtm),
            item(t("Masquer Vigie", "Hide Vigie"), Some(sel!(hide:)), "h", mtm),
            NSMenuItem::separatorItem(mtm),
            item(t("Quitter Vigie", "Quit Vigie"), Some(sel!(terminate:)), "q", mtm),
        ],
    );
    add(
        t("Serveurs", "Servers"),
        &[
            action(target, t("Ajouter un projet…", "Add a project…"), sel!(addProject:), "n"),
            action(target, t("Actualiser", "Refresh"), sel!(refreshNow:), "r"),
            action(target, t("Tout arrêter…", "Stop all…"), sel!(stopAll:), ""),
        ],
    );
    // Sans ce menu, Cmd+C et Cmd+V ne feraient rien dans le champ de la commande.
    add(
        t("Édition", "Edit"),
        &[
            item(t("Couper", "Cut"), Some(sel!(cut:)), "x", mtm),
            item(t("Copier", "Copy"), Some(sel!(copy:)), "c", mtm),
            item(t("Coller", "Paste"), Some(sel!(paste:)), "v", mtm),
            item(t("Tout sélectionner", "Select all"), Some(sel!(selectAll:)), "a", mtm),
        ],
    );
    add(
        t("Fenêtre", "Window"),
        &[
            item(t("Placer dans le Dock", "Minimize"), Some(sel!(performMiniaturize:)), "m", mtm),
            item(t("Fermer", "Close"), Some(sel!(performClose:)), "w", mtm),
        ],
    );
    bar
}

fn action(target: &Delegate, title: &str, selector: Sel, key: &str) -> Retained<NSMenuItem> {
    let item = item(title, Some(selector), key, target.mtm());
    // SAFETY: `Delegate` implémente les actions passées, et vit autant que l'app.
    unsafe { item.setTarget(Some(target)) };
    item
}

fn item(title: &str, selector: Option<Sel>, key: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    // SAFETY: les sélecteurs passés prennent tous l'expéditeur en argument.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            selector,
            &NSString::from_str(key),
        )
    }
}
