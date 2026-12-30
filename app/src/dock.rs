//! Segue's icon in the Dock, for when it isn't started from an app bundle.

use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::NSData;

const ICON: &[u8] = include_bytes!("../icon/segue.icns");

/// Shows the icon. It only stays if the app is already running its window:
/// macOS gives the app a new place in the Dock, without it, as that starts.
pub fn show_icon() {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(ICON);
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: only leaving out the image might not be allowed.
        unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&icon)) };
    }
}
