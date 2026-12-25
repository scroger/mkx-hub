//! Release URLs are always constructed locally. Permit only one hop to
//! GitHub's HTTPS release asset storage, without credentials or alternate ports.
pub(super) fn redirect(url: &str) -> Option<(&str, &str)> {
    if !url
        .bytes()
        .all(|b| b.is_ascii_graphic() && b != b'\\' && b != b'#')
    {
        return None;
    }
    let tail = url.strip_prefix("https://")?;
    let (host, path) = tail.split_at(tail.find('/')?);
    matches!(
        host,
        "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
    )
    .then_some((host, path))
}

pub(super) fn remaining(range: &str, offset: u64) -> Option<u64> {
    let (span, total) = range.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    let total = total.parse::<u64>().ok()?;
    (first.parse::<u64>().ok()? == offset
        && last.parse::<u64>().ok()?.checked_add(1)? == total
        && offset < total)
        .then(|| total - offset)
}

#[cfg(windows)]
pub fn download(
    root: &std::path::Path,
    version: &str,
    allowed: impl Fn() -> bool,
) -> std::io::Result<super::Prepared> {
    super::prepare(root, version, |name, start, out| {
        if !allowed() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        super::http::asset(version, name, start, out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_asset_host_only() {
        let host = "release-assets.githubusercontent.com";
        assert_eq!(
            redirect(&format!("https://{host}/a?b=c")),
            Some((host, "/a?b=c"))
        );
        for bad in [
            "http://release-assets.githubusercontent.com/a",
            "https://release-assets.githubusercontent.com.evil/a",
            "https://user@release-assets.githubusercontent.com/a",
            "https://objects.githubusercontent.com:444/a",
            "https://objects.githubusercontent.com/a\r\nX",
        ] {
            assert!(redirect(bad).is_none());
        }
    }
    #[test]
    fn resume_requires_exact_tail() {
        assert_eq!(remaining("bytes 100-199/200", 100), Some(100));
        for bad in [
            "bytes 0-199/200",
            "bytes 100-198/200",
            "bytes 100-199/*",
            "bytes 100-99/100",
            "bytes 100-18446744073709551615/200",
        ] {
            assert!(remaining(bad, 100).is_none());
        }
    }
}
