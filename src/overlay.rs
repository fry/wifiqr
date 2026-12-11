//! Large status panel over the camera preview: "QR code detected / Joining…",
//! "Connected", "Could not join".

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSFont, NSFontWeightMedium, NSImage,
    NSImageSymbolConfiguration, NSImageView, NSProgressIndicator, NSProgressIndicatorStyle,
    NSTextAlignment, NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// QR code found, join in progress.
    Joining,
    /// Waiting for the admin password to replace a saved network.
    Replacing,
    Connected,
    Failed,
}

pub struct Overlay {
    view: Retained<NSVisualEffectView>,
    icon: Retained<NSImageView>,
    title: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    spinner: Retained<NSProgressIndicator>,
}

const BOX_W: f64 = 560.0;
const BOX_H: f64 = 250.0;

impl Overlay {
    /// Create the overlay as a hidden subview of `parent`, covering it.
    pub fn new(parent: &NSView, mtm: MainThreadMarker) -> Self {
        let view =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), parent.bounds());
        view.setMaterial(NSVisualEffectMaterial::HUDWindow);
        view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        view.setState(NSVisualEffectState::Active);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.setHidden(true);

        // A fixed-size box that stays centered when the window resizes.
        let b = parent.bounds();
        let boxv = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(
                NSPoint::new((b.size.width - BOX_W) / 2.0, (b.size.height - BOX_H) / 2.0),
                NSSize::new(BOX_W, BOX_H),
            ),
        );
        boxv.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewMinXMargin
                | NSAutoresizingMaskOptions::ViewMaxXMargin
                | NSAutoresizingMaskOptions::ViewMinYMargin
                | NSAutoresizingMaskOptions::ViewMaxYMargin,
        );
        view.addSubview(&boxv);

        let icon = NSImageView::new(mtm);
        icon.setFrame(NSRect::new(
            NSPoint::new((BOX_W - 80.0) / 2.0, 160.0),
            NSSize::new(80.0, 80.0),
        ));
        boxv.addSubview(&icon);

        let title = NSTextField::labelWithString(ns_string!(""), mtm);
        title.setFrame(NSRect::new(
            NSPoint::new(0.0, 116.0),
            NSSize::new(BOX_W, 34.0),
        ));
        title.setFont(Some(&NSFont::boldSystemFontOfSize(26.0)));
        title.setAlignment(NSTextAlignment::Center);
        boxv.addSubview(&title);

        let detail = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        detail.setFrame(NSRect::new(
            NSPoint::new(0.0, 50.0),
            NSSize::new(BOX_W, 62.0),
        ));
        detail.setFont(Some(&NSFont::systemFontOfSize(16.0)));
        detail.setAlignment(NSTextAlignment::Center);
        detail.setTextColor(Some(&NSColor::secondaryLabelColor()));
        boxv.addSubview(&detail);

        let spinner = NSProgressIndicator::new(mtm);
        spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        spinner.setFrame(NSRect::new(
            NSPoint::new((BOX_W - 32.0) / 2.0, 8.0),
            NSSize::new(32.0, 32.0),
        ));
        boxv.addSubview(&spinner);

        parent.addSubview(&view);
        Overlay {
            view,
            icon,
            title,
            detail,
            spinner,
        }
    }

    pub fn show(&self, phase: Phase, title: &str, detail: &str) {
        let (symbol, color) = match phase {
            Phase::Joining => ("qrcode.viewfinder", NSColor::systemGreenColor()),
            Phase::Replacing => ("lock.shield", NSColor::systemOrangeColor()),
            Phase::Connected => ("checkmark.circle.fill", NSColor::systemGreenColor()),
            Phase::Failed => ("xmark.octagon.fill", NSColor::systemRedColor()),
        };
        let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(64.0, unsafe {
            NSFontWeightMedium
        });
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            Some(&NSString::from_str(title)),
        )
        .and_then(|i| i.imageWithSymbolConfiguration(&config));
        self.icon.setImage(image.as_deref());
        self.icon.setContentTintColor(Some(&color));

        self.title.setStringValue(&NSString::from_str(title));
        self.detail.setStringValue(&NSString::from_str(detail));

        let busy = matches!(phase, Phase::Joining | Phase::Replacing);
        self.spinner.setHidden(!busy);
        unsafe {
            if busy {
                self.spinner.startAnimation(None);
            } else {
                self.spinner.stopAnimation(None);
            }
        }
        self.view.setHidden(false);
    }

    pub fn hide(&self) {
        unsafe { self.spinner.stopAnimation(None) };
        self.view.setHidden(true);
    }
}
