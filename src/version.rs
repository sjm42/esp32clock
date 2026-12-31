//! Firmware version comparison for OTA updates.

/// Whether an update from version `current` to `candidate` is not a downgrade.
pub fn update_allowed(current: &str, candidate: &str) -> bool {
    parse(current)
        .zip(parse(candidate))
        .is_some_and(|(old, new)| new >= old)
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let mut fields = version.split('.').map(|field| field.parse().ok());
    let parsed = [fields.next()??, fields.next()??, fields.next()??];
    fields.next().is_none().then_some(parsed)
}

#[cfg(test)]
mod tests {
    use super::update_allowed;

    #[test]
    fn refuses_older_and_unreadable_versions() {
        assert!(update_allowed("3.0.0", "3.0.0"));
        assert!(update_allowed("3.0.9", "3.0.10"));
        assert!(update_allowed("3.9.9", "4.0.0"));
        assert!(!update_allowed("3.0.10", "3.0.9"));
        for unreadable in ["", "3.0", "3.0.0.1", "3.0.0-rc1", "7d5d99b-dirty"] {
            assert!(!update_allowed("3.0.0", unreadable), "{unreadable}");
        }
    }
}
