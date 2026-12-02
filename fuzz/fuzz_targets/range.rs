//! HTTP `Range` parser (`mariner-core`) — arbitrary header text.
//!
//! Invariant: parsing never panics, and an explicit header never means
//! `Full`. Every `Partial` window is a non-reversed range inside the file.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_core::services::media::stream::{ParseRangeResult, StreamService};

/// File sizes that exercise the edge cases: empty, one byte, an ordinary file,
/// and a size that makes arithmetic near `u64::MAX` observable.
const FILE_SIZES: [u64; 4] = [0, 1, 1024, u64::MAX];

fuzz_target!(|data: &[u8]| {
    let header = String::from_utf8_lossy(data);

    for file_size in FILE_SIZES {
        match StreamService::parse_range(Some(&header), file_size) {
            ParseRangeResult::Partial(range) => {
                assert!(range.start <= range.end, "reversed window: {range:?}");
                assert!(
                    range.end < file_size,
                    "window past EOF: {range:?} for {file_size}"
                );
            }
            // An explicit header never selects the whole file; only `None`
            // does, and that path is not reachable from this target.
            ParseRangeResult::Full => panic!("explicit Range header produced Full"),
            ParseRangeResult::Unsatisfiable => {}
        }
    }
});
