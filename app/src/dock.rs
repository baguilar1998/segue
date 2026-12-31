//! Segue's icon in the Dock, for when it isn't started as Segue.app.

use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::{NSBundle, NSData};

const ICON: &[u8] = include_bytes!("../icon/segue.icns");

/// Shows the icon. It only stays if the app is already running its window:
/// macOS gives the app a new place in the Dock, without it, as that starts.
///
/// Segue.app has its own icon, which macOS draws in the style the user chose
/// and which they can replace. This one would cover it, so it is left alone.
pub fn show_icon() {
    if NSBundle::mainBundle().bundleIdentifier().is_some() {
        return;
    }
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(ICON);
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: only leaving out the image might not be allowed.
        unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&icon)) };
    }
}
