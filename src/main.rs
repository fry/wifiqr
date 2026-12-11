mod clipboard;
mod decode;
mod gui;
mod overlay;
mod qr;
mod wifi;

use std::process::ExitCode;

const USAGE: &str = "\
wifiqr - scan a Wi-Fi QR code and join the network

USAGE:
    wifiqr [OPTIONS]                  Open the camera window (default)
    wifiqr --clipboard [OPTIONS]      Read the QR code from the clipboard
    wifiqr --file <IMAGE> [OPTIONS]   Read the QR code from an image file
    wifiqr --payload <TEXT> [OPTIONS] Use a WIFI:... payload directly

Joins at once, without questions. If the network is saved with an old
password, WifiQR replaces the saved entry (macOS asks for an admin password).

OPTIONS:
    -n, --dry-run    Show the network, but do not join (also in the window)
        --replace    Always remove the saved network first (admin prompt)
        --stay       Camera window: keep scanning after a successful join
    -h, --help       Show this help
";

#[derive(Default)]
pub struct Opts {
    pub stay: bool,
    pub dry_run: bool,
    pub replace: bool,
}

enum Source {
    Camera,
    Clipboard,
    File(String),
    Payload(String),
}

fn main() -> ExitCode {
    let mut opts = Opts::default();
    let mut source = Source::Camera;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--stay" => opts.stay = true,
            "-n" | "--dry-run" => opts.dry_run = true,
            "--replace" => opts.replace = true,
            "--camera" => source = Source::Camera,
            "-c" | "--clipboard" => source = Source::Clipboard,
            "-f" | "--file" => match args.next() {
                Some(p) => source = Source::File(p),
                None => return usage_error("--file needs a path"),
            },
            "-p" | "--payload" => match args.next() {
                Some(p) => source = Source::Payload(p),
                None => return usage_error("--payload needs a value"),
            },
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            // macOS adds this when an app starts from Finder on old systems.
            a if a.starts_with("-psn_") => {}
            other => return usage_error(&format!("unknown argument: {other}")),
        }
    }

    let payload = match source {
        Source::Camera => {
            gui::run(opts);
            return ExitCode::SUCCESS;
        }
        Source::Clipboard => clipboard::read_wifi_payload(),
        Source::File(p) => decode::from_file(&p).and_then(|v| {
            clipboard::first_wifi(v).ok_or_else(|| format!("{p}: no Wi-Fi QR code found"))
        }),
        Source::Payload(p) => Ok(p),
    };
    match payload.and_then(|p| cli_flow(&p, &opts)) {
        Ok(msg) => {
            println!("{msg}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\n{USAGE}");
    ExitCode::from(2)
}

pub fn mask(pw: Option<&str>) -> String {
    match pw {
        None => "(none)".into(),
        Some(p) => format!(
            "{} ({} chars)",
            "•".repeat(p.chars().count().min(12)),
            p.chars().count()
        ),
    }
}

fn cli_flow(payload: &str, opts: &Opts) -> Result<String, String> {
    let creds = qr::parse(payload).map_err(|e| e.to_string())?;
    let dev = wifi::wifi_device()?;
    let saved = wifi::is_saved(&dev, &creds.ssid);

    println!(
        "Network:   {}{}",
        creds.ssid,
        if creds.hidden { " (hidden)" } else { "" }
    );
    println!("Security:  {}", creds.security);
    println!("Password:  {}", mask(creds.password.as_deref()));
    println!("Saved:     {}", if saved { "yes" } else { "no" });
    println!("Interface: {dev}");

    if opts.dry_run {
        return Ok("Dry run: not joining.".into());
    }

    let next = if opts.replace && saved {
        println!("Replacing the saved network (admin prompt)...");
        wifi::replace_and_join(&dev, &creds)
    } else {
        println!("Joining...");
        wifi::describe(&creds, &dev, wifi::join(&dev, &creds), false)
    };
    match next {
        wifi::Next::Done(m) => Ok(m),
        wifi::Next::Error(e) => Err(e),
        wifi::Next::AskReplace(_) => {
            println!("Join failed; the saved entry may have an old password.");
            println!("Replacing the saved network (admin prompt)...");
            match wifi::replace_and_join(&dev, &creds) {
                wifi::Next::Done(m) => Ok(m),
                wifi::Next::Error(e) | wifi::Next::AskReplace(e) => Err(e),
            }
        }
    }
}
