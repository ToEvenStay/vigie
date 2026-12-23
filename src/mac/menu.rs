//! Menu de l'icône de barre de menus, et menu principal de l'application.

use crate::actions::Stopped;
use crate::app::{Delegate, tag};
use crate::lang::{self, t};
use crate::login;
use crate::scan::Server;
use crate::sys::Owner;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem};
use objc2_foundation::NSString;
use std::collections::HashSet;

pub fn fill(
    menu: &NSMenu,
    target: &Delegate,
    servers: &[Server],
    stopping: &HashSet<i32>,
    stopped: &[Stopped],
) {
    let mtm = target.mtm();
    menu.removeAllItems();
    let header = NSMenuItem::sectionHeaderWithTitle(&NSString::from_str(&lang::count(servers.len())), mtm);
    menu.addItem(&header);

    for server in servers {
        let stopping = stopping.contains(&server.main.pid);
        let ports: Vec<String> = server.ports.iter().map(|p| format!(":{}", p.number)).collect();
        let entry = item(&format!("{}  {}", server.project, ports.join(" ")), None, "", mtm);
        let subtitle =
            if stopping { t("Arrêt en cours…", "Stopping…").into() } else { server.summary() };
        entry.setSubtitle(Some(&NSString::from_str(&subtitle)));
        entry.setEnabled(!stopping);
        entry.setSubmenu(Some(&server_menu(target, server)));
        menu.addItem(&entry);
    }

    if !stopped.is_empty() {
        let title = NSString::from_str(t("Arrêtés récemment", "Recently stopped"));
        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(&title, mtm));
        for (i, server) in stopped.iter().enumerate() {
            let title = format!("{} {}", t("Relancer", "Restart"), server.name);
            let item = action(target, &title, sel!(restart:), "");
            item.setTag(i as isize);
            menu.addItem(&item);
        }
    }

    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&action(target, t("Afficher la fenêtre", "Show window"), sel!(showWindow:), ""));
    let stop_all = action(target, t("Tout arrêter…", "Stop all…"), sel!(stopAll:), "");
    stop_all.setEnabled(!servers.is_empty());
    menu.addItem(&stop_all);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&login_item(target));
    menu.addItem(&website_item(target));
    menu.addItem(&item(t("Quitter Vigie", "Quit Vigie"), Some(sel!(terminate:)), "q", mtm));
}

fn login_item(target: &Delegate) -> Retained<NSMenuItem> {
    let title = t("Ouvrir au démarrage du Mac", "Open at login");
    let item = action(target, title, sel!(toggleLogin:), "");
    item.setState(if login::enabled() { NSControlStateValueOn } else { NSControlStateValueOff });
    item
}

fn website_item(target: &Delegate) -> Retained<NSMenuItem> {
    let title = t("Site et mises à jour", "Website and updates");
    action(target, title, sel!(openWebsite:), "")
}

pub fn server_menu(target: &Delegate, server: &Server) -> Retained<NSMenu> {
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
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add(t("Arrêter", "Stop"), sel!(stopServer:), 0);
    menu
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
            action(target, t("Actualiser", "Refresh"), sel!(refreshNow:), "r"),
            action(target, t("Tout arrêter…", "Stop all…"), sel!(stopAll:), ""),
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
