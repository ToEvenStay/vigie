//! Fenêtre : un serveur par ligne, avec ses adresses et un bouton d'arrêt.

use crate::app::{Delegate, tag};
use crate::lang::{self, t};
use crate::menu;
use crate::scan::Server;
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSButton, NSCellImagePosition, NSColor, NSFont,
    NSFontWeightSemibold, NSImage, NSLayoutAttribute, NSLayoutConstraintOrientation, NSLineBreakMode,
    NSScrollView, NSStackView, NSStackViewGravity, NSTableColumn, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewStyle, NSTextField, NSUserInterfaceLayoutOrientation,
    NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSPoint, NSRect, NSSize, NSString, ns_string};

const ROW_HEIGHT: f64 = 56.0;

pub struct Window {
    pub window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    empty: Retained<NSStackView>,
}

impl Window {
    pub fn new(delegate: &Delegate) -> Window {
        let mtm = delegate.mtm();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(700.0, 460.0));

        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), frame);
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("serveur"));
        table.addTableColumn(&column);
        // La colonne unique occupe toute la largeur et suit la fenêtre.
        table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::LastColumnOnlyAutoresizingStyle);
        table.setHeaderView(None);
        table.setRowHeight(ROW_HEIGHT);
        table.setStyle(NSTableViewStyle::Inset);
        table.setUsesAlternatingRowBackgroundColors(true);
        table.setAccessibilityLabel(Some(&NSString::from_str(t("Serveurs de développement", "Dev servers"))));
        // SAFETY: le délégué vit autant que l'application.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(delegate)));
            table.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        }

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&table));

        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        // SAFETY: `setReleasedWhenClosed(false)` juste après : Rust garde la fenêtre.
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        window.setTitle(ns_string!("Vigie"));
        window.setContentMinSize(NSSize::new(480.0, 200.0));
        window.setContentView(Some(&scroll));
        window.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        window.center();
        window.setFrameAutosaveName(ns_string!("Vigie"));

        let empty = empty_state(mtm);
        scroll.addSubview(&empty);
        empty.centerXAnchor().constraintEqualToAnchor(&scroll.centerXAnchor()).setActive(true);
        empty.centerYAnchor().constraintEqualToAnchor(&scroll.centerYAnchor()).setActive(true);

        Window { window, table, empty }
    }

    pub fn reload(&self, count: usize) {
        self.window.setSubtitle(&NSString::from_str(&lang::count(count)));
        self.empty.setHidden(count > 0);
        self.table.sizeLastColumnToFit();
        self.table.reloadData();
    }
}

fn empty_state(mtm: MainThreadMarker) -> Retained<NSStackView> {
    let title = label(t("Aucun serveur de développement", "No dev servers running"), 15.0, true, mtm);
    let hint = label(
        t("Lancez-en un : il apparaîtra ici tout seul.", "Start one and it will show up here."),
        12.0,
        false,
        mtm,
    );
    let stack = stack(&[&title, &hint], NSUserInterfaceLayoutOrientation::Vertical, 4.0, mtm);
    stack.setTranslatesAutoresizingMaskIntoConstraints(false);
    stack
}

pub fn row(delegate: &Delegate, server: &Server, stopping: bool) -> Retained<NSView> {
    let mtm = delegate.mtm();
    let name = label(&server.project, 13.0, true, mtm);
    let info = label(&server.summary(), 11.0, false, mtm);
    let text = stack(&[&name, &info], NSUserInterfaceLayoutOrientation::Vertical, 2.0, mtm);
    text.setAlignment(NSLayoutAttribute::Leading);
    text.setToolTip(Some(&NSString::from_str(&server.dir.to_string_lossy())));
    // Le texte se tronque avant les boutons quand la fenêtre rétrécit.
    for view in [&name, &info] {
        view.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        view.setContentCompressionResistancePriority_forOrientation(
            200.0,
            NSLayoutConstraintOrientation::Horizontal,
        );
    }

    let row = NSStackView::new(mtm);
    row.setSpacing(8.0);
    row.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 4.0, bottom: 0.0, right: 4.0 });
    row.addView_inGravity(&text, NSStackViewGravity::Leading);

    // Clic droit : les mêmes actions que dans la barre de menus.
    if !stopping {
        // SAFETY: les éléments du menu visent `delegate`, qui vit autant que l'app.
        unsafe { row.setMenu(Some(&menu::server_menu(delegate, server))) };
    }

    let add = |view: &NSView| row.addView_inGravity(view, NSStackViewGravity::Trailing);
    if stopping {
        add(&label(t("Arrêt en cours…", "Stopping…"), 12.0, false, mtm));
        return Retained::into_super(row);
    }
    for port in &server.ports {
        let address = port.address();
        if server.web {
            let open = button(delegate, &address, sel!(openPort:), tag(server, port.number));
            open.setImage(symbol("arrow.up.right", "").as_deref());
            open.setImagePosition(NSCellImagePosition::ImageTrailing);
            open.setToolTip(Some(&NSString::from_str(&format!("{} {address}", t("Ouvrir", "Open")))));
            add(&open);
        } else {
            add(&label(&address, 12.0, false, mtm));
        }
    }
    let copy = button(delegate, "", sel!(copyPort:), tag(server, server.ports[0].number));
    let hint = format!("{} {}", t("Copier l'adresse", "Copy address"), server.ports[0].address());
    copy.setImage(symbol("doc.on.doc", &hint).as_deref());
    copy.setImagePosition(NSCellImagePosition::ImageOnly);
    copy.setToolTip(Some(&NSString::from_str(&hint)));
    add(&copy);

    let stop = button(delegate, t("Arrêter", "Stop"), sel!(stopServer:), tag(server, 0));
    stop.setHasDestructiveAction(true);
    stop.setAccessibilityLabel(Some(&NSString::from_str(&format!(
        "{} {}",
        t("Arrêter", "Stop"),
        server.project
    ))));
    add(&stop);
    Retained::into_super(row)
}

fn button(delegate: &Delegate, title: &str, action: Sel, tag: isize) -> Retained<NSButton> {
    // SAFETY: `Delegate` implémente ces actions et vit autant que l'app.
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(delegate),
            Some(action),
            delegate.mtm(),
        )
    };
    button.setTag(tag);
    button
}

fn label(text: &str, size: f64, primary: bool, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    if primary {
        // SAFETY: constante exportée par AppKit.
        let weight = unsafe { NSFontWeightSemibold };
        label.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    } else {
        label.setFont(Some(&NSFont::systemFontOfSize(size)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    label
}

fn stack(
    views: &[&NSView],
    orientation: NSUserInterfaceLayoutOrientation,
    spacing: f64,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    stack.setOrientation(orientation);
    stack.setSpacing(spacing);
    stack
}

fn symbol(name: &str, description: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(description)),
    )
}
