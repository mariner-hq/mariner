#!/usr/bin/env python3
"""Build and verify the synthetic cross-version upgrade fixtures.

The fixtures are tiny, fully synthetic SQLite databases that record the schema
and migration ledger of a released Mariner version. The current binary's
migrations run against a copy in the upgrade gate; no real user data is ever
used.

Manifest: crates/db/tests/fixtures/upgrade/manifest.json

Usage:
  python3 scripts/build-upgrade-fixtures.py --record-tag v0.1.0
  python3 scripts/build-upgrade-fixtures.py --record-release v0.4.0
  python3 scripts/build-upgrade-fixtures.py --check

  --record-tag TAG      Add a released tag from git. If the tag's migration
                        set matches an existing fixture, map the tag to that
                        fixture instead of duplicating a database.
  --record-release TAG  Add an upcoming release from the working tree's
                        migrations (run before creating the release tag).
  --check               Validate the manifest, fixture files, and (when git
                        tags are available) that every release tag is covered.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sqlite3
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MIGRATIONS_DIR = ROOT / "migrations"
FIXTURES_DIR = ROOT / "crates" / "db" / "tests" / "fixtures" / "upgrade"
MANIFEST = FIXTURES_DIR / "manifest.json"
SEED_VERSION = 1
SYNTH_T = 1767225600
RELEASE_TAG_RE = re.compile(r"^v\d+\.\d+\.\d+$")

SEED_SQL = f"""
PRAGMA foreign_keys = ON;

INSERT INTO users
  (id, username, password_hash, display_name, is_admin, created_at, updated_at,
   pin_failed_attempts, pin_locked_until)
VALUES
  ('11111111-1111-7111-8111-000000000101', 'synthetic-admin',
   'synthetic-not-a-real-hash', 'Synthetic Admin', 1, {SYNTH_T}, {SYNTH_T}, 0, NULL),
  ('11111111-1111-7111-8111-000000000102', 'synthetic-viewer',
   'synthetic-not-a-real-hash', 'Synthetic Viewer', 0, {SYNTH_T}, {SYNTH_T}, 0, NULL);

INSERT INTO profiles
  (id, user_id, display_name, kind, created_at, updated_at)
VALUES
  ('11111111-1111-7111-8111-000000000201',
   '11111111-1111-7111-8111-000000000101', 'Synthetic Admin', 'standard',
   {SYNTH_T}, {SYNTH_T}),
  ('11111111-1111-7111-8111-000000000202',
   '11111111-1111-7111-8111-000000000102', 'Synthetic Viewer', 'standard',
   {SYNTH_T}, {SYNTH_T});

INSERT INTO libraries
  (id, name, type, created_at, updated_at, path)
VALUES
  ('11111111-1111-7111-8111-000000000001', 'Synthetic Movies', 'movie',
   {SYNTH_T}, {SYNTH_T}, '/synthetic/movies'),
  ('11111111-1111-7111-8111-000000000002', 'Synthetic Shows', 'tv',
   {SYNTH_T}, {SYNTH_T}, '/synthetic/shows');

INSERT INTO user_libraries (user_id, library_id)
VALUES
  ('11111111-1111-7111-8111-000000000101',
   '11111111-1111-7111-8111-000000000001'),
  ('11111111-1111-7111-8111-000000000102',
   '11111111-1111-7111-8111-000000000001');

INSERT INTO tv_shows
  (id, library_id, title, provider_id, provider, created_at, updated_at,
   overview, year)
VALUES
  ('11111111-1111-7111-8111-000000000401',
   '11111111-1111-7111-8111-000000000002', 'Synthetic Show', '9001', 'tmdb',
   {SYNTH_T}, {SYNTH_T}, 'Synthetic show overview', 2026);

INSERT INTO tv_seasons
  (id, show_id, season_number, provider_id, created_at, updated_at, name)
VALUES
  ('11111111-1111-7111-8111-000000000402',
   '11111111-1111-7111-8111-000000000401', 1, '9002',
   {SYNTH_T}, {SYNTH_T}, 'Season 1');

INSERT INTO media_items
  (id, library_id, path, size, mtime, created_at, updated_at, season_id,
   episode_number)
VALUES
  ('11111111-1111-7111-8111-000000000301',
   '11111111-1111-7111-8111-000000000001',
   '/synthetic/movies/synthetic_movie.mkv', 1073741824, {SYNTH_T},
   {SYNTH_T}, {SYNTH_T}, NULL, NULL),
  ('11111111-1111-7111-8111-000000000302',
   '11111111-1111-7111-8111-000000000002',
   '/synthetic/shows/synthetic_show_s01e01.mkv', 536870912, {SYNTH_T},
   {SYNTH_T}, {SYNTH_T}, '11111111-1111-7111-8111-000000000402', 1);

INSERT INTO media_metadata
  (id, media_item_id, title, year, runtime, overview, provider, provider_id,
   created_at, updated_at, original_language, mariner_score,
   mariner_popularity)
VALUES
  ('11111111-1111-7111-8111-000000000501',
   '11111111-1111-7111-8111-000000000301', 'Synthetic Movie', 2026, 120,
   'Synthetic movie overview', 'tmdb', '9001', {SYNTH_T}, {SYNTH_T}, 'en',
   7.5, 10.0),
  ('11111111-1111-7111-8111-000000000502',
   '11111111-1111-7111-8111-000000000302', 'Synthetic Episode', 2026, 45,
   'Synthetic episode overview', 'tmdb', '9002', {SYNTH_T}, {SYNTH_T}, 'en',
   7.5, 10.0);

INSERT INTO media_technical_info
  (id, media_item_id, container, video_codec, audio_codec, resolution_width,
   resolution_height, duration_seconds, created_at, updated_at, video_profile,
   video_pix_fmt, color_transfer, audio_channels, audio_sample_rate,
   video_frame_rate)
VALUES
  ('11111111-1111-7111-8111-000000000601',
   '11111111-1111-7111-8111-000000000301', 'mkv', 'h264', 'aac', 1920, 1080,
   7200.0, {SYNTH_T}, {SYNTH_T}, 'High', 'yuv420p', 'bt709', 2, 48000, 23.976);

INSERT INTO media_audio_tracks
  (id, media_item_id, track_index, codec, language, channels, created_at)
VALUES
  ('11111111-1111-7111-8111-000000000701',
   '11111111-1111-7111-8111-000000000301', 0, 'aac', 'eng', 2, {SYNTH_T});

INSERT INTO subtitles
  (id, media_item_id, language, title, format, source, forced, is_default,
   hearing_impaired, track_index, file_path, created_at, updated_at)
VALUES
  ('11111111-1111-7111-8111-000000000801',
   '11111111-1111-7111-8111-000000000301', 'eng', 'English', 'srt', 'external',
   0, 1, 0, NULL, '/synthetic/movies/synthetic_movie.en.srt', {SYNTH_T}, {SYNTH_T});

INSERT INTO media_markers
  (id, media_item_id, kind, start_seconds, end_seconds, source, confidence,
   created_at, updated_at, detection_method, title)
VALUES
  ('11111111-1111-7111-8111-000000000901',
   '11111111-1111-7111-8111-000000000302', 'intro', 10.0, 40.0, 'detection',
   0.9, {SYNTH_T}, {SYNTH_T}, 'audio', 'Synthetic Intro'),
  ('11111111-1111-7111-8111-000000000902',
   '11111111-1111-7111-8111-000000000302', 'credits', 1200.0, 1290.0,
   'detection', 0.9, {SYNTH_T}, {SYNTH_T}, 'audio', 'Synthetic Credits');

INSERT INTO marker_analysis
  (show_id, season_id, status, episode_set_hash, episode_count,
   algorithm_version, intro_found, credits_found, attempt_count, analyzed_at,
   created_at, updated_at)
VALUES
  ('11111111-1111-7111-8111-000000000401',
   '11111111-1111-7111-8111-000000000402', 'completed', 'synthetic-hash', 1,
   1, 1, 1, 1, {SYNTH_T}, {SYNTH_T}, {SYNTH_T});

INSERT INTO trickplay_data
  (id, media_item_id, frame_count, interval_seconds, thumb_width, thumb_height,
   tile_columns, tile_rows, sprite_path, manifest_json, source_mtime,
   created_at, updated_at)
VALUES
  ('11111111-1111-7111-8111-000000001001',
   '11111111-1111-7111-8111-000000000302', 10, 10, 160, 90, 5, 2,
   '/synthetic/trickplay/sprite.jpg', '{{"synthetic":true}}', {SYNTH_T},
   {SYNTH_T}, {SYNTH_T});

INSERT INTO playback_state
  (id, user_id, media_item_id, position_seconds, duration_seconds, completed,
   created_at, updated_at, play_count)
VALUES
  ('11111111-1111-7111-8111-000000001101',
   '11111111-1111-7111-8111-000000000102',
   '11111111-1111-7111-8111-000000000301', 42.5, 7200.0, 0,
   {SYNTH_T}, {SYNTH_T}, 1);

INSERT INTO user_favorites (id, user_id, media_item_id, created_at)
VALUES
  ('11111111-1111-7111-8111-000000001201',
   '11111111-1111-7111-8111-000000000102',
   '11111111-1111-7111-8111-000000000301', {SYNTH_T});

INSERT INTO app_settings (key, value, updated_at)
VALUES
  ('auth.session_expiry_hours', '24', {SYNTH_T}),
  ('server.name', '"Synthetic Server"', {SYNTH_T});
"""


def release_sort_key(tag: str):
    return tuple(int(part) for part in tag.lstrip("v").split("."))


def run_git(*args: str) -> bytes:
    result = subprocess.run(
        ["git", "-C", str(ROOT), *args],
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if result.returncode != 0:
        raise SystemExit(
            f"ERROR: git {' '.join(args)} failed: "
            f"{result.stderr.decode('utf-8', 'replace').strip()}"
        )
    return result.stdout


def migrations_from_tag(tag: str):
    listing = run_git("ls-tree", "-r", "--name-only", tag, "migrations").decode().splitlines()
    files = sorted(
        name for name in listing if name.startswith("migrations/") and name.endswith(".sql")
        and "/" not in name[len("migrations/"):]
    )
    if not files:
        raise SystemExit(f"ERROR: tag {tag} has no migrations/*.sql files")
    out = []
    for path in files:
        out.append((Path(path).name, run_git("show", f"{tag}:{path}").decode("utf-8")))
    return out


def migrations_from_worktree():
    files = sorted(MIGRATIONS_DIR.glob("*.sql"))
    if not files:
        raise SystemExit("ERROR: migrations/ has no .sql files")
    # Read raw bytes and decode without newline translation so the SQLx
    # checksum matches `sqlx::migrate!` on every checkout (including CRLF).
    return [(path.name, path.read_bytes().decode("utf-8")) for path in files]


def migration_digest(migrations) -> str:
    digest = hashlib.sha256()
    for name, sql in migrations:
        digest.update(name.encode("utf-8"))
        digest.update(b"\0")
        digest.update(hashlib.sha256(sql.encode("utf-8")).digest())
    return digest.hexdigest()


def sqlx_description(name: str) -> str:
    stem = name[: -len(".sql")]
    _, description = stem.split("_", 1)
    return description.replace("_", " ")


def build_fixture(path: Path, migrations) -> None:
    if path.exists():
        path.unlink()
    conn = sqlite3.connect(path)
    try:
        conn.execute("PRAGMA journal_mode = DELETE")
        conn.execute(
            """
            CREATE TABLE _sqlx_migrations (
                version BIGINT PRIMARY KEY,
                description TEXT NOT NULL,
                installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
                success BOOLEAN NOT NULL,
                checksum BLOB NOT NULL,
                execution_time BIGINT NOT NULL
            )
            """
        )
        for name, sql in migrations:
            version = int(name.split("_", 1)[0])
            conn.executescript(sql)
            conn.execute(
                "INSERT INTO _sqlx_migrations "
                "(version, description, success, checksum, execution_time) "
                "VALUES (?, ?, 1, ?, 0)",
                (
                    version,
                    sqlx_description(name),
                    hashlib.sha384(sql.encode("utf-8")).digest(),
                ),
            )
        conn.executescript(SEED_SQL)
        tables = {
            row[0]
            for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE type = 'table'"
            ).fetchall()
        }
        if "media_probe_state" in tables:
            conn.execute(
                "INSERT INTO media_probe_state "
                "(media_item_id, state, attempt_count, source_mtime, source_size, "
                " probe_version, checked_at, created_at, updated_at) "
                "VALUES (?, 'ok', 1, ?, 1073741824, 1, ?, ?, ?)",
                (
                    "11111111-1111-7111-8111-000000000301",
                    SYNTH_T,
                    SYNTH_T,
                    SYNTH_T,
                    SYNTH_T,
                ),
            )
        if "metadata_refresh_state" in tables:
            conn.execute(
                "INSERT INTO metadata_refresh_state "
                "(entity_type, entity_id, provider, provider_key, last_success_at, "
                " last_attempt_at, attempt_count, next_attempt_at, created_at, updated_at) "
                "VALUES ('movie', ?, 'tmdb', '9001', ?, ?, 1, ?, ?, ?)",
                (
                    "11111111-1111-7111-8111-000000000301",
                    SYNTH_T,
                    SYNTH_T,
                    SYNTH_T + 86400,
                    SYNTH_T,
                    SYNTH_T,
                ),
            )
        problems = conn.execute("PRAGMA foreign_key_check").fetchall()
        if problems:
            raise SystemExit(f"ERROR: fixture seed violates foreign keys: {problems}")
        conn.commit()
        conn.execute("VACUUM")
    finally:
        conn.close()
    for suffix in ("-wal", "-shm", "-journal"):
        sidecar = Path(str(path) + suffix)
        if sidecar.exists():
            sidecar.unlink()


def load_manifest():
    if not MANIFEST.is_file():
        return {"schema_version": 1, "fixtures": []}
    data = json.loads(MANIFEST.read_text(encoding="utf-8"))
    if data.get("schema_version") != 1:
        raise SystemExit("ERROR: unsupported fixture manifest schema_version")
    data.setdefault("fixtures", [])
    return data


def write_manifest(data) -> None:
    FIXTURES_DIR.mkdir(parents=True, exist_ok=True)
    for entry in data["fixtures"]:
        entry["tags"] = sorted(set(entry["tags"]), key=release_sort_key)
    data["fixtures"].sort(
        key=lambda entry: release_sort_key(entry["tags"][0])
    )
    MANIFEST.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def record(tag: str, migrations, fixture_stem: str, source: str) -> None:
    data = load_manifest()
    digest = migration_digest(migrations)
    existing = next(
        (entry for entry in data["fixtures"] if entry["migrations_sha256"] == digest),
        None,
    )
    if existing is not None:
        if tag not in existing["tags"]:
            existing["tags"].append(tag)
        write_manifest(data)
        print(
            f"OK - {tag} uses existing fixture {existing['file']} "
            f"(identical migration set, {len(migrations)} migrations)"
        )
        return

    if any(tag in entry["tags"] for entry in data["fixtures"]):
        raise SystemExit(
            f"ERROR: tag {tag} is already mapped to a fixture with a different "
            "migration digest; refusing to rewrite history"
        )
    FIXTURES_DIR.mkdir(parents=True, exist_ok=True)
    file_name = f"{fixture_stem}.db"
    build_fixture(FIXTURES_DIR / file_name, migrations)
    data["fixtures"].append(
        {
            "file": file_name,
            "tags": [tag],
            "migration_count": len(migrations),
            "migrations_sha256": digest,
            "seed_version": SEED_VERSION,
            "source": source,
            "note": "Synthetic data only; never derived from a production database.",
        }
    )
    write_manifest(data)
    print(f"OK - created {file_name} for {tag} ({len(migrations)} migrations)")


def check_manifest() -> int:
    data = load_manifest()
    problems = []
    seen_tags = {}
    for entry in data["fixtures"]:
        file = entry.get("file")
        path = FIXTURES_DIR / str(file)
        if not path.is_file():
            problems.append(f"missing fixture file: {path.relative_to(ROOT)}")
            continue
        if not entry.get("tags"):
            problems.append(f"{file}: no tags mapped")
        for tag in entry.get("tags", []):
            if tag in seen_tags:
                problems.append(f"tag {tag} mapped twice: {seen_tags[tag]} and {file}")
            seen_tags[tag] = file
        try:
            conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
            try:
                applied = conn.execute(
                    "SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1"
                ).fetchone()[0]
                quick = conn.execute("PRAGMA quick_check").fetchone()[0]
            finally:
                conn.close()
        except sqlite3.Error as exc:
            problems.append(f"{file}: not a readable fixture database ({exc})")
            continue
        if applied != entry.get("migration_count"):
            problems.append(
                f"{file}: manifest says {entry.get('migration_count')} migrations, "
                f"database has {applied}"
            )
        if quick != "ok":
            problems.append(f"{file}: quick_check returned {quick!r}")

    try:
        tags = run_git("tag", "-l", "v*").decode().splitlines()
    except SystemExit:
        tags = []
    release_tags = sorted(
        (tag.strip() for tag in tags if RELEASE_TAG_RE.match(tag.strip())),
        key=release_sort_key,
    )
    for tag in release_tags:
        if tag not in seen_tags:
            problems.append(
                f"released tag {tag} has no fixture mapping; run "
                f"python3 scripts/build-upgrade-fixtures.py --record-tag {tag}"
            )
    if problems:
        for problem in problems:
            print(f"ERROR: {problem}", file=sys.stderr)
        return 1
    print(
        f"OK - {len(data['fixtures'])} fixture(s) cover "
        f"{len(seen_tags)} release tag(s)"
        + (f" (git release tags checked: {len(release_tags)})" if release_tags else "")
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--record-tag", metavar="TAG")
    group.add_argument("--record-release", metavar="TAG")
    group.add_argument("--check", action="store_true")
    args = parser.parse_args()

    if args.check:
        return check_manifest()
    if args.record_tag:
        record(
            args.record_tag,
            migrations_from_tag(args.record_tag),
            args.record_tag,
            f"git tag {args.record_tag}",
        )
        return 0
    migrations = migrations_from_worktree()
    record(
        args.record_release,
        migrations,
        args.record_release,
        "working tree migrations (pre-tag)",
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
