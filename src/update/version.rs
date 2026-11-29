//! Release versions as `major.minor.patch` numbers.

/// "v1.2.3" or "1.2.3" as numbers; None for anything else, such as pre-release tags.
pub fn parse(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| part.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether `tag` is a later version than `current`.
pub fn is_newer(tag: &str, current: &str) -> bool {
    matches!((parse(tag), parse(current)), (Some(tag), Some(current)) if tag > current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_text() {
        assert_eq!(parse("v0.10.2"), Some((0, 10, 2)));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(!is_newer("v0.1.2", "0.1.2"), "same version");
        assert!(!is_newer("v0.1.1", "0.1.2"), "older");
        assert!(
            !is_newer("v1.0.0-beta", "0.1.2"),
            "pre-releases are skipped"
        );
        assert!(!is_newer("latest", "0.1.2"));
    }
}
