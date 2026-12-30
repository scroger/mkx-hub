use crate::{Policy, Release};
use semver::Version;
use serde::{Deserialize, Serialize};

const TAG: &str = "https://github.com/scroger/mkx-hub/releases/tag/v";

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Auto,
    Notify,
    Off,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub confirmed: bool,
    pub mode: Mode,
    pub beta: bool,
    pub checked: u64,
    pub outcome: Outcome,
    /// Last metadata request failed but a verified package is still ready.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed_recheck: bool,
    pub skipped: Option<String>,
    pub rolled_back: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    #[default]
    Never,
    Failed,
    Current,
    Available(String),
    Skipped,
}

impl Preferences {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn record_check(&mut self, now: u64, result: Outcome, ready: bool) {
        self.checked = now;
        self.failed_recheck =
            ready && result == Outcome::Failed && matches!(self.outcome, Outcome::Available(_));
        if !self.failed_recheck {
            self.outcome = result;
        }
    }

    /// The first check on launch, a changed channel and an explicit request
    /// bypass the daily timer, never the user's update preferences.
    pub fn due(&self, now: u64, immediate: bool) -> bool {
        self.confirmed
            && self.mode != Mode::Off
            && (immediate || self.checked == 0 || now.saturating_sub(self.checked) >= 86400)
    }

    /// Reapply the same version policy to saved results after a restart,
    /// manual install, rollback or channel change.
    pub fn available_version(&self) -> Option<&str> {
        if !self.confirmed || self.mode == Mode::Off {
            return None;
        }
        let Outcome::Available(version) = &self.outcome else {
            return None;
        };
        release_url(version)?;
        let installed = Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
        self.policy().latest(
            &installed,
            &[Release {
                tag_name: format!("v{version}"),
                draft: false,
                prerelease: false,
            }],
        )?;
        Some(version)
    }

    fn policy(&self) -> Policy {
        Policy {
            beta: self.beta,
            skipped: self.skipped.as_deref().and_then(|v| Version::parse(v).ok()),
            rolled_back: self
                .rolled_back
                .as_deref()
                .and_then(|v| Version::parse(v).ok()),
        }
    }
}

pub fn release_url(version: &str) -> Option<String> {
    (version.len() <= 96 && Version::parse(version).is_ok()).then(|| format!("{TAG}{version}"))
}

#[cfg(windows)]
pub fn check(
    prefs: &Preferences,
    immediate: bool,
    now: u64,
    allowed: impl Fn() -> bool,
) -> Outcome {
    query(prefs, immediate, now, allowed, super::http::get)
}

#[cfg(any(test, windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Endpoint {
    Stable,
    List,
    Redirect,
}

#[cfg(any(test, windows))]
pub(super) enum Metadata {
    Data(Vec<u8>),
    StableNotFound,
}

#[cfg(any(test, windows))]
fn query(
    prefs: &Preferences,
    immediate: bool,
    now: u64,
    allowed: impl Fn() -> bool,
    mut get: impl FnMut(Endpoint) -> Option<Metadata>,
) -> Outcome {
    if !prefs.due(now, immediate) || !allowed() {
        return Outcome::Never;
    }
    let list = |response| match response {
        Some(Metadata::Data(b)) => serde_json::from_slice::<Vec<Release>>(&b).ok(),
        _ => None,
    };
    let releases = if prefs.beta {
        list(get(Endpoint::List))
    } else {
        match get(Endpoint::Stable) {
            Some(Metadata::Data(b)) => serde_json::from_slice::<Release>(&b).ok().map(|r| vec![r]),
            // A public repo with only prereleases has no /latest yet. Confirm
            // that the release list is readable, then apply the original policy.
            Some(Metadata::StableNotFound) => {
                if !allowed() {
                    return Outcome::Failed;
                }
                list(get(Endpoint::List))
            }
            None => None,
        }
    };
    let releases = match releases {
        Some(entries) => entries,
        None if !prefs.beta && allowed() => {
            let Some(Metadata::Data(data)) = get(Endpoint::Redirect) else {
                return Outcome::Failed;
            };
            let Some(v) = std::str::from_utf8(&data)
                .ok()
                .and_then(|s| s.strip_prefix(TAG))
            else {
                return Outcome::Failed;
            };
            if release_url(v).is_none() {
                return Outcome::Failed;
            }
            vec![Release {
                tag_name: format!("v{v}"),
                draft: false,
                prerelease: false,
            }]
        }
        None => return Outcome::Failed,
    };
    if !releases.is_empty()
        && releases
            .iter()
            .all(|r| r.tag_name.strip_prefix('v').and_then(release_url).is_none())
    {
        return Outcome::Failed;
    }
    let installed = Version::parse(env!("CARGO_PKG_VERSION")).expect("workspace version");
    let policy = prefs.policy();
    match policy.latest(&installed, &releases) {
        Some(v) if release_url(&v.to_string()).is_some() => Outcome::Available(v.to_string()),
        Some(_) => Outcome::Failed,
        None if (Policy {
            beta: prefs.beta,
            ..Default::default()
        })
        .latest(&installed, &releases)
        .is_some() =>
        {
            Outcome::Skipped
        }
        None => Outcome::Current,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immediate_checks_ignore_only_the_daily_interval() {
        let p = Preferences {
            confirmed: true,
            checked: 100,
            ..Default::default()
        };
        let mut calls = 0;
        for (immediate, expected) in [(true, 1), (false, 1), (true, 2)] {
            let _ = query(
                &p,
                immediate,
                101,
                || true,
                |_| {
                    calls += 1;
                    Some(Metadata::Data(
                        br#"{"tag_name":"v99.1.0","draft":false,"prerelease":false}"#.to_vec(),
                    ))
                },
            );
            assert_eq!(calls, expected);
        }
        assert!(p.due(86500, false));
    }
    #[test]
    fn stale_or_unapproved_versions_are_not_announced() {
        let mut p = Preferences {
            confirmed: true,
            mode: Mode::Notify,
            ..Default::default()
        };
        for v in [
            env!("CARGO_PKG_VERSION"),
            "1.0.0-beta.1",
            "invalid",
            "99.1.0-rc.2",
        ] {
            p.outcome = Outcome::Available(v.into());
            assert_eq!(p.available_version(), None);
        }
        p.beta = true;
        assert_eq!(p.available_version(), Some("99.1.0-rc.2"));
        p.skipped = Some("99.1.0-rc.2".into());
        assert_eq!(p.available_version(), None);
        p.rolled_back = p.skipped.take();
        assert_eq!(p.available_version(), None);
        p.rolled_back = None;
        p.mode = Mode::Off;
        assert_eq!(p.available_version(), None);
    }

    #[test]
    fn offline_recheck_keeps_only_a_ready_release_and_records_failure() {
        let mut p: Preferences =
            serde_json::from_str(r#"{"confirmed":true,"outcome":{"available":"99.0.0"}}"#).unwrap();
        let available = p.outcome.clone();
        let offline = query(&p, true, 50, || true, |_| None);
        assert_eq!(offline, Outcome::Failed);
        p.record_check(50, offline.clone(), true);
        let json = serde_json::to_string(&p).unwrap();
        let mut p: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(p.outcome, available);
        assert!(p.failed_recheck);
        assert!(!p.due(51, false));
        assert!(p.due(51, true));
        p.record_check(52, available, true);
        assert!(!p.failed_recheck);
        p.record_check(53, offline, false);
        assert_eq!(p.outcome, Outcome::Failed);
        assert!(!p.failed_recheck);
        assert!(
            !serde_json::to_string(&p)
                .unwrap()
                .contains("failed_recheck")
        );
    }

    #[test]
    fn disabled_busy_unconfirmed_and_recent_never_call_transport() {
        let mut p = Preferences::default();
        for manual in [true, false] {
            assert_eq!(
                query(&p, manual, 100, || true, |_| panic!()),
                Outcome::Never
            );
        }
        p.confirmed = true;
        p.mode = Mode::Off;
        assert_eq!(query(&p, true, 100, || true, |_| panic!()), Outcome::Never);
        p.mode = Mode::Notify;
        assert_eq!(query(&p, true, 100, || false, |_| panic!()), Outcome::Never);
        p.checked = 100;
        assert!(!p.due(99, false));
        assert!(p.due(86500, false));
        assert!(p.due(101, true));
        assert_eq!(
            query(&p, false, 86499, || true, |_| panic!()),
            Outcome::Never
        );
    }
    #[test]
    fn stable_reads_only_the_tag_and_cancels_fallback_if_game_starts() {
        let p = Preferences {
            confirmed: true,
            ..Default::default()
        };
        let latest = query(
            &p,
            false,
            50,
            || true,
            |e| {
                assert_eq!(e, Endpoint::Stable);
                Some(Metadata::Data(br#"{"tag_name":"v99.0.0","draft":false,"prerelease":false,"html_url":"https://example.org"}"#.to_vec()))
            },
        );
        assert_eq!(latest, Outcome::Available("99.0.0".into()));
        assert_eq!(release_url("99.0.0"), Some(format!("{TAG}99.0.0")));
        let idle = std::cell::Cell::new(true);
        assert_eq!(
            query(
                &p,
                false,
                50,
                || idle.replace(false),
                |e| {
                    assert_eq!(e, Endpoint::Stable);
                    None
                }
            ),
            Outcome::Failed
        );
    }

    #[test]
    fn no_stable_release_yet_keeps_the_selected_channel() {
        let p = Preferences {
            confirmed: true,
            ..Default::default()
        };
        let beta = r#"{"draft":false,"prerelease":true,"tag_name":"v99.1.0-beta.2"}"#;
        let stable = r#"{"draft":false,"prerelease":false,"tag_name":"v99.0.0"}"#;
        for (body, expected) in [
            ("[]".to_string(), Outcome::Current),
            (format!("[{beta}]"), Outcome::Current),
            (
                format!("[{beta},{stable}]"),
                Outcome::Available("99.0.0".into()),
            ),
        ] {
            let mut calls = vec![];
            let result = query(
                &p,
                true,
                50,
                || true,
                |endpoint| {
                    calls.push(endpoint);
                    Some(match endpoint {
                        Endpoint::Stable => Metadata::StableNotFound,
                        Endpoint::List => Metadata::Data(body.as_bytes().to_vec()),
                        Endpoint::Redirect => panic!("list already available"),
                    })
                },
            );
            assert_eq!(calls, [Endpoint::Stable, Endpoint::List]);
            assert_eq!(result, expected);
        }
        assert_eq!(
            query(
                &p,
                true,
                50,
                || true,
                |e| (e == Endpoint::Stable).then_some(Metadata::StableNotFound)
            ),
            Outcome::Failed
        );
        let idle = std::cell::Cell::new(true);
        assert_eq!(
            query(
                &p,
                true,
                50,
                || idle.replace(false),
                |e| {
                    assert_eq!(e, Endpoint::Stable);
                    Some(Metadata::StableNotFound)
                }
            ),
            Outcome::Failed
        );
    }

    #[test]
    fn fallback_accepts_only_our_stable_tags() {
        let p = Preferences {
            confirmed: true,
            ..Default::default()
        };
        for (link, want) in [
            (format!("{TAG}99.0.0"), Outcome::Available("99.0.0".into())),
            (format!("{TAG}99.0.0-beta.2"), Outcome::Current),
            (format!("{TAG}99.0.0?x"), Outcome::Failed),
            ("https://example.org/v99.0.0".into(), Outcome::Failed),
        ] {
            let mut calls = vec![];
            assert_eq!(
                query(
                    &p,
                    false,
                    1,
                    || true,
                    |endpoint| {
                        calls.push(endpoint);
                        (endpoint == Endpoint::Redirect)
                            .then(|| Metadata::Data(link.clone().into_bytes()))
                    }
                ),
                want
            );
            assert_eq!(calls, [Endpoint::Stable, Endpoint::Redirect]);
        }
    }
    #[test]
    fn beta_query_preserves_skips_and_failure() {
        let mut p = Preferences {
            confirmed: true,
            beta: true,
            ..Default::default()
        };
        let get = |e| {
            assert_eq!(e, Endpoint::List);
            Some(Metadata::Data(
                br#"[{"draft":false,"prerelease":true,"tag_name":"v99.1.0-beta.2"}]"#.to_vec(),
            ))
        };
        assert_eq!(
            query(&p, false, 1, || true, get),
            Outcome::Available("99.1.0-beta.2".into())
        );
        p.skipped = Some("99.1.0-beta.2".into());
        assert_eq!(query(&p, false, 1, || true, get), Outcome::Skipped);
        assert_eq!(query(&p, true, 1, || true, |_| None), Outcome::Failed);
    }
}
