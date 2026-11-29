//! FTS5 `MATCH` builder (`mariner-db`) — arbitrary search text.
//!
//! Invariant: free user text must be either rejected (`None`) or turned into a
//! canonical quoted query. No unquoted FTS5 operator, stray quote, or empty
//! token may reach the parser, so the generated string is never invalid syntax.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_db::models::media_item::fts_query;

/// Mirror of the builder's cap; the query must never exceed it.
const MAX_FTS_TOKENS: usize = 16;

/// Every space-separated token is a double-quoted string; only the final token
/// may carry the prefix `*` after its closing quote.
fn assert_canonical(query: &str) {
    let parts: Vec<&str> = query.split(' ').collect();
    assert!(!parts.is_empty(), "an empty query must be None");
    assert!(
        parts.len() <= MAX_FTS_TOKENS,
        "more than {MAX_FTS_TOKENS} tokens: {query:?}"
    );

    for (index, part) in parts.iter().enumerate() {
        let is_last = index + 1 == parts.len();

        let token = match part.strip_suffix('*') {
            Some(token) => {
                assert!(is_last, "prefix `*` on a non-final token: {query:?}");
                token
            }
            None => *part,
        };

        assert!(
            token.len() >= 2,
            "token is too short to be quoted: {part:?}"
        );
        assert!(
            token.starts_with('"') && token.ends_with('"'),
            "token is not quoted: {part:?}"
        );

        // The quotes are ASCII, so slicing off the first and last byte stays on
        // a char boundary. The builder splits on non-alphanumerics, so a quote
        // can never survive inside a token.
        let inner = &token[1..token.len() - 1];
        assert!(!inner.is_empty(), "empty quoted token in {query:?}");
        assert!(
            !inner.contains('"') && !inner.contains('*'),
            "raw quote or operator survived inside a token: {part:?}"
        );
    }
}

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    if let Some(query) = fts_query(&input) {
        assert_canonical(&query);
    }
});
