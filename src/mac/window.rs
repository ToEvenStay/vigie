//! La liste, un serveur par ligne, dans la fenêtre et dans le panneau de l'icône.

use crate::app::{Delegate, launch_tag, tag};
use crate::board::{LaunchId, Row, State};
use crate::lang::{self, t};
use crate::menu;
use crate::scan::Server;
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSBezelStyle, NSBox, NSBoxType, NSButton, NSCellImagePosition,
    NSColor, NSFont, NSFontWeightSemibold, NSImage, NSLayoutAttribute, NSLayoutConstraint,
    NSLayoutConstraintOrientation, NSLineBreakMode, NSPopover, NSPopoverBehavior, NSScrollView, NSStackView,
    NSStackViewGravity, NSTableColumn, NSTableView, NSTableViewColumnAutoresizingStyle, NSTableViewStyle,
    NSTextField, NSTitlebarAccessoryViewController, NSUserInterfaceLayoutOrientation, NSView,
    NSViewController, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSPoint, NSRect, NSSize, NSString, ns_string};

const ROW_HEIGHT: f64 = 56.0;

struct List {
    view: Retained<NSView>,
    scroll: Retained<NSScrollView>,
    table: Retained<NSTableView>,
    empty: Retained<NSStackView>,
}

impl List {
    fn new(delegate: &Delegate, size: NSSize) -> List {
        let mtm = delegate.mtm();
        let frame = NSRect::new(NSPoint::ZERO, size);

        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), frame);
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("serveur"));
        table.addTableColumn(&column);
        // La colonne unique occupe toute la largeur et suit la fenêtre.
        table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::LastColumnOnlyAutoresizingStyle);
        table.setHeaderView(None);
        table.setRowHeight(ROW_HEIGHT);
        table.setStyle(NSTableViewStyle::Inset);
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

        // Le message vide est à côté de la liste : NSScrollView place lui-même ses
        // sous-vues, sans tenir compte des contraintes.
        let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
        let empty = empty_state(mtm);
        scroll.setTranslatesAutoresizingMaskIntoConstraints(false);
        view.addSubview(&scroll);
        view.addSubview(&empty);
        let constraints = [
            scroll.topAnchor().constraintEqualToAnchor(&view.topAnchor()),
            scroll.bottomAnchor().constraintEqualToAnchor(&view.bottomAnchor()),
            scroll.leadingAnchor().constraintEqualToAnchor(&view.leadingAnchor()),
            scroll.trailingAnchor().constraintEqualToAnchor(&view.trailingAnchor()),
            empty.centerXAnchor().constraintEqualToAnchor(&view.centerXAnchor()),
            empty.centerYAnchor().constraintEqualToAnchor(&view.centerYAnchor()),
        ];
        constraints.iter().for_each(|c| c.setActive(true));
        List { view, scroll, table, empty }
    }

    fn reload(&self, rows: usize) {
        self.empty.setHidden(rows > 0);
        self.table.sizeLastColumnToFit();
        self.table.reloadData();
    }

    /// Hauteur qui montre toutes les lignes, marges comprises.
    fn height(&self, rows: usize) -> f64 {
        let Some(last) = rows.checked_sub(1) else {
            return 2.5 * ROW_HEIGHT;
        };
        let (first, last) = (self.table.rectOfRow(0), self.table.rectOfRow(last as isize));
        last.origin.y + last.size.height + first.origin.y
    }
}

pub struct Window {
    pub window: Retained<NSWindow>,
    list: List,
}

impl Window {
    pub fn new(delegate: &Delegate) -> Window {
        let mtm = delegate.mtm();
        let size = NSSize::new(700.0, 460.0);
        let frame = NSRect::new(NSPoint::ZERO, size);
        let list = List::new(delegate, size);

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
        window.setContentView(Some(&list.view));
        window.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        window.center();
        window.setFrameAutosaveName(ns_string!("Vigie"));

        // Sans icône dans le Dock, macOS masque le menu du haut : les options restent ici.
        let step = BUTTON + 4.0;
        let bar = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::ZERO, NSSize::new(2.0 * step + 4.0, BUTTON)),
        );
        for (i, button) in [add_button(delegate), options_button(delegate)].iter().enumerate() {
            let origin = NSPoint::new(i as f64 * step, 0.0);
            button.setFrame(NSRect::new(origin, NSSize::new(BUTTON, BUTTON)));
            bar.addSubview(button);
        }
        let accessory = NSTitlebarAccessoryViewController::new(mtm);
        accessory.setView(&bar);
        accessory.setLayoutAttribute(NSLayoutAttribute::Trailing);
        window.addTitlebarAccessoryViewController(&accessory);

        Window { window, list }
    }

    pub fn reload(&self, servers: usize, rows: usize) {
        // Sans aucune ligne, le message au centre le dit déjà.
        let count = if rows == 0 { String::new() } else { lang::count(servers) };
        self.window.setSubtitle(&NSString::from_str(&count));
        self.list.table.setUsesAlternatingRowBackgroundColors(rows > 0);
        self.list.reload(rows);
    }
}

/// Côté des boutons à icône seule.
const BUTTON: f64 = 28.0;
const HEADER: f64 = 44.0;

/// Panneau sous l'icône de la barre de menus : la même liste que la fenêtre.
pub struct Panel {
    pub popover: Retained<NSPopover>,
    title: Retained<NSTextField>,
    list: List,
    /// Le panneau prend la taille de son contenu.
    height: Retained<NSLayoutConstraint>,
}

impl Panel {
    const WIDTH: f64 = 600.0;
    /// Au-delà, la liste défile.
    const MAX_LIST: f64 = 9.0 * ROW_HEIGHT;

    pub fn new(delegate: &Delegate) -> Panel {
        let mtm = delegate.mtm();
        let list = List::new(delegate, NSSize::new(Self::WIDTH, Self::MAX_LIST));
        list.view.setTranslatesAutoresizingMaskIntoConstraints(false);
        list.scroll.setDrawsBackground(false);

        let title = label("", 13.0, true, mtm);
        let open =
            icon_button(delegate, "macwindow", t("Afficher la fenêtre", "Show window"), sel!(showWindow:));
        let header = NSStackView::new(mtm);
        header.setTranslatesAutoresizingMaskIntoConstraints(false);
        header.setSpacing(4.0);
        header.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 20.0, bottom: 0.0, right: 12.0 });
        header.addView_inGravity(&title, NSStackViewGravity::Leading);
        header.addView_inGravity(&add_button(delegate), NSStackViewGravity::Trailing);
        header.addView_inGravity(&open, NSStackViewGravity::Trailing);
        header.addView_inGravity(&options_button(delegate), NSStackViewGravity::Trailing);

        // Fond opaque, flèche comprise : le texte reste lisible sur tout fond d'écran.
        let fill = NSBox::new(mtm);
        fill.setTranslatesAutoresizingMaskIntoConstraints(false);
        fill.setBoxType(NSBoxType::Custom);
        fill.setBorderWidth(0.0);
        fill.setFillColor(&NSColor::controlBackgroundColor());

        let height = list.view.heightAnchor().constraintEqualToConstant(Self::MAX_LIST);
        height.setActive(true);
        list.view.widthAnchor().constraintEqualToConstant(Self::WIDTH).setActive(true);

        let root = NSView::new(mtm);
        let safe = root.safeAreaLayoutGuide();
        root.addSubview(&fill);
        root.addSubview(&header);
        root.addSubview(&list.view);
        let constraints = [
            fill.topAnchor().constraintEqualToAnchor(&root.topAnchor()),
            fill.bottomAnchor().constraintEqualToAnchor(&root.bottomAnchor()),
            fill.leadingAnchor().constraintEqualToAnchor(&root.leadingAnchor()),
            fill.trailingAnchor().constraintEqualToAnchor(&root.trailingAnchor()),
            header.topAnchor().constraintEqualToAnchor(&safe.topAnchor()),
            header.leadingAnchor().constraintEqualToAnchor(&safe.leadingAnchor()),
            header.trailingAnchor().constraintEqualToAnchor(&safe.trailingAnchor()),
            header.heightAnchor().constraintEqualToConstant(HEADER),
            list.view.topAnchor().constraintEqualToAnchor(&header.bottomAnchor()),
            list.view.leadingAnchor().constraintEqualToAnchor(&safe.leadingAnchor()),
            list.view.trailingAnchor().constraintEqualToAnchor(&safe.trailingAnchor()),
            list.view.bottomAnchor().constraintEqualToAnchor(&safe.bottomAnchor()),
        ];
        constraints.iter().for_each(|c| c.setActive(true));

        let controller = NSViewController::new(mtm);
        controller.setView(&root);
        let popover = NSPopover::new(mtm);
        popover.setContentViewController(Some(&controller));
        popover.setHasFullSizeContent(true);
        // Un clic ailleurs le ferme, comme un menu.
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        Panel { popover, title, list, height }
    }

    pub fn reload(&self, servers: usize, rows: usize) {
        let title = if rows == 0 { "Vigie".into() } else { lang::count(servers) };
        self.title.setStringValue(&NSString::from_str(&title));
        self.list.reload(rows);
        self.height.setConstant(self.list.height(rows).min(Self::MAX_LIST));
    }
}

fn add_button(delegate: &Delegate) -> Retained<NSButton> {
    icon_button(delegate, "plus", t("Ajouter un projet", "Add a project"), sel!(addProject:))
}

fn options_button(delegate: &Delegate) -> Retained<NSButton> {
    icon_button(delegate, "gearshape", t("Options", "Options"), sel!(showOptions:))
}

fn icon_button(delegate: &Delegate, icon: &str, hint: &str, action: Sel) -> Retained<NSButton> {
    let button = button(delegate, "", action, 0);
    button.setImage(symbol(icon, hint).as_deref());
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    button.setToolTip(Some(&NSString::from_str(hint)));
    button.setBezelStyle(NSBezelStyle::AccessoryBarAction);
    button.setShowsBorderOnlyWhileMouseInside(true);
    button
}

fn empty_state(mtm: MainThreadMarker) -> Retained<NSStackView> {
    let title = label(t("Aucun serveur de développement", "No dev servers running"), 15.0, true, mtm);
    let hint = label(
        t(
            "Lancez-en un : il apparaîtra ici. Ou ajoutez un projet avec le bouton +.",
            "Start one and it will show up here. Or add a project with the + button.",
        ),
        12.0,
        false,
        mtm,
    );
    let stack = stack(&[&title, &hint], NSUserInterfaceLayoutOrientation::Vertical, 4.0, mtm);
    stack.setTranslatesAutoresizingMaskIntoConstraints(false);
    stack
}

/// Une ligne : l'étoile, le texte, puis les boutons à droite.
pub fn row(delegate: &Delegate, content: &Row) -> Retained<NSView> {
    let mtm = delegate.mtm();
    let (tag, dir) = match content {
        Row::Server { server, .. } => (tag(server, 0), &server.dir),
        Row::Launch { launch, id, .. } => (launch_tag(*id), &launch.dir),
    };
    let name = label(content.title(), 13.0, true, mtm);
    let info = label(&content.info(), 11.0, false, mtm);
    let text = stack(&[&name, &info], NSUserInterfaceLayoutOrientation::Vertical, 2.0, mtm);
    text.setAlignment(NSLayoutAttribute::Leading);
    text.setToolTip(Some(&NSString::from_str(&dir.to_string_lossy())));
    // Le texte se tronque avant les boutons quand la fenêtre rétrécit.
    for view in [&name, &info] {
        view.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        view.setContentCompressionResistancePriority_forOrientation(
            200.0,
            NSLayoutConstraintOrientation::Horizontal,
        );
    }

    let favorite = content.is_favorite();
    let icon = if favorite { "star.fill" } else { "star" };
    let star = icon_button(delegate, icon, &content.star_label(), sel!(toggleFavorite:));
    star.setTag(tag);
    // Avec un contour, macOS ignore la couleur demandée.
    star.setBordered(false);
    star.widthAnchor().constraintEqualToConstant(24.0).setActive(true);
    star.heightAnchor().constraintEqualToConstant(BUTTON).setActive(true);
    let color = if favorite { NSColor::systemYellowColor() } else { NSColor::tertiaryLabelColor() };
    star.setContentTintColor(Some(&color));

    let row = NSStackView::new(mtm);
    row.setSpacing(8.0);
    row.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 0.0, bottom: 0.0, right: 4.0 });
    row.addView_inGravity(&star, NSStackViewGravity::Leading);
    row.addView_inGravity(&text, NSStackViewGravity::Leading);
    // Clic droit : toutes les actions de la ligne.
    let menu = match content {
        Row::Server { stopping: true, .. } => None,
        Row::Server { server, .. } => Some(menu::server_menu(delegate, server, favorite)),
        Row::Launch { id, state, .. } => Some(menu::launch_menu(delegate, *id, *state)),
    };
    // SAFETY: les éléments du menu visent `delegate`, qui vit autant que l'app.
    unsafe { row.setMenu(menu.as_deref()) };

    match content {
        Row::Server { stopping: true, .. } => {
            star.setEnabled(false);
            let wait = label(t("Arrêt en cours…", "Stopping…"), 12.0, false, mtm);
            row.addView_inGravity(&wait, NSStackViewGravity::Trailing);
        }
        Row::Server { server, .. } => server_buttons(delegate, server, &row),
        Row::Launch { id, state, .. } => launch_buttons(delegate, content.title(), *id, *state, &row),
    }
    Retained::into_super(row)
}

fn server_buttons(delegate: &Delegate, server: &Server, row: &NSStackView) {
    let mtm = delegate.mtm();
    let add = |view: &NSView| row.addView_inGravity(view, NSStackViewGravity::Trailing);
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

    let stop =
        named_button(delegate, t("Arrêter", "Stop"), &server.project, sel!(stopServer:), tag(server, 0));
    stop.setHasDestructiveAction(true);
    add(&stop);
}

/// Un favori arrêté, ou un serveur arrêté depuis Vigie.
fn launch_buttons(delegate: &Delegate, name: &str, id: LaunchId, state: State, row: &NSStackView) {
    let add = |view: &NSView| row.addView_inGravity(view, NSStackViewGravity::Trailing);
    let tag = launch_tag(id);
    if state == State::Starting {
        return add(&label(t("Démarrage…", "Starting…"), 12.0, false, delegate.mtm()));
    }
    let start = match id {
        LaunchId::Favorite(_) => t("Lancer", "Start"),
        LaunchId::Stopped(_) => t("Relancer", "Restart"),
    };
    if matches!(id, LaunchId::Stopped(_)) {
        add(&named_button(delegate, t("Retirer", "Remove"), name, sel!(forget:), tag));
    }
    add(&named_button(delegate, start, name, sel!(startLaunch:), tag));
}

/// Un lecteur d'écran annonce aussi à quel projet se rapporte le bouton.
fn named_button(delegate: &Delegate, title: &str, name: &str, action: Sel, tag: isize) -> Retained<NSButton> {
    let button = button(delegate, title, action, tag);
    button.setAccessibilityLabel(Some(&NSString::from_str(&format!("{title} {name}"))));
    button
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
