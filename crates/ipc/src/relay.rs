//! Opt-in relay selection shared by the desktop and the current game.
//! No hostname or port is supplied by the settings file.
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

pub const CHAT: &str = "malcolm-prod-chat.wbplay.com";
pub const SWARM: &str = "malcolm-prod-swarm.wbplay.com";
pub const EVENT: &str = "malcolm-prod-event.wbplay.com";

/// A relay must be a public, unicast IPv4 address. A host name, URI or port
/// here would give a setting authority beyond the three fixed services.
pub fn parse_ip(s: &str) -> Option<Ipv4Addr> {
    let ip: Ipv4Addr = s.trim().parse().ok()?;
    let [a, b, c, _] = ip.octets();
    let reserved = a == 0
        || a >= 224
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && (18..=19).contains(&b))
        || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)));
    (!reserved).then_some(ip)
}

/// Operator-supplied at build time. An unconfigured build keeps manual entry.
pub fn preset() -> Option<Ipv4Addr> {
    option_env!("MKX_WB_PRIMARY").and_then(parse_ip)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Server {
    #[default]
    First,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preference {
    pub server: Server,
    pub custom: Option<Ipv4Addr>,
    // Pin the chosen address. A different build must never silently switch a
    // previously enabled preference to a new server at the same list index.
    approved: Option<Ipv4Addr>,
}

impl Preference {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn address(self) -> Option<Ipv4Addr> {
        match self.server {
            Server::First => preset(),
            Server::Custom => self.custom.and_then(|ip| parse_ip(&ip.to_string())),
        }
    }

    pub fn active(self) -> Option<Ipv4Addr> {
        self.approved.filter(|ip| Some(*ip) == self.address())
    }

    pub fn select(mut self, server: Server, custom: Option<Ipv4Addr>) -> Option<Self> {
        let on = self.active().is_some();
        self.server = server;
        if server == Server::Custom {
            self.custom = Some(custom?);
        }
        let addr = self.address()?;
        self.approved = on.then_some(addr);
        Some(self)
    }

    pub fn with_enabled(mut self, on: bool) -> Option<Self> {
        self.approved = if on { Some(self.address()?) } else { None };
        Some(self)
    }
}

/// A bad relay entry cannot invalidate unrelated preferences or opt a user in.
pub fn read_preference<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Preference, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    // A retired preview route must never opt the user into a different server.
    if value.get("server").and_then(|v| v.as_str()) == Some("second") {
        return Ok(Preference {
            custom: value
                .get("custom")
                .and_then(|v| v.as_str())
                .and_then(parse_ip),
            ..Preference::default()
        });
    }
    Ok(serde_json::from_value::<Preference>(value)
        .ok()
        .filter(|p| {
            p.custom
                .is_none_or(|ip| parse_ip(&ip.to_string()).is_some())
        })
        .unwrap_or_default())
}

pub fn selection(json: &[u8]) -> Option<(Server, Ipv4Addr)> {
    #[derive(Deserialize)]
    struct Config {
        version: u32,
        #[serde(default, deserialize_with = "read_preference")]
        relay: Preference,
    }
    if json.len() > 1024 * 1024 {
        return None;
    }
    let c: Config =
        serde_json::from_slice(json.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(json)).ok()?;
    if c.version != 1 {
        return None;
    }
    Some((c.relay.server, c.relay.active()?))
}

pub fn hosts_override(bytes: &[u8]) -> bool {
    let raw = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    raw.split(|b| *b == b'\n').any(|line| {
        let active = line.split(|b| *b == b'#').next().unwrap_or_default();
        let mut words = active
            .split(|c| c.is_ascii_whitespace())
            .filter(|w| !w.is_empty());
        if !words.next().is_some_and(|s| {
            std::str::from_utf8(s).is_ok_and(|s| s.parse::<std::net::IpAddr>().is_ok())
        }) {
            return false;
        }
        words.any(|w| {
            [CHAT, SWARM, EVENT].iter().any(|name| {
                w.strip_suffix(b".")
                    .unwrap_or(w)
                    .eq_ignore_ascii_case(name.as_bytes())
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_by_default_and_remembers_a_manual_ip_after_switching_off() {
        let fresh = Preference::default();
        assert_eq!(fresh.active(), None);
        assert!(fresh.is_default());
        let target = parse_ip("1.1.1.1").unwrap();
        let p = fresh
            .select(Server::Custom, Some(target))
            .unwrap()
            .with_enabled(true)
            .unwrap();
        let saved = p.with_enabled(false).unwrap();
        let json = serde_json::json!({"version":1,"relay":saved}).to_string();
        assert_eq!(selection(json.as_bytes()), None);
        let back: Preference =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(back.custom, Some(target));
        assert_eq!(back.with_enabled(true).unwrap().active(), Some(target));
        if let Some(first) = preset() {
            let other = p.select(Server::First, None).unwrap();
            assert_eq!(other.custom, Some(target));
            assert_eq!(other.active(), Some(first));
        }
    }

    #[test]
    fn removed_preview_address_is_never_used() {
        let text =
            r#"{"version":1,"relay":{"server":"second","approved":"8.8.8.8","custom":"1.0.0.1"}}"#;
        assert_eq!(selection(text.as_bytes()), None);
        #[derive(Deserialize)]
        struct Settings {
            #[serde(deserialize_with = "read_preference")]
            relay: Preference,
        }
        let restored: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(restored.relay.active(), None);
        assert_eq!(restored.relay.custom, parse_ip("1.0.0.1"));
    }

    #[test]
    fn only_a_confirmed_public_address_works() {
        for s in [
            "",
            "localhost",
            "::1",
            "0.1.2.3",
            "10.0.0.1",
            "127.0.0.1",
            "100.64.0.2",
            "172.16.0.1",
            "192.168.3.4",
            "192.0.2.8",
            "198.18.2.3",
            "224.2.3.4",
            "255.255.255.255",
            "169.254.169.254",
            "8.8.8.8:443",
            "https://8.8.8.8",
            "8.8.8.8/",
            "010.0.0.1",
        ] {
            assert!(parse_ip(s).is_none(), "{s}");
        }
        let ip = parse_ip(" 8.8.8.8 ").unwrap();
        let p = Preference::default()
            .select(Server::Custom, Some(ip))
            .unwrap();
        assert_eq!(p.active(), None);
        let on = p.with_enabled(true).unwrap();
        assert_eq!(on.active(), Some(ip));
        assert_eq!(on.with_enabled(false).unwrap(), p);
        assert!(on.select(Server::Custom, None).is_none());
        let approved = serde_json::json!({"version":1,"relay":on}).to_string();
        assert_eq!(selection(approved.as_bytes()), Some((Server::Custom, ip)));
        let switched = on.select(Server::Custom, parse_ip("1.1.1.1")).unwrap();
        assert_eq!(switched.active(), parse_ip("1.1.1.1"));
        for bad in [
            approved.replacen("8.8.8.8", "1.1.1.1", 1),
            approved.replace("8.8.8.8", "127.0.0.1"),
            approved.replace("\"version\":1", "\"version\":2"),
            "{}".into(),
            "bad".into(),
        ] {
            assert_eq!(selection(bad.as_bytes()), None);
        }
    }
    #[test]
    fn entries_must_match_whole_names_and_active_lines() {
        assert!(hosts_override(
            format!("127.0.0.1 a {CHAT} {EVENT} # ok\r\n").as_bytes()
        ));
        assert!(hosts_override(
            format!("::1\t{}.", SWARM.to_uppercase()).as_bytes()
        ));
        assert!(!hosts_override(
            format!("#127.0.0.1 {CHAT}\r\n1.1.1.1 {SWARM}.test #{EVENT}").as_bytes()
        ));
    }
}
