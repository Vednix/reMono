//! Embedded seed keys of graphics pipelines drawn during startup, opening
//! sequences, and initial open-world traversal.
//!
//! Used by the Ultra-Fast (`essential`) prewarm tier and first-boot startup
//! prioritization so a clean install compiles the essential `~8k–11k` set
//! upfront instead of blocking on all `~99k` catalog permutations.

const SEED_1021: &str = include_str!("early_pipelines/b99f876b74d4a77f.txt");

/// Returns an iterator over validated 32-hex pipeline keys for the known
/// retail `1.0.2.1` build (`b99f876b74d4a77f`).
pub fn seed_drawn() -> impl Iterator<Item = &'static str> {
    SEED_1021.lines().filter_map(|line| {
        let s = line.trim();
        (s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_drawn_keys_are_valid_and_populated() {
        let keys: Vec<&str> = seed_drawn().collect();
        assert!(keys.len() >= 5_800, "expected expanded prologue+city seed, got {}", keys.len());
        for key in &keys {
            assert_eq!(key.len(), 32);
            assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
}
