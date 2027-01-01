# Chaos and failure-injection harness

A deterministic, in-process fault-injection suite for Mariner's streaming and
persistence lifecycle. It is a **manual or scheduled tool**, not a production
dependency and **not a blocking pull-request gate**: the scenarios live in
`crates/mariner-chaos` and are `#[ignore]`d, so `scripts/verify.sh` and CI
compile them but never run them.

The harness needs **no NAS, no real FFmpeg binary, and no network**. It writes
tiny `#!/bin/sh` stand-ins for `ffmpeg` into per-scenario temporary
directories and injects them through the same runner seams the production
tests use (`FfmpegRunner::with_executable`,
`FfmpegRemuxRunner::with_executable`). Every process it signals is a child it
spawned and tracked by pid, there is no `pkill`, no process identified by
name, and no global PATH mutation.

## How to run

```sh
# Assertion suite (serial; each scenario is its own test)
bash scripts/chaos.sh

# Or the operator binary (all scenarios, or one by name)
cargo run -p mariner-chaos -- --scenario all
cargo run -p mariner-chaos -- --scenario shutdown_sigterm_reaps_child
cargo run -p mariner-chaos -- --list
```

Both paths exit non-zero on the first failed assertion. A full run currently
takes ~5 seconds on a healthy Linux host and is bounded: seven scenarios, at
most 20 concurrent fake producers, a fixed 9,000-command write burst, and
per-step timeouts. Tempdirs (and the fake children in them) are cleaned up by
the scenario itself.

**Last recorded run (2027-01-01):** `cargo test -p mariner-chaos --test scenarios -- --ignored --test-threads=1`,
all seven scenarios passed (`7 passed; 0 failed; finished in 4.49s`). The full
log is a local run artifact; the scenario names and assertions above are the
checked-in record.

## Implemented matrix (this slice)

| ID | Scenario | Injected fault | Contract asserted |
|----|----------|----------------|-------------------|
| 1 | `shutdown_sigterm_reaps_child` | `ShutdownCoordinator::shutdown` while a direct transcode is live | the registered watcher stops the fake child with `SIGTERM`; the child observes it, is reaped inside the 3 s grace, and no pid survives; `ShutdownReport` has `finished` = 1, `aborted`/`abandoned` = 0 |
| 2 | `fake_ffmpeg_sigkill_tombstone` | fake `ffmpeg` `kill -9`s itself mid-remux | the run is reported failed; the partial output is removed; a `.failed` tombstone is written; the in-flight entry is cleared; the pid is gone (no orphan) |
| 3 | `source_unlink_mid_session` | source file is unlinked while a remux holds it | the producer exits non-zero, the job fails cleanly (partial removed, tombstone written, in-flight cleared), the harness process does not crash, and no child survives |
| 4 | `stalled_reader_isolated` | one of two `GrowingRemux` readers is never polled and is then dropped | the healthy reader still receives the exact complete byte count; the producer finishes and writes `.done`; the stalled reader does not fail or cancel the job |
| 5 | `db_write_burst_backpressure` | 9,000 background writes are queued before the write actor starts | the bounded lane stops accepting at a small fixed depth (asserted well below the burst size), the producer blocks instead of growing memory, and every command is accepted once the actor drains |
| 6 | `twenty_disconnects_no_leak` | 20 direct-transcode response streams are dropped at once | all 20 fake producers are killed, every pid is reaped, the process fd count returns to its baseline (tolerance ±2), and no extra tasks survive |
| 7 | `direct_reader_lifecycle` | a 2 MiB fake direct transcode with one permit; unpolled, dropped, shut down, or slowly drained | child reaped and next request admitted within 3.5 s (stop policy + 500 ms scheduling allowance), plus 1 s stall deadline for the connected reader; slow reader gets every byte across multiple deadlines |

Scenario 7 waits for eight queued chunks without reading the stream, then times
process disappearance and admission independently. Disconnect and shutdown
use a 30 s stall deadline so a watchdog cannot mask a failed stop. The shutdown
probe shares the semaphore but has no shutdown coordinator: ordinary requests
are rejected once shutdown begins. The body stays connected through both checks
unless the scenario explicitly drops it. The slow control allows 30 s to drain.

Each row maps to a `mariner-chaos` module of the same name under
`crates/mariner-chaos/src/scenarios/`. The operator binary and the ignored
tests call the same functions, so `cargo run` and `scripts/chaos.sh` can never
drift apart.

### Why these faults

- The shutdown scenario exercises the real `ShutdownCoordinator` watcher registered by
  `TranscodeService::with_shutdown` and the shared
  `mariner_media::process::stop_child` contract (`SIGTERM` → bounded
  `SIGKILL` → bounded reap).
- The remux scenarios exercise the remux failure contract that the streaming decision
  layer depends on: a tombstone routes the item to the transcode fallback
  instead of respawning a doomed remux on every play.
- The stalled-reader scenario exercises the stream-then-finalize reader model. Each
  `GrowingRemux::into_stream` owns an independent file reader with a bounded
  channel; a stalled client exerts backpressure only on its own task.
- The write-burst scenario exercises ADR-103's bounded write lanes directly.
- The disconnect scenario exercises the direct-transcode disconnect path: the HTTP response
  stream owns the `TranscodeSession`, so dropping it is exactly what a client
  disconnect does.

## Full failure matrix: what still needs FUSE, hardware, or a real deployment

These are deliberately **not** faked here. A harness that pretends to exercise
them would give false confidence; they are release-gate or hardware-lab work.

| Area | Fault | Why it cannot be deterministic in this harness | Where it is covered / next step |
|------|-------|-----------------------------------------------|---------------------------------|
| Hung mount | A directory syscall or child process blocked in uninterruptible `D` state on a dead NFS/SMB mount | Requires a FUSE or network block device and usually root; the kernel cannot be made to block on a normal tempdir | `stop_child` unit tests prove the *bounded outcome* (`Unreaped`) with a 1 ms kill window; the acceptance gate remains a FUSE-based hung mount with the rest of the server responsive |
| Real network partition | SMB/NFS connection drops mid-segment, TCP reset during HLS/remux | Needs a network namespace/root and a real file server; the harness has no network dependency by design | Run on a self-hosted lab host with a controllable firewall / `iptables` namespace |
| Read-only media | EROFS on the source or cache volume, full disk (`ENOSPC`) | `chmod` is not EROFS; a real read-only mount or a loopback/tmpfs quota needs root | ADR-105's `0o555` library-root test covers accidental writes; add a loopback-mounted read-only library for the release run |
| Hung/vanished real FFmpeg | A real ffmpeg blocked on a broken decoder, GPU driver reset, or NAS read | Fake shell scripts cannot reproduce codec/driver/kernel behaviour | The bundled-artifact release run (real ffmpeg 9.0.1) plus the hardware validation matrix in the internal QA records |
| Hardware codec failure | NVENC/VAAPI/QSV probe succeeds but the session fails at spawn | Needs a GPU and vendor driver | Run the real hardware ladder on the reference box; the software fallback itself is unit-tested |
| Real client disconnect | Browser tab close / TV app kill mid-segment | The route's drop path is what the disconnect scenario covers; a real TCP half-close belongs to the HTTP layer | Browser and device matrix in the internal QA records |
| Process crash / power loss | `kill -9` of the whole server, abrupt power-off | Crash-only startup reconciliation covers the database and startup sweeps, not streaming faults | Startup reconciliation tests and the recovery drill |
| Source replacement | File rewritten in place with a different mtime/size while a session runs | The unlink scenario covers disappearance; replacement is an HLS `SourceIdentity` fingerprint decision | Already unit-tested in `hls/lifecycle.rs`; add a FUSE/inotify lab case if needed |
| Memory pressure / cgroup OOM | The kernel starts reclaiming or OOM-killing the process | Needs cgroup limits and root | Self-hosted cgroup run: constrain memory, replay the disconnect and write-burst scenarios |
| Clock jumps / suspend | `CLOCK_MONOTONIC` jumps, laptop suspend during playback | Needs privileged time control | Manual lab check; the code uses `Instant`/monotonic deadlines wherever it matters |

## Scheduled policy

- **Not in `.github/workflows/ci.yml` and not in `scripts/verify.sh`.**
  `bash scripts/verify.sh --all` compiles the crate (clippy/tests) but does not
  execute the ignored scenarios; a PR cannot be blocked by a flaky chaos run.
- Cadence: `.github/workflows/fuzz-chaos.yml` runs `bash scripts/chaos.sh`
  nightly at 03:17 UTC and on `workflow_dispatch`, on a GitHub-hosted
  `ubuntu-latest` runner (it provides `/proc`, `/bin/sh`, `sleep`, and enough
  pids for 20 fake children; no GPU, no NAS). On failure or cancellation the
  runner uploads the chaos log as a workflow artifact. Also run it manually
  before a release tag and after a lifecycle change (shutdown, remux, HLS
  session, write actor).
- Keep the full FUSE/hardware partition of the matrix on the hardware-lab
  cadence, not on every nightly.

## Harness design notes

- **No production edits.** The crate consumes `mariner-core` and `mariner-db`
  only; no service, API, config, or schema behaviour changed.
- **Bounded resources.** Fixed scenario count, fixed 20-disconnect burst, a
  fixed 9,000-command write burst (bounded lane capacity is 8,192), and
  per-step timeouts. Nothing loops until the machine dies.
- **No blind process killing.** Pids come from `TranscodeSession::pid`, the
  remux child's own pid file, or `tokio::process::Child::id`; the harness only
  signals those pids. Fake scripts use `exec sleep` where a grandchild would
  muddy the "no orphan" assertion.
- **Linux-only.** The fake-executable fixture and `/proc/self/fd` checks
  assume Linux, matching the project's target platform.
- **Extending it.** Add a `scenarios/<name>.rs` with `pub async fn run`,
  register it in `scenarios::all`, and add an ignored test in
  `crates/mariner-chaos/tests/scenarios.rs`. Keep every assertion bounded and
  every child tracked by pid.
