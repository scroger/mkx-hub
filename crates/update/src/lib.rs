//! Version selection and authenticated update preparation.
/// File name inside the release directory and the update package.
pub const EXECUTABLE: &str = "MKX-Hub.exe";
mod replace;
pub use replace::{Pending, ResultState, cleanup_previous};
mod package;
#[cfg(any(windows, test))]
mod transfer;
pub use package::{Prepared, discard, pending, prepare, queued, reusable};
#[cfg(windows)]
pub use transfer::download;
mod check;
pub use check::{Mode, Outcome, Preferences, release_url};
#[cfg(windows)]
mod http;
#[cfg(windows)]
pub use check::check;
use semver::Version;
use serde::Deserialize;

/// Only consume version metadata. No URLs or filenames from an API response.
#[derive(Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub draft: bool,
    pub prerelease: bool,
}

#[derive(Default, Debug)]
pub struct Policy {
    pub beta: bool,
    pub skipped: Option<Version>,
    pub rolled_back: Option<Version>,
}

impl Policy {
    /// Pick the highest eligible release independently of API order.
    /// Apply exclusions after selection to avoid offering an older release
    /// immediately after a skip or rollback.
    pub fn latest(&self, installed: &Version, releases: &[Release]) -> Option<Version> {
        let candidate = releases
            .iter()
            .filter_map(|release| {
                if release.draft || (!self.beta && release.prerelease) {
                    return None;
                }
                let raw = release.tag_name.strip_prefix('v')?;
                let version = Version::parse(raw).ok()?;
                if !self.beta && !version.pre.is_empty() {
                    return None;
                }
                version.cmp_precedence(installed).is_gt().then_some(version)
            })
            .max_by(|a, b| a.cmp_precedence(b).then_with(|| a.cmp(b)))?;
        let excluded = [&self.skipped, &self.rolled_back]
            .into_iter()
            .flatten()
            .any(|v| candidate.cmp_precedence(v).is_eq());
        (!excluded).then_some(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn version(s: &str) -> Version {
        Version::parse(s).unwrap()
    }
    fn release(s: &str) -> Release {
        Release {
            tag_name: s.into(),
            draft: false,
            prerelease: false,
        }
    }

    #[test]
    fn stable_requires_both_flags_and_tag_to_be_stable() {
        let mut releases = vec![
            release("v1.10.0"),
            release("v1.9.9"),
            release("v2.0.0-beta.9"),
            release("v2.0.0-beta.10"),
            Release {
                draft: true,
                ..release("v5.0.0")
            },
            Release {
                prerelease: true,
                ..release("v1.11.0")
            },
        ];
        for _ in 0..2 {
            let current = version("1.0.0");
            assert_eq!(
                Policy::default().latest(&current, &releases),
                Some(version("1.10.0"))
            );
            assert_eq!(
                Policy {
                    beta: true,
                    ..Policy::default()
                }
                .latest(&current, &releases),
                Some(version("2.0.0-beta.10"))
            );
            releases.reverse();
        }
        assert_eq!(
            Policy::default().latest(&version("1.10.0-rc.2"), &releases),
            Some(version("1.10.0"))
        );
    }

    #[test]
    fn no_downgrades_rebuilds_or_malformed_tags() {
        for tag in [
            "v0.9.9",
            "v1.0.0+build.2",
            "v1.0.0",
            "1.2.3",
            "v02.0.0",
            "v1.1",
            "v2.0.0/../x",
            "v2.0.0\n",
            "v2.0.0-01",
        ] {
            assert!(
                Policy::default()
                    .latest(&version("1.0.0+build.1"), &[release(tag)])
                    .is_none()
            );
        }
    }

    #[test]
    fn skip_and_rollback_survive_build_metadata_but_allow_next_version() {
        let policy = Policy {
            beta: false,
            skipped: Some(version("1.2.0")),
            rolled_back: Some(version("1.3.0+bad")),
        };
        let current = version("1.0.0");
        let mut releases = vec![release("v1.1.0"), release("v1.2.0+other")];
        assert_eq!(policy.latest(&current, &releases), None);
        releases.push(release("v1.3.0"));
        assert_eq!(policy.latest(&current, &releases), None);
        releases.push(release("v1.3.1"));
        assert_eq!(policy.latest(&current, &releases), Some(version("1.3.1")));
    }

    #[test]
    fn incomplete_metadata_is_not_stable_by_default() {
        for json in [
            r#"{"tag_name":"v9.0.0","draft":false}"#,
            r#"{"tag_name":"v9.0.0","prerelease":false}"#,
        ] {
            assert!(serde_json::from_str::<Release>(json).is_err());
        }
    }
}
