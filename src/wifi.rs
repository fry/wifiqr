//! Wi-Fi operations through `/usr/sbin/networksetup`.
//!
//! `networksetup` can join a network by name without a scan, so it does not
//! need Location Services permission. Listing saved networks also works
//! without Location. Removing a saved network needs admin rights.

use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use crate::qr::{Security, WifiCreds};

const NETWORKSETUP: &str = "/usr/sbin/networksetup";

/// Append a line to ~/Library/Logs/WifiQR.log (and stderr). Never log passwords.
pub fn log(msg: &str) {
    use std::io::Write;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    eprintln!("[wifiqr] {msg}");
    if let Some(home) = std::env::var_os("HOME") {
        let path = std::path::Path::new(&home).join("Library/Logs/WifiQR.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{ts} {msg}");
        }
    }
}

#[derive(Debug, Clone)]
pub enum JoinResult {
    /// networksetup reported success. `ip` is the IPv4 address, if DHCP finished.
    Joined { ip: Option<String> },
    /// The network was not visible.
    NotFound(String),
    /// Association failed. Often a wrong password.
    Failed(String),
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {cmd}: {e}"))?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        Ok(s)
    } else {
        Err(s.trim().to_string())
    }
}

/// Find the BSD name of the Wi-Fi interface (normally `en0`).
pub fn wifi_device() -> Result<String, String> {
    let out = run(NETWORKSETUP, &["-listallhardwareports"])?;
    let mut lines = out.lines();
    while let Some(line) = lines.next() {
        if let Some(port) = line.strip_prefix("Hardware Port: ")
            && (port == "Wi-Fi" || port == "AirPort")
        {
            for l in lines.by_ref() {
                if let Some(dev) = l.strip_prefix("Device: ") {
                    return Ok(dev.trim().to_string());
                }
            }
        }
    }
    Err("no Wi-Fi interface found".into())
}

/// Names of the saved ("preferred") Wi-Fi networks.
pub fn preferred_networks(dev: &str) -> Result<Vec<String>, String> {
    let out = run(NETWORKSETUP, &["-listpreferredwirelessnetworks", dev])?;
    Ok(out
        .lines()
        .skip(1) // "Preferred networks on en0:"
        .filter_map(|l| l.strip_prefix('\t'))
        .map(str::to_string)
        .collect())
}

pub fn is_saved(dev: &str, ssid: &str) -> bool {
    preferred_networks(dev)
        .map(|v| v.iter().any(|n| n == ssid))
        .unwrap_or(false)
}

pub fn current_ip(dev: &str) -> Option<String> {
    run("/usr/sbin/ipconfig", &["getifaddr", dev])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Join the network with the credentials from the QR code.
/// Blocks until networksetup returns and DHCP has had a short time to finish.
pub fn join(dev: &str, creds: &WifiCreds) -> JoinResult {
    if creds.security == Security::Enterprise {
        return JoinResult::Failed("enterprise (802.1X) networks are not supported".into());
    }
    let mut args = vec!["-setairportnetwork", dev, creds.ssid.as_str()];
    if let Some(pw) = creds.password.as_deref() {
        args.push(pw);
    }
    log(&format!(
        "join dev={dev} ssid={:?} security={} hidden={}",
        creds.ssid, creds.security, creds.hidden
    ));
    let out = match run(NETWORKSETUP, &args) {
        Ok(s) | Err(s) => s,
    };
    let msg = out.trim();
    log(&format!("networksetup said: {msg:?}"));
    if msg.starts_with("Could not find network") {
        return JoinResult::NotFound(msg.to_string());
    }
    if !msg.is_empty() {
        return JoinResult::Failed(msg.to_string());
    }
    // Wait up to ~10 s for DHCP.
    let mut ip = None;
    for _ in 0..20 {
        ip = current_ip(dev);
        if ip.is_some() {
            break;
        }
        sleep(Duration::from_millis(500));
    }
    log(&format!("joined, ip={ip:?}"));
    JoinResult::Joined { ip }
}

/// Remove the saved network and its System keychain password.
/// Shows the macOS admin password dialog (one prompt for both steps).
pub fn forget_with_admin(dev: &str, ssid: &str) -> Result<(), String> {
    // SSID and device go in through argv and `quoted form of`, so no
    // shell or AppleScript injection is possible.
    log(&format!("forget dev={dev} ssid={ssid:?}"));
    let script = r#"on run argv
    set dev to item 1 of argv
    set ssid to item 2 of argv
    do shell script "/usr/sbin/networksetup -removepreferredwirelessnetwork " & quoted form of dev & " " & quoted form of ssid & "; /usr/bin/security delete-generic-password -D 'AirPort network password' -a " & quoted form of ssid & " /Library/Keychains/System.keychain >/dev/null 2>&1; true" with prompt "WifiQR wants to replace the saved Wi-Fi network \"" & ssid & "\"." with administrator privileges
end run"#;
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", script, dev, ssid])
        .output()
        .map_err(|e| format!("cannot run osascript: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("-128") {
            return Err("cancelled by user".into());
        }
        return Err(err.trim().to_string());
    }
    let msg = String::from_utf8_lossy(&out.stdout);
    if msg.contains("Error") {
        return Err(msg.trim().to_string());
    }
    Ok(())
}

/// What the caller must do after a join attempt.
pub enum Next {
    Done(String),
    /// The join failed and the network is saved. Ask the user if the saved
    /// entry may be replaced (admin prompt), then call [`replace_and_join`].
    AskReplace(String),
    Error(String),
}

pub fn describe(creds: &WifiCreds, dev: &str, r: JoinResult, replaced: bool) -> Next {
    match r {
        JoinResult::Joined { ip } => Next::Done(match ip {
            Some(ip) => format!("Joined \"{}\" (IP {ip}).", creds.ssid),
            None => format!("Joined \"{}\" (no IP address yet).", creds.ssid),
        }),
        JoinResult::NotFound(m) => {
            Next::Error(format!("Network \"{}\" is not in range. ({m})", creds.ssid))
        }
        JoinResult::Failed(m) if !replaced && is_saved(dev, &creds.ssid) => {
            Next::AskReplace(format!(
                "Could not join \"{}\". The network is saved on this Mac, \
                 maybe with an old password.\n\n{m}",
                creds.ssid
            ))
        }
        JoinResult::Failed(m) => Next::Error(format!("Could not join \"{}\": {m}", creds.ssid)),
    }
}

/// Remove the saved network (admin prompt) and join again with the new password.
pub fn replace_and_join(dev: &str, creds: &WifiCreds) -> Next {
    let r = forget_with_admin(dev, &creds.ssid);
    log(&format!("forget result: {r:?}"));
    if let Err(e) = r {
        return Next::Error(format!("Could not remove the saved network: {e}"));
    }
    describe(creds, dev, join(dev, creds), true)
}
