//! Criterion micro-benchmarks for the filename parser (`mariner-naming`).
//!
//! Report-only: these measurements are evidence for a perf-sensitive change
//! and a trend signal, never a merge gate. There is no timing assertion here
//! and no threshold in CI; a human reads the comparison against the previous
//! baseline. See docs/testing.md §"Criterion micro-benchmarks" for the baseline
//! commands and where numbers are recorded.
//!
//! Run:
//!
//!   cargo bench -p mariner-bench --bench filename_parse
//!   cargo bench -p mariner-bench --bench filename_parse -- --save-baseline main
//!   cargo bench -p mariner-bench --bench filename_parse -- --baseline main
//!
//! The parser is the first step of enrichment and runs once per scanned file,
//! so it is the representative hot path: pure, allocation-happy string work
//! with no I/O, which makes it stable enough to benchmark on a shared runner.

use criterion::{Criterion, criterion_group, criterion_main};
use mariner_naming::parse_filename;
use mariner_types::LibraryType;
use std::hint::black_box;
use std::path::Path;

/// One representative input per library type, covering the shapes the parser
/// special-cases: scene-release quality tokens, year-in-parent-directory, a
/// nested `Season N` directory, and a music track number.
const CASES: &[(&str, &str, LibraryType)] = &[
    (
        "movie/scene-release",
        "/media/movies/Example Title.2010.1080p.BluRay.x264-GROUP.mkv",
        LibraryType::Movie,
    ),
    (
        "movie/year-in-parent",
        "/media/movies/Example Title (1999)/Example Title.mkv",
        LibraryType::Movie,
    ),
    (
        "tv/nested-season",
        "/media/tv/Example Title/Season 3/Example.Title.S03E07.1080p.WEB-DL.mkv",
        LibraryType::Tv,
    ),
    (
        "tv/flat-sxxeyy",
        "/media/tv/Example Title/S01E04.2160p.WEB-DL.mkv",
        LibraryType::Tv,
    ),
    (
        "music/track-number",
        "/media/music/Radiohead/In Rainbows/01 - 15 Step.flac",
        LibraryType::Music,
    ),
];

fn bench_filename_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("naming/parse_filename");
    for &(label, path, library_type) in CASES {
        group.bench_function(label, |b| {
            b.iter(|| parse_filename(black_box(Path::new(path)), black_box(&library_type)));
        });
    }
    group.finish();
}

criterion_group!(benches, bench_filename_parse);
criterion_main!(benches);
