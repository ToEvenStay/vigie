//! Présence dans le Dock : absente par défaut, la barre de menus suffit.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{NSUserDefaults, ns_string};

pub fn enabled() -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("dock"))
}

pub fn toggle(mtm: MainThreadMarker) {
    NSUserDefaults::standardUserDefaults().setBool_forKey(!enabled(), ns_string!("dock"));
    apply(mtm);
}

pub fn apply(mtm: MainThreadMarker) {
    let policy = match enabled() {
        true => NSApplicationActivationPolicy::Regular,
        false => NSApplicationActivationPolicy::Accessory,
    };
    NSApplication::sharedApplication(mtm).setActivationPolicy(policy);
}
