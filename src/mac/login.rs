//! Ouverture automatique au démarrage de la session.

use objc2::msg_send;
use objc2::rc::Retained;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// Codes à quatre lettres d'AppleEvents (<AERegistry.h>).
const OPEN_APPLICATION: u32 = u32::from_be_bytes(*b"oapp");
const PROPERTY_DATA: u32 = u32::from_be_bytes(*b"prdt");
const LAUNCHED_AS_LOGIN_ITEM: u32 = u32::from_be_bytes(*b"lgit");

pub fn enabled() -> bool {
    // SAFETY: simple lecture d'état.
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

/// Active ou désactive l'ouverture automatique. macOS peut demander à
/// l'utilisateur de confirmer : on ouvre alors les Réglages au bon endroit.
pub fn toggle() -> Result<(), String> {
    // SAFETY: appels sans argument, depuis le thread principal.
    unsafe {
        let service = SMAppService::mainAppService();
        let result = if service.status() == SMAppServiceStatus::Enabled {
            service.unregisterAndReturnError()
        } else {
            service.registerAndReturnError()
        };
        if service.status() == SMAppServiceStatus::RequiresApproval {
            SMAppService::openSystemSettingsLoginItems();
            return Ok(());
        }
        result.map_err(|e| e.localizedDescription().to_string())
    }
}

/// Vrai si c'est macOS qui vient d'ouvrir Vigie avec la session. À appeler
/// pendant `applicationDidFinishLaunching`, où l'événement est encore courant.
pub fn launched_at_login() -> bool {
    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // SAFETY: signatures de NSAppleEventDescriptor.h, dont les codes sont des u32.
    unsafe {
        let id: u32 = msg_send![&event, eventID];
        let data: Option<Retained<NSAppleEventDescriptor>> =
            msg_send![&event, paramDescriptorForKeyword: PROPERTY_DATA];
        id == OPEN_APPLICATION && data.is_some_and(|d| d.enumCodeValue() == LAUNCHED_AS_LOGIN_ITEM)
    }
}
