//! Menu de l'icône de barre de menus, et menu principal de l'application.

use crate::app::{Delegate, count_label, details, tag, uptime};
use crate::scan::Server;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2_foundation::NSString;
use std::collections::HashSet;

pub fn fill(menu: &NSMenu, target: &Delegate, servers: &[Server], stopping: &HashSet<i32>) {
    let mtm = target.mtm();
    menu.removeAllItems();
    let header = NSMenuItem::sectionHeaderWithTitle(&NSString::from_str(&count_label(servers.len())), mtm);
    menu.addItem(&header);

    for server in servers {
        let stopping = stopping.contains(&server.main.pid);
        let ports: Vec<String> = server.ports.iter().map(|p| format!(":{}", p.number)).collect();
        let entry = item(&format!("{}  {}", server.project, ports.join(" ")), None, "", mtm);
        let subtitle = if stopping {
            "Arrêt en cours…".into()
        } else {
            format!("{} · {}", details(server), uptime(server))
        };
        entry.setSubtitle(Some(&NSString::from_str(&subtitle)));
        entry.setEnabled(!stopping);
        entry.setSubmenu(Some(&server_menu(target, server)));
        menu.addItem(&entry);
    }

    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&action(target, "Afficher la fenêtre", sel!(showWindow:), ""));
    let stop_all = action(target, "Tout arrêter…", sel!(stopAll:), "");
    stop_all.setEnabled(!servers.is_empty());
    menu.addItem(&stop_all);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&item("Quitter Vigie", Some(sel!(terminate:)), "q", mtm));
}

fn server_menu(target: &Delegate, server: &Server) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    let add = |title: &str, selector: Sel, port: u16| {
        let item = action(target, title, selector, "");
        item.setTag(tag(server, port));
        menu.addItem(&item);
    };
    if server.web {
        for port in &server.ports {
            add(&format!("Ouvrir {}", port.address()), sel!(openPort:), port.number);
        }
    }
    for port in &server.ports {
        add(&format!("Copier l'adresse {}", port.address()), sel!(copyPort:), port.number);
    }
    add("Ouvrir le dossier", sel!(openFolder:), 0);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add("Arrêter", sel!(stopServer:), 0);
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
            item("Masquer Vigie", Some(sel!(hide:)), "h", mtm),
            NSMenuItem::separatorItem(mtm),
            item("Quitter Vigie", Some(sel!(terminate:)), "q", mtm),
        ],
    );
    add(
        "Serveurs",
        &[
            action(target, "Actualiser", sel!(refreshNow:), "r"),
            action(target, "Tout arrêter…", sel!(stopAll:), ""),
        ],
    );
    add(
        "Fenêtre",
        &[
            item("Placer dans le Dock", Some(sel!(performMiniaturize:)), "m", mtm),
            item("Fermer", Some(sel!(performClose:)), "w", mtm),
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
