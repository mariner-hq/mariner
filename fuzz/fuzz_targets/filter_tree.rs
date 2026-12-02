//! Browse filter tree (`mariner-db`) — arbitrary JSON.
//!
//! Invariant: client-supplied JSON is untrusted. Deserialization may fail (that
//! is an error, not a panic) and `validate_filter_node` must be total over any
//! tree that did deserialize, including deep/wide ones.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_db::models::browse_query::{validate_filter_node, FilterNode};

fuzz_target!(|data: &[u8]| {
    // A parse failure is a clean rejection; only a tree that survives serde is
    // handed to the validator, exactly like the HTTP layer.
    if let Ok(node) = serde_json::from_slice::<FilterNode>(data) {
        let _ = validate_filter_node(&node);
    }
});
