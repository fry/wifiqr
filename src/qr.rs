//! Parser for the `WIFI:` QR payload format (ZXing / Android / iOS style).
//!
//! Format: `WIFI:T:<auth>;S:<ssid>;P:<password>;H:<true|false>;;`
//! Fields can come in any order. The characters `\ ; , : "` are escaped with
//! a backslash. Some generators put the SSID or password in double quotes.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Open,
    Wep,
    /// WPA / WPA2 / WPA3 personal (pre-shared key).
    Wpa,
    /// WPA2/WPA3 enterprise (802.1X). Not supported for join.
    Enterprise,
}

impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Security::Open => "Open",
            Security::Wep => "WEP",
            Security::Wpa => "WPA/WPA2/WPA3",
            Security::Enterprise => "Enterprise (802.1X)",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiCreds {
    pub ssid: String,
    pub security: Security,
    pub password: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    NotWifi,
    MissingSsid,
    MissingPassword,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParseError::NotWifi => "not a Wi-Fi QR code (payload does not start with WIFI:)",
            ParseError::MissingSsid => "Wi-Fi QR code has no network name (S:)",
            ParseError::MissingPassword => "Wi-Fi QR code needs a password but has none (P:)",
        })
    }
}

impl std::error::Error for ParseError {}

/// Returns true if the payload looks like a Wi-Fi QR code.
pub fn is_wifi_payload(s: &str) -> bool {
    s.trim_start()
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("WIFI:"))
}

pub fn parse(payload: &str) -> Result<WifiCreds, ParseError> {
    let payload = payload.trim();
    if !is_wifi_payload(payload) {
        return Err(ParseError::NotWifi);
    }
    let body = &payload[5..];

    let mut auth: Option<String> = None;
    let mut ssid: Option<String> = None;
    let mut password: Option<String> = None;
    let mut hidden = false;
    let mut has_eap = false;

    for (key, value) in fields(body) {
        match key.to_ascii_uppercase().as_str() {
            "T" => auth = Some(value),
            "S" => ssid = Some(unquote(value)),
            "P" => password = Some(unquote(value)),
            "H" => hidden = value.eq_ignore_ascii_case("true") || value == "1",
            "E" | "A" | "I" | "PH2" => has_eap = true,
            _ => {} // R: (transition disable) and unknown keys are ignored.
        }
    }

    let ssid = ssid
        .filter(|s| !s.is_empty())
        .ok_or(ParseError::MissingSsid)?;
    let password = password.filter(|p| !p.is_empty());

    let auth_up = auth.as_deref().unwrap_or("").to_ascii_uppercase();
    let security = match auth_up.as_str() {
        "" | "NOPASS" | "NONE" | "OPEN" => {
            // Some generators omit T: but give a password. Assume WPA then.
            if password.is_some() {
                Security::Wpa
            } else {
                Security::Open
            }
        }
        "WEP" => Security::Wep,
        "WPA2-EAP" | "WPA3-EAP" | "EAP" => Security::Enterprise,
        _ if has_eap => Security::Enterprise,
        // WPA, WPA2, WPA3, SAE, WPA2/WPA3, etc.
        _ => Security::Wpa,
    };

    if matches!(security, Security::Wep | Security::Wpa) && password.is_none() {
        return Err(ParseError::MissingPassword);
    }
    let password = if security == Security::Open {
        None
    } else {
        password
    };

    Ok(WifiCreds {
        ssid,
        security,
        password,
        hidden,
    })
}

/// Split `K:V;K:V;;` into key/value pairs, handling backslash escapes.
fn fields(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = body.chars().peekable();
    loop {
        // Read the key up to ':'.
        let mut key = String::new();
        loop {
            match chars.next() {
                None => return out,
                Some(':') => break,
                Some(';') if key.is_empty() => continue, // empty field / terminator
                Some(c) => key.push(c),
            }
        }
        // Read the value up to an unescaped ';'.
        let mut value = String::new();
        loop {
            match chars.next() {
                None => break,
                Some('\\') => {
                    if let Some(c) = chars.next() {
                        value.push(c);
                    }
                }
                Some(';') => break,
                Some(c) => value.push(c),
            }
        }
        out.push((key.trim().to_string(), value));
    }
}

fn unquote(v: String) -> String {
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].to_string()
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_wpa() {
        let c = parse("WIFI:T:WPA;S:MyNet;P:secret123;;").unwrap();
        assert_eq!(c.ssid, "MyNet");
        assert_eq!(c.security, Security::Wpa);
        assert_eq!(c.password.as_deref(), Some("secret123"));
        assert!(!c.hidden);
    }

    #[test]
    fn any_order_and_hidden() {
        let c = parse("WIFI:S:Cafe 5G;H:true;P:pw;T:SAE;;").unwrap();
        assert_eq!(c.ssid, "Cafe 5G");
        assert!(c.hidden);
        assert_eq!(c.security, Security::Wpa);
    }

    #[test]
    fn escapes() {
        let c = parse(r#"WIFI:T:WPA;S:a\;b\:c\\d;P:p\,q\"r\;;;"#).unwrap();
        assert_eq!(c.ssid, r"a;b:c\d");
        assert_eq!(c.password.as_deref(), Some(r#"p,q"r;"#));
    }

    #[test]
    fn quoted_values() {
        let c = parse(r#"WIFI:T:WPA;S:"Home";P:"pass word";;"#).unwrap();
        assert_eq!(c.ssid, "Home");
        assert_eq!(c.password.as_deref(), Some("pass word"));
    }

    #[test]
    fn open_network() {
        let c = parse("WIFI:T:nopass;S:Guest;P:;;").unwrap();
        assert_eq!(c.security, Security::Open);
        assert_eq!(c.password, None);
        let c = parse("WIFI:S:Guest;;").unwrap();
        assert_eq!(c.security, Security::Open);
    }

    #[test]
    fn missing_type_with_password_is_wpa() {
        let c = parse("WIFI:S:X;P:abc;;").unwrap();
        assert_eq!(c.security, Security::Wpa);
    }

    #[test]
    fn lowercase_prefix_and_whitespace() {
        let c = parse("  wifi:t:wep;s:Old;p:12345;;\n").unwrap();
        assert_eq!(c.security, Security::Wep);
        assert_eq!(c.ssid, "Old");
    }

    #[test]
    fn unicode_ssid() {
        let c = parse("WIFI:T:WPA;S:路易莎咖啡;P:密碼1234;;").unwrap();
        assert_eq!(c.ssid, "路易莎咖啡");
        assert_eq!(c.password.as_deref(), Some("密碼1234"));
    }

    #[test]
    fn enterprise() {
        let c = parse("WIFI:T:WPA2-EAP;S:Corp;E:PEAP;I:user;P:pw;;").unwrap();
        assert_eq!(c.security, Security::Enterprise);
    }

    #[test]
    fn errors() {
        assert_eq!(parse("https://example.com"), Err(ParseError::NotWifi));
        assert_eq!(parse("WIFI:T:WPA;P:x;;"), Err(ParseError::MissingSsid));
        assert_eq!(parse("WIFI:T:WPA;S:x;;"), Err(ParseError::MissingPassword));
    }

    #[test]
    fn no_trailing_terminator() {
        let c = parse("WIFI:T:WPA;S:Net;P:pw").unwrap();
        assert_eq!(c.password.as_deref(), Some("pw"));
    }
}
