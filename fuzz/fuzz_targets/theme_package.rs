//! Theme package validator (`mariner-core`) — arbitrary JSON manifest.
//!
//! Invariant: an uploaded package is untrusted JSON. `parse_manifest` may
//! reject it, but must never panic; any accepted manifest still satisfies the
//! schema and the contract's hard limits.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_core::services::theme::{contract, parse_manifest};

fuzz_target!(|data: &[u8]| {
    let raw = String::from_utf8_lossy(data);

    if let Ok(manifest) = parse_manifest(&raw) {
        assert_eq!(manifest.schema, contract().schema);
        assert!(
            !manifest.id.is_empty(),
            "accepted manifest with an empty id"
        );
        assert!(
            manifest.tokens.len() <= contract().limits.token_count,
            "accepted manifest over the token limit"
        );
    }
});
