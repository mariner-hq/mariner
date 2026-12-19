#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(rust_grep 'sqlx::query' crates/api/src crates/core/src | grep -v 'services/ops/activity_feed.rs' || true)"
[ -z "$hits" ] || fail "SQL outside mariner-db repositories:$'\n'$hits"
# `services/ops/backup_scrub.rs` scrubs secrets from a standalone snapshot file
# via rusqlite, never from the live database; it is the one explicit exception.
# `_sqlx_migrations` is SQLx's own bookkeeping table: the migration runner in
# `crates/db/src/db.rs` may reconcile legacy checksum rows there before
# migrations run; it is not application data and never goes through the write
# actor. Keep this exemption file-scoped, like backup_scrub.rs above.
hits="$(grep -rnE '\b(INSERT INTO|UPDATE |DELETE FROM|ON CONFLICT)\b' crates --include='*.rs' 2>/dev/null | grep -vE 'crates/db/src/write_actor/|crates/db/src/write_actor\.rs|activity_feed|services/ops/backup_scrub\.rs' | grep -vE '://|//' | grep -vE '^crates/db/src/db\.rs:[0-9]+:.*_sqlx_migrations' || true)"
[ -z "$hits" ] || fail "write SQL outside the write actor:$'\n'$hits"
ok "repositories own SQL; writes go through the write actor"
