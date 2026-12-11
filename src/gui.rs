//! Camera window: live preview, QR detection with Vision, status overlay.
//!
//! Threading: AppKit objects live on the main thread in `APP`. Camera frames
//! arrive on a serial GCD queue; a found payload goes back to the main
//! thread with `DispatchQueue::main().exec_async`. Joins run on a worker
//! thread, because `networksetup` and the admin prompt block.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, ProtocolObject};
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSButton, NSLineBreakMode, NSMenu, NSMenuItem, NSSound, NSTextField,
    NSView, NSWindow, NSWindowStyleMask,
};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureOutput, AVCaptureSession, AVCaptureSessionPresetHigh, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureVideoPreviewLayer,
    AVLayerVideoGravityResizeAspectFill, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, ns_string};
use objc2_quartz_core::CAAutoresizingMask;

use crate::overlay::{Overlay, Phase};
use crate::qr::{self, WifiCreds};
use crate::{Opts, clipboard, decode, wifi};

// ---------------------------------------------------------------------------
// Shared state between the camera queue and the main thread.

/// Frames are decoded only while this is true.
static SCANNING: AtomicBool = AtomicBool::new(false);
static FRAME: AtomicU32 = AtomicU32::new(0);

struct App {
    window: Retained<NSWindow>,
    preview: Retained<NSView>,
    overlay: Overlay,
    status: Retained<NSTextField>,
    _target: Retained<Target>,
    session: Option<Retained<AVCaptureSession>>,
    _frames: Option<(Retained<FrameDelegate>, DispatchRetained<DispatchQueue>)>,
    opts: Opts,
    dev: Result<String, String>,
    busy: bool,
    /// Ignore this payload until the given time (after a failure, or after
    /// a success with --stay).
    cooldown: Option<(String, Instant)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` with the app state. Do not call AppKit modal APIs inside `f`.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("app not initialized")))
}

fn set_status(text: &str) {
    with_app(|a| a.status.setStringValue(&NSString::from_str(text)));
}

fn resume_scanning() {
    set_status("Scanning… hold a Wi-Fi QR code in front of the camera.");
    resume_scanning_keep_status();
}

fn resume_scanning_keep_status() {
    with_app(|a| a.busy = false);
    SCANNING.store(true, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// Objective-C classes.

define_class!(
    /// Receives camera frames on the capture queue.
    #[unsafe(super(NSObject))]
    #[name = "WifiQRFrameDelegate"]
    struct FrameDelegate;

    unsafe impl NSObjectProtocol for FrameDelegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(
            &self,
            _output: &AVCaptureOutput,
            sample_buffer: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            on_frame(sample_buffer);
        }
    }
);

impl FrameDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    /// App delegate and target for buttons and menu items.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WifiQRTarget"]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSApplicationDelegate for Target {
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    impl Target {
        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            paste_clicked();
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

// ---------------------------------------------------------------------------
// Camera.

fn on_frame(sample_buffer: &CMSampleBuffer) {
    if !SCANNING.load(Ordering::Relaxed) {
        return;
    }
    // Vision is fast, but every third frame is enough.
    if !FRAME.fetch_add(1, Ordering::Relaxed).is_multiple_of(3) {
        return;
    }
    let Some(pixel_buffer) = (unsafe { sample_buffer.image_buffer() }) else {
        return;
    };
    let payloads = decode::from_pixel_buffer(&pixel_buffer);
    let Some(payload) = clipboard::first_wifi(payloads.clone()).or(payloads.into_iter().next())
    else {
        return;
    };
    // Only the first detection wins; the main thread turns scanning on again.
    if SCANNING.swap(false, Ordering::SeqCst) {
        DispatchQueue::main().exec_async(move || on_payload(payload));
    }
}

fn request_camera() {
    let media = unsafe { AVMediaTypeVideo }.expect("AVMediaTypeVideo");
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) } {
        AVAuthorizationStatus::Authorized => start_camera(),
        AVAuthorizationStatus::NotDetermined => {
            set_status("Waiting for camera permission…");
            let handler = RcBlock::new(|granted: Bool| {
                let granted = granted.as_bool();
                DispatchQueue::main().exec_async(move || {
                    if granted {
                        start_camera();
                    } else {
                        camera_denied();
                    }
                });
            });
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &handler)
            };
        }
        _ => camera_denied(),
    }
}

fn camera_denied() {
    set_status(
        "No camera access. Allow it in System Settings → Privacy & Security → Camera, \
         or use Paste from Clipboard (⌘V).",
    );
}

fn start_camera() {
    match build_session() {
        // A join can already run (clipboard paste before the camera was
        // ready). Then keep the camera off; the join flow turns it on later.
        Ok(()) if with_app(|a| a.busy) => camera_off(),
        Ok(()) => resume_scanning(),
        Err(e) => set_status(&format!(
            "Camera error: {e}. You can still paste from the clipboard."
        )),
    }
}

fn build_session() -> Result<(), String> {
    let media = unsafe { AVMediaTypeVideo }.ok_or("no video media type")?;
    let device =
        unsafe { AVCaptureDevice::defaultDeviceWithMediaType(media) }.ok_or("no camera found")?;
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }
        .map_err(|e| e.localizedDescription().to_string())?;

    let session = unsafe { AVCaptureSession::new() };
    unsafe {
        session.beginConfiguration();
        if session.canSetSessionPreset(AVCaptureSessionPresetHigh) {
            session.setSessionPreset(AVCaptureSessionPresetHigh);
        }
        if !session.canAddInput(&input) {
            return Err("cannot use the camera as input".into());
        }
        session.addInput(&input);
    }

    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let delegate = FrameDelegate::new();
    let queue = DispatchQueue::new("wifiqr.frames", None);
    unsafe {
        output.setAlwaysDiscardsLateVideoFrames(true);
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
        if !session.canAddOutput(&output) {
            return Err("cannot read camera frames".into());
        }
        session.addOutput(&output);
        session.commitConfiguration();
    }

    let preview_layer = unsafe { AVCaptureVideoPreviewLayer::layerWithSession(&session) };
    if let Some(gravity) = unsafe { AVLayerVideoGravityResizeAspectFill } {
        unsafe { preview_layer.setVideoGravity(gravity) };
    }

    with_app(|a| {
        if let Some(root) = a.preview.layer() {
            preview_layer.setFrame(root.bounds());
            preview_layer.setAutoresizingMask(
                CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
            );
            root.addSublayer(&preview_layer);
        }
        a.session = Some(session.clone());
        a._frames = Some((delegate, queue));
    });

    // startRunning blocks for a moment; that is OK at startup.
    unsafe { session.startRunning() };
    Ok(())
}

// ---------------------------------------------------------------------------
// Join flow (main thread). No dialogs: a detected code is joined at once.
// On detection the camera turns off and the overlay shows the progress.
// The only possible prompt is the macOS admin password dialog when a saved
// network must be replaced.

/// After a failed join, ignore the same code for this long.
const RETRY_AFTER: Duration = Duration::from_secs(10);
/// After the user cancels the admin prompt, ignore the same code for this long.
const CANCEL_WAIT: Duration = Duration::from_secs(60);
/// After a successful join, quit (or scan again with --stay) after this delay.
const SUCCESS_SHOW: Duration = Duration::from_millis(2000);
/// Show a failure this long, then turn the camera on again.
const FAILURE_SHOW: Duration = Duration::from_secs(4);

fn after(delay: Duration, work: impl FnOnce() + Send + 'static) {
    let when = DispatchTime::try_from(delay).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, work);
}

fn sound(name: &str) {
    if let Some(s) = NSSound::soundNamed(&NSString::from_str(name)) {
        s.play();
    }
}

fn overlay(phase: Phase, title: &str, detail: &str) {
    with_app(|a| a.overlay.show(phase, title, detail));
}

/// Stop the camera. The overlay is drawn first, because stopRunning blocks
/// the main thread for a moment.
fn camera_off() {
    SCANNING.store(false, Ordering::SeqCst);
    DispatchQueue::main().exec_async(|| {
        if let Some(s) = with_app(|a| a.session.clone()) {
            unsafe { s.stopRunning() };
        }
    });
}

/// Hide the overlay, turn the camera on again and scan.
fn camera_on(status: Option<String>) {
    with_app(|a| a.overlay.hide());
    match status {
        Some(s) => set_status(&s),
        None => set_status("Scanning… hold a Wi-Fi QR code in front of the camera."),
    }
    DispatchQueue::main().exec_async(|| {
        if let Some(s) = with_app(|a| a.session.clone()) {
            unsafe { s.startRunning() };
        }
        resume_scanning_keep_status();
    });
}

fn paste_clicked() {
    if with_app(|a| a.busy) {
        return;
    }
    match clipboard::read_wifi_payload() {
        Ok(p) => {
            SCANNING.store(false, Ordering::SeqCst);
            with_app(|a| a.cooldown = None); // explicit paste: always try
            on_payload(p);
        }
        Err(e) => set_status(&e),
    }
}

fn on_payload(payload: String) {
    let skip = with_app(|a| {
        a.busy
            || matches!(&a.cooldown,
                Some((p, until)) if *p == payload && Instant::now() < *until)
    });
    if skip {
        if !with_app(|a| a.busy) {
            SCANNING.store(true, Ordering::SeqCst);
        }
        return;
    }

    let creds = match qr::parse(&payload) {
        Ok(c) => c,
        Err(e) => {
            // Not a Wi-Fi code: keep the camera on.
            set_status(&format!("Ignored QR code: {e}."));
            SCANNING.store(true, Ordering::SeqCst);
            return;
        }
    };
    let dev = match with_app(|a| a.dev.clone()) {
        Ok(d) => d,
        Err(e) => {
            set_status(&format!("No Wi-Fi interface: {e}"));
            return;
        }
    };
    with_app(|a| a.busy = true);
    sound("Pop");
    let force_replace = with_app(|a| a.opts.replace) && wifi::is_saved(&dev, &creds.ssid);
    if force_replace {
        show_replacing(&creds);
    } else {
        overlay(
            Phase::Joining,
            "Wi-Fi QR code detected",
            &format!("Joining \u{201c}{}\u{201d}…", creds.ssid),
        );
        set_status(&format!("Joining \"{}\"…", creds.ssid));
    }
    camera_off();
    spawn_join(dev, creds, payload, force_replace);
}

fn show_replacing(creds: &WifiCreds) {
    overlay(
        Phase::Replacing,
        &format!("Replacing saved \u{201c}{}\u{201d}", creds.ssid),
        "The saved network has an old password.\nEnter your administrator password when macOS asks.",
    );
    set_status("Waiting for the administrator password…");
}

fn spawn_join(dev: String, creds: WifiCreds, payload: String, replace: bool) {
    let dry_run = with_app(|a| a.opts.dry_run);
    std::thread::spawn(move || {
        let next = if dry_run {
            std::thread::sleep(Duration::from_secs(2));
            wifi::Next::Done(format!("Dry run: would join \"{}\".", creds.ssid))
        } else if replace {
            wifi::replace_and_join(&dev, &creds)
        } else {
            wifi::describe(&creds, &dev, wifi::join(&dev, &creds), false)
        };
        DispatchQueue::main().exec_async(move || on_join_done(dev, creds, payload, next));
    });
}

fn on_join_done(dev: String, creds: WifiCreds, payload: String, next: wifi::Next) {
    match next {
        wifi::Next::Done(msg) => {
            sound("Glass");
            overlay(Phase::Connected, "Connected", &msg);
            set_status(&msg);
            if with_app(|a| a.opts.stay) {
                with_app(|a| a.cooldown = Some((payload, Instant::now() + RETRY_AFTER)));
                after(SUCCESS_SHOW, move || camera_on(Some(msg)));
            } else {
                after(SUCCESS_SHOW, || {
                    let mtm = MainThreadMarker::new().expect("main thread");
                    NSApplication::sharedApplication(mtm).terminate(None);
                });
            }
        }
        wifi::Next::AskReplace(_) => {
            // Saved with an old password: replace it without asking.
            show_replacing(&creds);
            spawn_join(dev, creds, payload, true);
        }
        wifi::Next::Error(msg) => {
            sound("Basso");
            // The user cancelled the admin prompt: do not ask again soon.
            let wait = if msg.contains("cancelled") {
                CANCEL_WAIT
            } else {
                RETRY_AFTER
            };
            overlay(
                Phase::Failed,
                "Could not join",
                &format!(
                    "{msg}\nThe camera turns on again in {}s.",
                    FAILURE_SHOW.as_secs()
                ),
            );
            set_status(&msg);
            with_app(|a| a.cooldown = Some((payload, Instant::now() + wait)));
            let status = format!(
                "{msg} Same code retried in {}s (⌘V retries now).",
                wait.as_secs()
            );
            after(FAILURE_SHOW, move || camera_on(Some(status)));
        }
    }
}

// ---------------------------------------------------------------------------
// Window and menu.

fn build_menu(app: &NSApplication, target: &Target, mtm: MainThreadMarker) {
    let menubar = NSMenu::new(mtm);

    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::new(mtm);
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("Quit WifiQR"),
            Some(sel!(terminate:)),
            ns_string!("q"),
        )
    };
    app_menu.addItem(&quit);
    app_item.setSubmenu(Some(&app_menu));
    menubar.addItem(&app_item);

    let edit_item = NSMenuItem::new(mtm);
    let edit_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Edit"));
    let paste = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("Paste Wi-Fi QR Code"),
            Some(sel!(paste:)),
            ns_string!("v"),
        )
    };
    unsafe { paste.setTarget(Some(target)) };
    edit_menu.addItem(&paste);
    edit_item.setSubmenu(Some(&edit_menu));
    menubar.addItem(&edit_item);

    app.setMainMenu(Some(&menubar));
}

pub fn run(opts: Opts) {
    let mtm = MainThreadMarker::new().expect("must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    let target = Target::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    build_menu(&app, &target, mtm);

    let (w, h, bar) = (720.0, 600.0, 56.0);
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(ns_string!("WifiQR — show a Wi-Fi QR code to the camera"));
    window.setMinSize(NSSize::new(600.0, 420.0));
    window.center();
    let content = window.contentView().expect("content view");

    let preview = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, bar), NSSize::new(w, h - bar)),
    );
    preview.setWantsLayer(true);
    preview.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    content.addSubview(&preview);
    let overlay = Overlay::new(&preview, mtm);

    let status = NSTextField::labelWithString(ns_string!("Starting camera…"), mtm);
    status.setFrame(NSRect::new(
        NSPoint::new(16.0, 18.0),
        NSSize::new(w - 220.0, 20.0),
    ));
    status.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    status.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    content.addSubview(&status);

    let paste = unsafe {
        NSButton::buttonWithTitle_target_action(
            ns_string!("Paste from Clipboard"),
            Some(&target),
            Some(sel!(paste:)),
            mtm,
        )
    };
    paste.setFrame(NSRect::new(
        NSPoint::new(w - 196.0, 12.0),
        NSSize::new(180.0, 32.0),
    ));
    paste.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
    content.addSubview(&paste);

    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            window: window.clone(),
            preview,
            overlay,
            status,
            _target: target,
            session: None,
            _frames: None,
            opts,
            dev: wifi::wifi_device(),
            busy: false,
            cooldown: None,
        })
    });

    window.makeKeyAndOrderFront(None);
    app.activate();
    request_camera();
    // Development aid: read the clipboard once at start (tests the overlay).
    if std::env::var_os("WIFIQR_AUTOPASTE").is_some() {
        after(Duration::from_secs(2), paste_clicked);
    }
    app.run();

    with_app(|a| {
        SCANNING.store(false, Ordering::SeqCst);
        if let Some(s) = &a.session {
            unsafe { s.stopRunning() };
        }
        let _ = &a.window;
    });
}
