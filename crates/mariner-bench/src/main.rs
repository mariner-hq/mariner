//! Mariner Scanner Benchmark — real-world filesystem scan test.
//!
//! Usage:
//!   cargo run --bin mariner-bench -- \[OPTIONS\]
//!
//! Options:
//!   -c, --config PATH    Path to mariner.toml (default: tries mariner.toml in CWD)
//!   -m, --movies PATH    Movie library root path (repeatable, overrides config)
//!   -t, --tv PATH        TV library root path (repeatable, overrides config)
//!   -u, --music PATH     Music library root path (repeatable, overrides config)
//!   -d, --db PATH        Database file path (overrides config)
//!   -e, --enrich         Run metadata enrichment after scanning (uses StubProvider
//!                         by default; add --live for real providers)
//!   -l, --live           Use real metadata providers (TMDb, TVDb, MusicBrainz)
//!                         instead of the stub. Requires valid config/API keys.
//!
//! If no --movies/--tv/--music flags are given, the tool falls back to
//! `config.libraries` (plain paths, treated as Movie type).

use mariner_core::config::Config;
use mariner_core::domain::LibraryId;
use mariner_core::events::{
    BulkEnrichmentProgress, DomainEvent, EventBus, EventSubscriber, ProbeBatchProgress,
};
use mariner_core::metadata::traits::MatchProvider;
use mariner_core::metadata::StubProvider;
use mariner_core::models::{self, library, media_item, Library, LibraryType, NewLibrary};
use mariner_core::scanner::{ScanError, ScanReport, ScannerService};
use mariner_core::services::{EnrichmentReport, EnrichmentService};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

// ---------------------------------------------------------------------------
// CLI argument parsing (no external dep — keep it lightweight)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Args {
    config_path: Option<PathBuf>,
    movies: Vec<PathBuf>,
    tv: Vec<PathBuf>,
    music: Vec<PathBuf>,
    db_path: Option<PathBuf>,
    enrich: bool,
    live: bool,
}

fn parse_args() -> Args {
    let mut args = std::env::args().skip(1).peekable();
    let mut config_path = None;
    let mut movies = Vec::new();
    let mut tv = Vec::new();
    let mut music = Vec::new();
    let mut db_path = None;
    let mut enrich = false;
    let mut live = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "--config" => {
                config_path = args.next().map(PathBuf::from);
            }
            "-m" | "--movies" => {
                if let Some(p) = args.next() {
                    movies.push(PathBuf::from(p));
                }
            }
            "-t" | "--tv" => {
                if let Some(p) = args.next() {
                    tv.push(PathBuf::from(p));
                }
            }
            "-u" | "--music" => {
                if let Some(p) = args.next() {
                    music.push(PathBuf::from(p));
                }
            }
            "-d" | "--db" => {
                db_path = args.next().map(PathBuf::from);
            }
            "-e" | "--enrich" => {
                enrich = true;
            }
            "-l" | "--live" => {
                live = true;
            }
            other => {
                eprintln!("  WARN  Unknown flag: {other}");
            }
        }
    }

    Args {
        config_path,
        movies,
        tv,
        music,
        db_path,
        enrich,
        live,
    }
}

// ---------------------------------------------------------------------------
// Library definitions derived from CLI + config
// ---------------------------------------------------------------------------

/// A single library to be scanned.
#[derive(Debug)]
struct LibraryTarget {
    name: String,
    root: PathBuf,
    lib_type: LibraryType,
}

fn resolve_libraries(args: &Args, config: &Config) -> Vec<LibraryTarget> {
    let mut targets: Vec<LibraryTarget> = Vec::new();

    // CLI flags take precedence.
    for path in &args.movies {
        let name = dir_name(path, "Movies");
        targets.push(LibraryTarget {
            name,
            root: path.clone(),
            lib_type: LibraryType::Movie,
        });
    }
    for path in &args.tv {
        let name = dir_name(path, "TV Shows");
        targets.push(LibraryTarget {
            name,
            root: path.clone(),
            lib_type: LibraryType::Tv,
        });
    }
    for path in &args.music {
        let name = dir_name(path, "Music");
        targets.push(LibraryTarget {
            name,
            root: path.clone(),
            lib_type: LibraryType::Music,
        });
    }

    // Fall back to config.libraries if no CLI flags given.
    if targets.is_empty() {
        for path in &config.libraries {
            let name = dir_name(path, "Library");
            targets.push(LibraryTarget {
                name,
                root: path.clone(),
                lib_type: LibraryType::Movie, // best guess
            });
        }
    }

    targets
}

fn dir_name(path: &Path, fallback: &str) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| fallback.to_owned())
}

// ---------------------------------------------------------------------------
// Database initialisation (same pattern as mariner/src/db.rs)
// ---------------------------------------------------------------------------

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

async fn init_pool(path: &Path) -> Result<SqlitePool, String> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("failed to create DB parent dirs: {e}"))?;
    }

    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL"),
        )
        .await
        .map_err(|e| format!("failed to connect to DB: {e}"))?;

    MIGRATOR
        .run(&pool)
        .await
        .map_err(|e| format!("migration failed: {e}"))?;

    Ok(pool)
}

/// Ensure a Library row exists in the DB (create if missing), return it.
async fn ensure_library(pool: &SqlitePool, target: &LibraryTarget) -> Result<Library, String> {
    match library::find_by_name(pool, &target.name).await {
        Ok(lib) => {
            println!(
                "  DB    Library '{}' (id={}, {:?}) — already exists",
                lib.name, lib.id, lib.r#type
            );
            Ok(lib)
        }
        Err(models::ModelError::LibraryNotFound(_)) => {
            let now = now_secs();
            let new_lib = NewLibrary {
                name: target.name.clone(),
                r#type: target.lib_type,
                path: target.root.to_string_lossy().into_owned(),
                created_at: now,
                updated_at: now,
            };
            let lib = library::insert(pool, &new_lib)
                .await
                .map_err(|e| format!("failed to insert library '{}': {e}", target.name))?;
            println!(
                "  DB    Library '{}' (id={}, {:?}) — created",
                lib.name, lib.id, lib.r#type
            );
            Ok(lib)
        }
        Err(e) => Err(format!(
            "failed to find/create library '{}': {e}",
            target.name
        )),
    }
}

// ---------------------------------------------------------------------------
// Scanner pre-run: count existing media items for the library
// ---------------------------------------------------------------------------

async fn count_media_items(pool: &SqlitePool, library_id: LibraryId) -> Result<usize, String> {
    let preloads = media_item::find_scan_preload_by_library_id(pool, library_id)
        .await
        .map_err(|e| format!("failed to preload items for count: {e}"))?;
    Ok(preloads.len())
}

// ---------------------------------------------------------------------------
// Timestamp helper
// ---------------------------------------------------------------------------

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn fmt_duration(dur: std::time::Duration) -> String {
    let total_ms = dur.as_millis();
    if total_ms < 1000 {
        format!("{total_ms} ms")
    } else if total_ms < 60_000 {
        let secs = total_ms as f64 / 1000.0;
        format!("{secs:.2} s")
    } else {
        let secs = total_ms as f64 / 1000.0;
        let mins = secs / 60.0;
        format!("{mins:.2} min ({secs:.0} s)")
    }
}

// ---------------------------------------------------------------------------
// Per-library benchmark
// ---------------------------------------------------------------------------

async fn benchmark_library(
    pool: &SqlitePool,
    lib: &Library,
    target: &LibraryTarget,
    existing_count: usize,
) -> Result<ScanReport, ScanError> {
    eprintln!();
    eprintln!("╔════════════════════════════════════════════════════════════╗");
    eprintln!("║  Scanning: {:<51} ║", target.name);
    eprintln!("║  Path:     {:<51} ║", target.root.display());
    eprintln!("║  Type:     {:<51} ║", format!("{:?}", target.lib_type));
    eprintln!(
        "║  Existing: {:<51} ║",
        format!("{existing_count} media items in DB")
    );
    eprintln!("╚════════════════════════════════════════════════════════════╝");

    let start = Instant::now();

    let report = ScannerService::new(pool.clone())
        .scan_library(lib, &target.root)
        .await?;

    let elapsed = start.elapsed();

    // Compute throughput.
    let total_processed = report.files_found.max(1);
    let files_per_sec = total_processed as f64 / elapsed.as_secs_f64();

    eprintln!();
    eprintln!("  ┌─ Scan Results ─────────────────────────────────────────────");
    eprintln!("  │  Duration:          {:>15}", fmt_duration(elapsed));
    eprintln!("  │  Throughput:        {:>15.0} files/sec", files_per_sec);
    eprintln!("  │────────────────────────────────────────────────────────────");
    eprintln!("  │  Files found:       {:>15}", report.files_found);
    eprintln!("  │  Files inserted:    {:>15}", report.files_inserted);
    eprintln!("  │  Files skipped:     {:>15}", report.files_skipped);
    eprintln!("  │  Files updated:     {:>15}", report.files_updated);
    eprintln!(
        "  │  Files marked miss: {:>15}",
        report.files_marked_missing
    );
    eprintln!("  │  Files reappeared:  {:>15}", report.files_reappeared);
    eprintln!("  │────────────────────────────────────────────────────────────");

    if report.issues.is_empty() {
        eprintln!("  │  Issues:            0 — clean scan");
    } else {
        eprintln!("  │  Issues:            {:>15}", report.issues.len());
        // Show first 10 issues inline.
        let max_show = report.issues.len().min(10);
        for (i, issue) in report.issues.iter().enumerate().take(max_show) {
            eprintln!("  │    {:<2}. {} — {}", i + 1, issue.path, issue.message);
        }
        if report.issues.len() > 10 {
            eprintln!("  │    ... and {} more", report.issues.len() - 10);
        }
    }

    eprintln!("  └────────────────────────────────────────────────────────────");
    eprintln!();

    Ok(report)
}

// ---------------------------------------------------------------------------
// Post-scan summary: aggregate stats across libraries
// ---------------------------------------------------------------------------

#[derive(Default)]
struct BenchSummary {
    libraries: Vec<(String, LibraryType, ScanReport, std::time::Duration)>,
    /// Per-library enrichment results — only populated when `--enrich` is used.
    enrichment: Vec<(String, LibraryType, EnrichmentReport, std::time::Duration)>,
    db_path: PathBuf,
}

fn print_grand_summary(summary: &BenchSummary) {
    eprintln!();
    eprintln!("╔══════════════════════════════════════════════════════════════════╗");
    eprintln!("║               MARINER SCANNER — BENCHMARK SUMMARY                ║");
    eprintln!("╚══════════════════════════════════════════════════════════════════╝");
    eprintln!();
    eprintln!("  Database:   {}", summary.db_path.display());
    eprintln!();

    let mut total_found = 0usize;
    let mut total_inserted = 0usize;
    let mut total_skipped = 0usize;
    let mut total_updated = 0usize;
    let mut total_missing = 0usize;
    let mut total_reappeared = 0usize;
    let mut total_issues = 0usize;
    let mut total_elapsed = std::time::Duration::new(0, 0);

    for (name, lib_type, report, elapsed) in &summary.libraries {
        total_found += report.files_found;
        total_inserted += report.files_inserted;
        total_skipped += report.files_skipped;
        total_updated += report.files_updated;
        total_missing += report.files_marked_missing;
        total_reappeared += report.files_reappeared;
        total_issues += report.issues.len();
        total_elapsed += *elapsed;

        eprintln!(
            "  {:<20}  {:>6} found  {:>6} new  {:>6} skip  {:>6} upd  {:>4} miss  {:>4} reapp  {:>4} issues  {}",
            format!("[{:?}] {}", lib_type, name),
            report.files_found,
            report.files_inserted,
            report.files_skipped,
            report.files_updated,
            report.files_marked_missing,
            report.files_reappeared,
            report.issues.len(),
            fmt_duration(*elapsed),
        );
    }

    let all_found = total_found.max(1);
    let overall_fps = all_found as f64 / total_elapsed.as_secs_f64();

    eprintln!();
    eprintln!("  ─────────────────────────────────────────────────────────────");
    eprintln!();
    eprintln!("  SCAN TOTAL");
    eprintln!("    Elapsed:           {:>15}", fmt_duration(total_elapsed));
    eprintln!("    Throughput:        {:>15.0} files/sec", overall_fps);
    eprintln!("    Files found:       {:>15}", total_found);
    eprintln!("    Files inserted:    {:>15}", total_inserted);
    eprintln!("    Files skipped:     {:>15}", total_skipped);
    eprintln!("    Files updated:     {:>15}", total_updated);
    eprintln!("    Files marked miss: {:>15}", total_missing);
    eprintln!("    Files reappeared:  {:>15}", total_reappeared);
    eprintln!("    Issues:            {:>15}", total_issues);

    // ── Enrichment section — only when `--enrich` was used ──────────────────
    let mut enrich_total = std::time::Duration::new(0, 0);
    if !summary.enrichment.is_empty() {
        let mut total_processed = 0usize;
        let mut total_enriched = 0usize;
        let mut total_failed = 0usize;
        let mut total_skipped = 0usize;
        let mut total_probed = 0usize;
        let mut total_probe_failed = 0usize;
        let mut total_probe_elapsed = std::time::Duration::ZERO;

        eprintln!();
        eprintln!("  ─────────────────────────────────────────────────────────────");
        eprintln!();
        eprintln!("  ENRICHMENT TOTAL");

        for (name, lib_type, report, elapsed) in &summary.enrichment {
            enrich_total += *elapsed;
            total_processed += report.items_processed;
            total_enriched += report.items_enriched;
            total_failed += report.items_failed;
            total_skipped += report.items_skipped;
            total_probed += report.items_probed;
            total_probe_failed += report.probe_failed;
            total_probe_elapsed += report.probe_elapsed;

            let items_per_sec = report.items_processed as f64 / elapsed.as_secs_f64().max(0.001);
            let probe_elapsed = report.probe_elapsed;
            let meta_elapsed = elapsed.saturating_sub(probe_elapsed);
            eprintln!(
                "  {:<20}  {:>6} proc  {:>6} enr  {:>6} fail  {:>6} skip  {:>6} probed  {:>6} probe-fail  {}  (meta {} + probe {})  ({:.0} items/sec)",
                format!("[{:?}] {}", lib_type, name),
                report.items_processed,
                report.items_enriched,
                report.items_failed,
                report.items_skipped,
                report.items_probed,
                report.probe_failed,
                fmt_duration(*elapsed),
                fmt_duration(meta_elapsed),
                fmt_duration(probe_elapsed),
                items_per_sec,
            );
        }

        let overall_items_per_sec = total_processed as f64 / enrich_total.as_secs_f64().max(0.001);
        eprintln!();
        eprintln!(
            "    Enrichment elapsed:  {:>15}",
            fmt_duration(enrich_total)
        );
        eprintln!("    Items processed:     {:>15}", total_processed);
        eprintln!("    Items enriched:      {:>15}", total_enriched);
        eprintln!("    Items failed:        {:>15}", total_failed);
        eprintln!("    Items skipped:       {:>15}", total_skipped);
        eprintln!("    Items probed:        {:>15}", total_probed);
        eprintln!("    Probe failed:        {:>15}", total_probe_failed);
        eprintln!(
            "    Throughput:          {:>15.0} items/sec",
            overall_items_per_sec
        );
        let probe_rate = total_probed as f64 / total_probe_elapsed.as_secs_f64().max(0.001);
        eprintln!("    Probe throughput:    {:>15.0} probes/sec", probe_rate);
    }

    // The true wall-clock includes enrichment when it ran — the scan-only
    // number alone was misleading for `--enrich` runs.
    let total_wall_clock = total_elapsed + enrich_total;
    eprintln!();
    if summary.enrichment.is_empty() {
        eprintln!(
            "  Total benchmark wall-clock: {}",
            fmt_duration(total_wall_clock)
        );
    } else {
        eprintln!(
            "  Total benchmark wall-clock: {} (scan {} + enrichment {})",
            fmt_duration(total_wall_clock),
            fmt_duration(total_elapsed),
            fmt_duration(enrich_total)
        );
    }
    eprintln!();
}

// ---------------------------------------------------------------------------
// Preliminary check: verify libraries exist before starting
// ---------------------------------------------------------------------------

fn validate_library_paths(targets: &[LibraryTarget]) -> bool {
    let mut all_ok = true;
    for target in targets {
        if !target.root.exists() {
            eprintln!(
                "  ERROR Library path does not exist: {} ({})",
                target.root.display(),
                target.name
            );
            all_ok = false;
        } else if !target.root.is_dir() {
            eprintln!(
                "  ERROR Library path is not a directory: {} ({})",
                target.root.display(),
                target.name
            );
            all_ok = false;
        } else {
            eprintln!(
                "  OK    Library path exists: {} ({})",
                target.root.display(),
                target.name
            );
        }
    }
    all_ok
}

// ---------------------------------------------------------------------------
// Enrichment progress subscriber (live output during benchmark)
// ---------------------------------------------------------------------------

/// An [`EventSubscriber`] that prints enrichment progress to stderr in
/// real time during benchmark runs. Registered on the event bus before
/// calling `enrich_library`.
///
/// Throttles output to roughly one line per 5% of progress (the
/// underlying service publishes every item for ≤100-item libraries),
/// always printing the final line.
struct BenchProgressSubscriber {
    lib_name: String,
    /// Last printed metadata-progress percent (0–100), guarded by a mutex because
    /// `handle` takes `&self` and events arrive sequentially on one task.
    last_pct: std::sync::Mutex<u64>,
    /// Last printed probe-progress percent (0–100) — separate throttle so the
    /// probe phase (Phase 2) doesn't inherit the metadata phase's 100%.
    last_probe_pct: std::sync::Mutex<u64>,
}

#[async_trait::async_trait]
impl EventSubscriber for BenchProgressSubscriber {
    fn interested_in(&self, event: &dyn DomainEvent) -> bool {
        matches!(
            event.event_name(),
            BulkEnrichmentProgress::EVENT_NAME | ProbeBatchProgress::EVENT_NAME
        )
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        match event.event_name() {
            BulkEnrichmentProgress::EVENT_NAME => {
                let progress = event
                    .as_any()
                    .downcast_ref::<BulkEnrichmentProgress>()
                    .expect("BulkEnrichmentProgress downcast");
                self.print_enrichment(progress).await;
            }
            ProbeBatchProgress::EVENT_NAME => {
                let progress = event
                    .as_any()
                    .downcast_ref::<ProbeBatchProgress>()
                    .expect("ProbeBatchProgress downcast");
                self.print_probe(progress).await;
            }
            _ => {}
        }
    }
}

impl BenchProgressSubscriber {
    async fn print_enrichment(&self, progress: &BulkEnrichmentProgress) {
        let pct = if progress.total > 0 {
            (progress.done as f64 / progress.total as f64) * 100.0
        } else {
            0.0
        };
        let pct_i64 = pct as u64;

        // Throttle: skip intermediate lines unless >=5% advanced or final.
        {
            let mut last = self.last_pct.lock().unwrap();
            if progress.done != progress.total && pct_i64.saturating_sub(*last) < 5 {
                return;
            }
            *last = pct_i64;
        }

        eprintln!(
            "  ENR   [{}] {}/{} ({:.0}%)  enriched={}  failed={}  skipped={}",
            self.lib_name,
            progress.done,
            progress.total,
            pct,
            progress.enriched,
            progress.failed,
            progress.skipped,
        );
    }

    async fn print_probe(&self, progress: &ProbeBatchProgress) {
        let pct = if progress.total > 0 {
            (progress.done as f64 / progress.total as f64) * 100.0
        } else {
            0.0
        };
        let pct_i64 = pct as u64;

        // Throttle: skip intermediate lines unless >=5% advanced or final.
        {
            let mut last = self.last_probe_pct.lock().unwrap();
            if progress.done != progress.total && pct_i64.saturating_sub(*last) < 5 {
                return;
            }
            *last = pct_i64;
        }

        eprintln!(
            "  PRB   [{}] {}/{} ({:.0}%)  probed={}  fresh={}  failed={}",
            self.lib_name,
            progress.done,
            progress.total,
            pct,
            progress.probed,
            progress.already_fresh,
            progress.failed,
        );
    }
}

/// Create an EventBus with the progress subscriber attached.
fn enrichment_event_bus(lib_name: &str) -> EventBus {
    let mut bus = EventBus::new();
    bus.subscribe(BenchProgressSubscriber {
        lib_name: lib_name.to_string(),
        last_pct: std::sync::Mutex::new(0),
        last_probe_pct: std::sync::Mutex::new(0),
    });
    bus
}

// ---------------------------------------------------------------------------
// Enrichment service builders
// ---------------------------------------------------------------------------

/// Build an enrichment service backed only by the StubProvider — zero
/// network cost, useful for measuring pipeline overhead.
/// Registers a live-progress subscriber on the event bus.
fn build_stub_enrichment_service(pool: &SqlitePool, lib_name: &str) -> EnrichmentService {
    use mariner_core::metadata::Gateway;
    let stub = Arc::new(StubProvider::new());
    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub.clone()])
        .with_match_providers(LibraryType::Tv, vec![stub.clone(), stub.clone()])
        .with_match_providers(LibraryType::Music, vec![stub.clone()]);
    EnrichmentService::new(pool.clone(), gateway, enrichment_event_bus(lib_name))
}

/// Build an enrichment service with real providers from the config.
/// Falls back to NotFoundProvider for any missing credentials, printing a
/// clear warning per provider so a no-key run is never silent.
/// Registers a live-progress subscriber on the event bus.
fn build_live_enrichment_service(
    pool: &SqlitePool,
    config: &Config,
    lib_name: &str,
) -> EnrichmentService {
    use mariner_core::metadata::providers::{
        ItunesProvider, MusicBrainzProvider, NotFoundProvider, TmdbProvider, TvdbProvider,
    };
    use mariner_core::metadata::Gateway;
    use mariner_core::models::LibraryType;

    fn into_match<T: MatchProvider + 'static>(p: T) -> Arc<dyn MatchProvider> {
        Arc::new(p)
    }

    fn resolve_key(config: &Config, name: &str) -> Option<String> {
        for lt in &[LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let cfg = config.providers.effective(lt);
            for entry in cfg.match_providers.iter().chain(cfg.field_enrichers.iter()) {
                if entry.name == name {
                    if let Some(ref key) = entry.key {
                        return Some(key.clone());
                    }
                }
            }
        }
        None
    }

    let tmdb: Arc<dyn MatchProvider> = match resolve_key(config, "tmdb") {
        Some(key) => match TmdbProvider::new(key) {
            Ok(p) => Arc::new(p),
            Err(e) => {
                eprintln!(
                    "  WARN  TMDb provider init failed ({e}) — movie/TV enrichment will fail"
                );
                into_match(NotFoundProvider::new())
            }
        },
        None => {
            eprintln!("  WARN  No TMDb key in config — movie/TV enrichment will fail");
            into_match(NotFoundProvider::new())
        }
    };

    let tvdb: Arc<dyn MatchProvider> = match resolve_key(config, "tvdb") {
        Some(key) => match TvdbProvider::new(key) {
            Ok(p) => Arc::new(p),
            Err(e) => {
                eprintln!("  WARN  TVDb provider init failed ({e}) — TV enrichment will fall back to TMDb");
                into_match(NotFoundProvider::new())
            }
        },
        None => {
            eprintln!("  WARN  No TVDb key in config — TV enrichment will fall back to TMDb");
            into_match(NotFoundProvider::new())
        }
    };

    let musicbrainz: Arc<dyn MatchProvider> = match MusicBrainzProvider::new() {
        Ok(p) => Arc::new(p),
        Err(e) => {
            eprintln!(
                "  WARN  MusicBrainz provider init failed ({e}) — music enrichment will fail"
            );
            into_match(NotFoundProvider::new())
        }
    };

    let itunes: Arc<dyn MatchProvider> = match ItunesProvider::new() {
        Ok(p) => Arc::new(p),
        Err(_) => into_match(NotFoundProvider::new()),
    };

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![tmdb.clone()])
        .with_match_providers(LibraryType::Tv, vec![tvdb, tmdb.clone()])
        .with_match_providers(LibraryType::Music, vec![musicbrainz, itunes]);

    EnrichmentService::new(pool.clone(), gateway, enrichment_event_bus(lib_name))
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[tokio::main]
async fn main() {
    let args = parse_args();

    eprintln!();
    eprintln!("  ╔══════════════════════════════════════════════════════════════╗");
    eprintln!("  ║              MARINER SCANNER — REAL-WORLD BENCH              ║");
    eprintln!("  ╚══════════════════════════════════════════════════════════════╝");
    eprintln!();

    // 1. Load config.
    let config_path = args.config_path.as_deref();
    eprintln!("  CFG   Config path: {:?}", config_path);
    let config = Config::load(config_path).unwrap_or_else(|e| {
        eprintln!("  WARN  Config load failed (using defaults): {e}");
        Config::default()
    });
    eprintln!(
        "  CFG   DB path from config: {}",
        config.database.path.display()
    );

    // 2. Override DB path if flag given.
    let db_path = args
        .db_path
        .clone()
        .unwrap_or_else(|| config.database.path.clone());
    eprintln!("  CFG   Using DB path: {}", db_path.display());

    // 3. Resolve library targets.
    let targets = resolve_libraries(&args, &config);
    if targets.is_empty() {
        eprintln!("  ERROR No library paths provided.");
        eprintln!();
        eprintln!("  Provide paths via:");
        eprintln!("    - CLI flags:  --movies /path/to/movies --tv /path/to/tv");
        eprintln!("    - Config:     [libraries] in mariner.toml");
        eprintln!();
        std::process::exit(1);
    }

    eprintln!("  CFG   Libraries to scan: {}", targets.len());
    for t in &targets {
        eprintln!(
            "        [{:?}] {}  →  {}",
            t.lib_type,
            t.name,
            t.root.display()
        );
    }
    eprintln!();

    // 4. Validate paths.
    eprintln!("  ── Validating library paths ──────────────────────────────────");
    if !validate_library_paths(&targets) {
        eprintln!();
        eprintln!("  ERROR One or more library paths are invalid. Aborting.");
        std::process::exit(1);
    }
    eprintln!();

    // 5. Initialize database.
    eprintln!("  ── Initialising database ─────────────────────────────────────");
    let pool = init_pool(&db_path).await.unwrap_or_else(|e| {
        eprintln!("  ERROR Database init failed: {e}");
        std::process::exit(1);
    });
    eprintln!("  DB    Database ready at: {}", db_path.display());
    eprintln!();

    // 6. Ensure DB rows for each library, count existing items.
    eprintln!("  ── Ensuring library rows ─────────────────────────────────────");
    let mut library_map: Vec<(LibraryTarget, Library, usize)> = Vec::new();
    for target in &targets {
        match ensure_library(&pool, target).await {
            Ok(lib) => {
                let count = count_media_items(&pool, lib.id.clone()).await.unwrap_or(0);
                library_map.push((
                    LibraryTarget {
                        name: target.name.clone(),
                        root: target.root.clone(),
                        lib_type: target.lib_type,
                    },
                    lib,
                    count,
                ));
            }
            Err(e) => {
                eprintln!("  ERROR {e}");
            }
        }
    }
    eprintln!();

    // 7. Run benchmarks.
    eprintln!("  ── Running scans ─────────────────────────────────────────────");
    let mut summary = BenchSummary {
        db_path: db_path.clone(),
        ..Default::default()
    };

    for (target, lib, existing_count) in &library_map {
        let start = Instant::now();
        match benchmark_library(&pool, lib, target, *existing_count).await {
            Ok(report) => {
                summary.libraries.push((
                    target.name.clone(),
                    target.lib_type,
                    report,
                    start.elapsed(),
                ));
            }
            Err(e) => {
                eprintln!("  ERROR Scan failed for '{}': {e}", target.name);
            }
        }
    }

    // 8. Run enrichment if requested.
    if args.enrich {
        eprintln!();
        eprintln!("  ── Running metadata enrichment ────────────────────────────────");

        if args.live {
            // Pre-flight: if no provider credentials are configured, warn
            // loudly before spending time on a run that cannot succeed.
            let has_any_key = {
                let movie = config.providers.effective(&LibraryType::Movie);
                movie.match_providers.iter().any(|e| e.key.is_some())
            };
            if !has_any_key {
                eprintln!("  WARN  --live selected but NO provider credentials found in config.");
                eprintln!("        Set MARINER_PROVIDERS__TMDB__KEY or add keys to [providers] in mariner.toml.");
                eprintln!("        Movie/TV items will all fail.");
            }
        } else {
            eprintln!("  ENR   Using StubProvider (zero network — pipeline overhead only)");
        }

        for (target, lib, _) in &library_map {
            let enrichment_service = if args.live {
                build_live_enrichment_service(&pool, &config, &target.name)
            } else {
                build_stub_enrichment_service(&pool, &target.name)
            };
            let start = Instant::now();
            let result = enrichment_service
                .enrich_library(lib.id.clone(), Arc::new(AtomicBool::new(false)))
                .await;
            let elapsed = start.elapsed();

            match result {
                Ok(report) => {
                    // Per-library summary (printed now, before the report
                    // is moved into the grand-summary accumulator).
                    let items_per_sec =
                        report.items_processed as f64 / elapsed.as_secs_f64().max(0.001);
                    eprintln!();
                    eprintln!("  [{:?}] {}", lib.r#type, lib.name);
                    eprintln!("       Duration:     {:>15}", fmt_duration(elapsed));
                    eprintln!(
                        "       Probe phase:  {:>15}",
                        fmt_duration(report.probe_elapsed)
                    );
                    eprintln!("       Throughput:   {:>15.0} items/sec", items_per_sec);
                    eprintln!("       Processed:    {:>15}", report.items_processed);
                    eprintln!("       Enriched:     {:>15}", report.items_enriched);
                    eprintln!("       Failed:       {:>15}", report.items_failed);
                    eprintln!("       Skipped:      {:>15}", report.items_skipped);
                    eprintln!("       Probed:       {:>15}", report.items_probed);
                    eprintln!("       Probe failed: {:>15}", report.probe_failed);
                    if !report.failures.is_empty() {
                        eprintln!("       Failures:");
                        let max_show = report.failures.len().min(5);
                        for f in report.failures.iter().take(max_show) {
                            eprintln!("         - {}: {}", f.path, f.reason);
                        }
                        if report.failures.len() > max_show {
                            eprintln!("         ... and {} more", report.failures.len() - max_show);
                        }
                    }
                    if !report.probe_failures.is_empty() {
                        eprintln!("       Probe failures:");
                        let max_show = report.probe_failures.len().min(5);
                        for f in report.probe_failures.iter().take(max_show) {
                            eprintln!("         - {}: {}", f.path, f.reason);
                        }
                        if report.probe_failures.len() > max_show {
                            eprintln!(
                                "         ... and {} more",
                                report.probe_failures.len() - max_show
                            );
                        }
                    }

                    // Collect for the grand summary (printed after all libraries).
                    summary
                        .enrichment
                        .push((lib.name.clone(), lib.r#type, report, elapsed));
                }
                Err(e) => {
                    eprintln!("  ERROR Enrichment failed for '{}': {e}", target.name);
                }
            }
        }
    }

    // 9. Grand summary.
    print_grand_summary(&summary);

    // 10. Readability hints.
    eprintln!("  ── Post-scan info ───────────────────────────────────────────");
    eprintln!("  To query the DB directly:");
    eprintln!(
        "    sqlite3 {} \"SELECT COUNT(*) FROM media_items;\"",
        db_path.display()
    );
    eprintln!("    sqlite3 {} \"SELECT l.name, COUNT(mi.id) FROM media_items mi JOIN libraries l ON l.id = mi.library_id GROUP BY mi.library_id;\"", db_path.display());
    eprintln!(
        "    sqlite3 {} \"SELECT COUNT(*) FROM media_items WHERE missing_since IS NOT NULL;\"",
        db_path.display()
    );
    eprintln!();

    // 10. Re-run suggestions.
    eprintln!("  To re-run (incremental): same command — most files should be skipped.");
    eprintln!("  To force full re-scan: delete the DB file and re-run.");
    eprintln!();

    // Done.
    eprintln!("  Done.");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use mariner_core::models::library::insert;
    use mariner_core::test_support::{now_secs, test_pool};
    use std::fs;
    use tempfile::TempDir;

    fn create_test_file(dir: &Path, name: &str, content: &[u8]) {
        let file_path = dir.join(name);
        fs::write(&file_path, content).expect("write test file");
    }

    #[tokio::test]
    async fn bench_scan_library_inserts_files() {
        let pool = test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // Create a few test media files.
        create_test_file(dir.path(), "movie1.mp4", &[0u8; 100]);
        create_test_file(dir.path(), "movie2.mkv", &[0u8; 200]);
        create_test_file(dir.path(), "README.txt", b"not a media file");

        let t = now_secs();
        let lib = insert(
            &pool,
            &mariner_core::models::NewLibrary {
                name: "Bench Test".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let report = ScannerService::new(pool.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2, "only .mp4 and .mkv should match");
        assert_eq!(report.files_inserted, 2);
        assert_eq!(report.files_skipped, 0);
        assert!(report.issues.is_empty(), "no issues expected");
    }

    #[tokio::test]
    async fn bench_scan_incremental_skips_unchanged_files() {
        let pool = test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        create_test_file(dir.path(), "movie.mp4", &[0u8; 100]);

        let t = now_secs();
        let lib = insert(
            &pool,
            &mariner_core::models::NewLibrary {
                name: "Incremental Test".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // First scan — all files should be inserted.
        let report1 = ScannerService::new(pool.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Second scan — file unchanged, should be skipped.
        let report2 = ScannerService::new(pool.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_inserted, 0);
        assert_eq!(report2.files_skipped, 1);
    }

    #[tokio::test]
    async fn bench_scan_empty_library_succeeds() {
        let pool = test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let t = now_secs();
        let lib = insert(
            &pool,
            &mariner_core::models::NewLibrary {
                name: "Empty".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let report = ScannerService::new(pool.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("empty scan should succeed");

        assert_eq!(report.files_found, 0);
        assert_eq!(report.files_inserted, 0);
        assert!(report.issues.is_empty());
    }
}
