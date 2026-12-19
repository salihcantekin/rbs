//! The repository's `translations/index.toml` (ADR-0273 decision 10): it parses with no
//! skipped entry, and every listed file is there with the listed size and SHA-256, so
//! an installed RBS never fails a listed download with `hash_mismatch`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::path::Path;

use rbs_add_ons::language::parse_index;
use sha2::{Digest, Sha256};

#[test]
fn the_language_list_matches_its_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("translations/index.toml")).unwrap();
    let list = parse_index(&text).unwrap();
    assert!(list.skipped.is_empty(), "{:?}", list.skipped);
    for lang in &list.languages {
        let path = root.join(lang.path.to_string());
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", lang.path));
        assert_eq!(bytes.len() as u64, lang.size, "{}", lang.path);
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(sha, lang.sha256, "{}", lang.path);
        let expected = format!("translations/{}/{}.po", lang.tag, lang.version);
        assert_eq!(lang.path.to_string(), expected, "one path per version");
    }
}
