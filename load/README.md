# Mariner load harness (T8)

Operator/RC tool that drives a **running** Mariner instance over HTTP and
measures the real playback/read paths: direct play, remux, HLS, seeks, browse,
search, and job admission.

It is deliberately **not** a CI gate. Nothing here is wired into
`scripts/verify.sh`, GitHub Actions, or the Cargo workspace.

> **Safety, read this first.**
> Never point the harness at an instance you do not own. A run consumes CPU,
> disk I/O, HLS/remux slots, and open sockets. `jobs` / `mixed` with
> `jobRequests > 0` additionally creates real prepared downloads on the
> server and can fill its disk. The harness refuses non-loopback targets
> unless you pass `--allow-remote` (or `safety.allowRemote=true`), and refuses
> write scenarios unless you pass `--allow-writes`.

---

## Contents

| Path | What |
|---|---|
| `run.mjs` | CLI entry point (`node load/run.mjs <command>`) |
| `config.example.json` | Reference config (local x86_64) |
| `config.arm64.example.json` | Low-power / arm64 profile |
| `src/` | HTTP client, discovery, metrics, report, scenarios |
| `test/` | Pure-function + mock-server integration tests |
| `results/` | Generated JSON/CSV artifacts (gitignored) |

Zero npm dependencies: the harness uses Node's `node:http` / `node:https`
only. Node **20 or newer** (tested on Node 26).

### Why a Node client instead of k6

k6 is a good fit for HTTP load, but it would add an external binary to every
operator machine and its JS runtime cannot reuse Node's stdlib. This harness is
a few hundred lines of plain Node: keep-alive pooling, precise TTFB capture,
capped body reads, deterministic seeds, and JSON/CSV artifacts with no install
step. The scenarios are ordinary HTTP calls, so porting them to k6 later is
mechanical; the artifact/threshold contract in this directory is the supported
path today.

---

## 1. Prerequisites

- A running Mariner with a **populated, scanned, probed** library. Remux and
  HLS targets are classified from `GET /items/{id}/technical-info`; unprobed
  items fall back to direct play only.
- `ffmpeg` + `ffprobe` available to the Mariner process for HLS/remux.
- A user that can log in. Admin is recommended: it unlocks settings-based
  session-cap discovery and admin queue summaries. A standard user still lists
  their granted libraries and can run every read scenario.
- Node 20+ on the load-generator machine.

### Reference compose

From the repo root:

```sh
# Compose mounts ./mariner.toml and ./data; create them first.
cp mariner.toml.example mariner.toml    # adjust [libraries] / [server]
mkdir -p data

docker compose up -d --build

# First boot only: create the admin account (201 Created).
curl -sS -X POST http://127.0.0.1:7797/api/v1/auth/register \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"change-me-please"}'

# Confirm DB + ffmpeg readiness before generating load.
curl -sS http://127.0.0.1:7797/api/v1/health/ready
```

Point `MARINER_LIBRARIES` in `docker-compose.yml` at media you own, let the
initial scan finish, and confirm items appear (`GET /api/v1/libraries` or the
web UI). The reference compose mounts media read-only and keeps data in
`./data`.

If you want HLS/remux concurrency above the defaults, raise the server caps
for the test instance (never on a shared instance):

```sh
MARINER_HLS__MAX_CONCURRENT_SESSIONS=2
MARINER_HLS__MAX_SESSIONS_PER_USER=1
MARINER_REMUX__MAX_CONCURRENT=2
```

---

## 2. Configure

```sh
cp load/config.example.json load/config.json
$EDITOR load/config.json       # baseUrl + credentials + thresholds
```

`load/config.json` is gitignored. Credentials may instead come from
environment variables (they take precedence over the file):

```sh
export MARINER_LOAD_BASE_URL=http://127.0.0.1:7797
export MARINER_LOAD_USERNAME=admin
export MARINER_LOAD_PASSWORD='…'
```

Then validate targets *without* generating load:

```sh
node load/run.mjs discover --config load/config.json
node load/run.mjs mixed    --config load/config.json --dry-run
```

`discover` prints the libraries, the discovered target pools, the first few
items in each, and the effective session caps.

### Key config fields

| Field | Meaning |
|---|---|
| `baseUrl` | Origin only (`http://host:port`), no path |
| `credentials` | Login for the load user |
| `safety.allowRemote` | Permit a non-loopback target (default false) |
| `safety.allowWriteScenarios` | Permit `jobs` (default false) |
| `discovery.libraryTypes` | Library types scanned (`movie`, `tv`, `music`) |
| `discovery.maxItemsPerLibrary` | Flattened-item cap per library |
| `discovery.probeItems` | How many items to probe for remux/HLS classification |
| `discovery.minHlsHeight` | Minimum source height for HLS targets (default 480) |
| `items.direct/remux/hls/detail` | Optional explicit item-id overrides |
| `stream.rangeBytes` | Bytes per direct/remux Range read |
| `stream.hls.*` | Playlist poll interval, master wait, busy retry, variant index |
| `sessionCaps.*` | Fallback caps when the caller is not admin |
| `thresholds.*` | p50/p95/p99 TTFB, error rate, minimum request count |
| `scenarios.<name>` | Per-scenario timing/concurrency |

`items.*` overrides replace the auto-discovered pool for that category. This
is useful for repeatable runs against a known library.

---

## 3. Run

All commands accept `--config`, `--duration`, `--seed`, `--out`,
`--no-thresholds`, `--verbose`. Run from the repo root so the default
`load/results` artifact path lands in the tree.

```sh
node load/run.mjs health   --config load/config.json
node load/run.mjs discover --config load/config.json

node load/run.mjs direct   --config load/config.json
node load/run.mjs remux    --config load/config.json
node load/run.mjs hls      --config load/config.json
node load/run.mjs seek     --config load/config.json
node load/run.mjs browse   --config load/config.json
node load/run.mjs search   --config load/config.json

# Writes: creates real download jobs. Only against your own instance.
node load/run.mjs jobs --config load/config.json --allow-writes --cleanup

# Everything read-only at once, with thresholds. This is the RC profile.
node load/run.mjs mixed --config load/config.json
```

Common overrides:

```sh
node load/run.mjs direct --config load/config.json --sessions 16 --duration 120
node load/run.mjs seek   --config load/config.json --workers 16
node load/run.mjs jobs   --config load/config.json --allow-writes --requests 50
```

`--dry-run` works on any scenario: it performs login/discovery, prints the
targets and caps, and exits without sending load.

### What each scenario drives

| Scenario | Requests |
|---|---|
| `direct` | `GET /api/v1/items/{id}/stream` with `Range`, N concurrent sessions |
| `remux` | `GET /items/{id}/stream?container=mp4&video_codec=…&audio_codec=…`; HEAD state probe + Range reads |
| `hls` | `GET /items/{id}/hls` → master/variant playlists → `.ts` segments → `DELETE /api/v1/hls/{id}` |
| `seek` | random-offset Range reads + short HLS sessions started at random `start_seconds` |
| `browse` | `GET /home`, `POST /browse`, `POST /browse/favorites`, `GET /libraries/{id}/items`, `GET /items/{id}`, `GET /continue-watching`, `GET /genres`, `GET /people`, `GET /search` |
| `search` | `GET /api/v1/search?q=…` cycling configured terms |
| `jobs` | `POST /api/v1/items/{id}/download` burst, `GET /admin/jobs/summary` polling, `GET /downloads`, optional `DELETE /downloads/{id}` |
| `mixed` | direct + remux + HLS + seek + browse + search concurrently; jobs only when `mixed.jobRequests > 0` and writes are allowed |

Preflight (`login`, discovery, technical-info probes, cap reads) is excluded
from scenario latency/error statistics; it is recorded in the summary only as
target counts.

### Session caps

The harness **respects the server's caps**:

- HLS sessions = `min(requested, hls.max_concurrent_sessions, hls.max_sessions_per_user)`.
- Remux sessions = `min(requested, remux.max_concurrent)`.
- Direct play has no server cap.

Admin runs read the caps from `GET /api/v1/settings`; standard-user runs use
`sessionCaps` from the config, falling back to the documented defaults
(`hls: 1/1`, `remux: 2`). The summary records the effective caps and their
source. A `503 Busy` on HLS start is counted as **saturation**, not an error,
and the harness retries within `masterTimeoutMs`.

---

## 4. Reading the summary

Each run writes `load/results/<run-id>.json` and `.csv` and prints a table.

- **Latency** is time-to-first-byte (response headers). **Total** is the full
  body read time; it also appears in JSON/CSV.
- **`errors`** counts network failures and unexpected statuses. Statuses the
  scenario expects in saturation (`503` for HLS start, `409/413/429/507` for
  downloads) are counted in **`saturated`** and excluded from `errorRate`.
- **`statuses`** is the raw status histogram, so a run that is mostly 503s is
  visible even when the formal error rate is low.
- `passed` is true only when every configured threshold passes and no
  sub-scenario failed.
- Exit codes: `0` pass, `1` threshold breach / mid-run failure, `2` could not
  run (config, safety, login, discovery, no targets).

The JSON artifact records:

- exact command line (`run.command`), working directory, Node/platform/CPU
  model/memory
- config path + SHA-256 of the raw config file, seeded PRNG seed
- target counts, effective session caps and their source
- per-op and per-scenario request counts, status/error breakdowns, latency
  percentiles
- notes (clamps, busy retries, queue depth) and the API-gap list
- `thresholds.checks` with actual/limit/pass per check

To compare runs: same config file (same hash), same seed, same library
contents, same duration. Different hardware should change the expected
thresholds, not the script.

CSV columns: `scenario,op,requests,ok,expected,errors,errorRate,saturated,
p50Ms,p95Ms,p99Ms,meanMs,maxMs,totalP50Ms,totalP95Ms,totalP99Ms,bytes`.

---

## 5. arm64 / low-power profile

`config.arm64.example.json` is the same harness with lowered concurrency,
larger HLS poll intervals, and relaxed thresholds.

Reference target: **Raspberry Pi 5 (8 GB), 4× Cortex-A76, NVMe storage, no
hardware encoder**, Mariner + ffmpeg software transcoding in Docker. On that
class of box expect direct play/remux to stay cheap while HLS is CPU-bound:
one 1080p software transcode may not keep real-time, so start from a 720p
source or a single 480p tier and treat HLS p95 as a capacity signal rather
than a latency target.

```sh
cp load/config.arm64.example.json load/config.arm64.json
$EDITOR load/config.arm64.json
node load/run.mjs mixed --config load/config.arm64.json
```

Keep `sessions` at 1 to 2 and `probeItems` low; the Pi is also the server under
test. Record the hardware in the run notes (the summary already captures CPU
model, core count, and memory).

---

## 6. API gaps

The harness does **not** invent endpoints. Where the API lacks something, the
workaround and the gap are recorded in every summary artifact:

1. **No active-session/slot endpoint.** HLS/remux slot usage is only visible
   indirectly (`503 Busy`), so caps are read from `GET /settings` (admin) or
   configured manually.
2. **No generic job-enqueue endpoint.** The burst uses the supported
   `POST /items/{id}/download`. Scans are admin-only per library and are not
   automated here.
3. **Settings are admin-only.** Standard-user runs must set `sessionCaps`.
4. **Listings expose no container/codec fields.** Discovery probes
   `GET /items/{id}/technical-info` for a bounded number of items.
5. **No remux-cache state endpoint.** Chunked `200` (growing) and `206`
   (finalized) are both accepted.

Targets that cannot be found are reported, not faked:

- No remuxable item → `remux` exits with a clear message (needs a probed
  matroska/webm/avi/flv source with h264+aac/mp3, hevc+aac, or av1/vp9+opus).
- No probed HLS item → `hls` exits with the `minHlsHeight` explanation.
- No probed item → `jobs` exits with the "probe first" explanation.

---

## 7. Verify the harness itself

```sh
cd load
node check.mjs     # node --check over every module
node --test test/  # pure + mock-server integration tests
```

Both run without a Mariner instance. The integration test starts a local mock
HTTP server and exercises login → discovery → direct/remux/HLS metrics; it does
not touch the real server.
