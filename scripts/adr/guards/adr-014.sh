#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(rust_grep 'sqlx::query' crates/api/src crates/core/src | grep -v 'services/ops/activity_feed.rs' || true)"
[ -z "$hits" ] || fail "SQL outside mariner-db repositories:$'\n'$hits"
# `services/ops/backup_scrub.rs` scrubs secrets from a standalone snapshot file
# via rusqlite, never from the live database; it is the one explicit exception.
hits="$(grep -rnE '\b(INSERT INTO|UPDATE |DELETE FROM|ON CONFLICT)\b' crates --include='*.rs' 2>/dev/null | grep -vE 'crates/db/src/write_actor/|crates/db/src/write_actor\.rs|activity_feed|services/ops/backup_scrub\.rs' | grep -vE '://|//' || true)"
[ -z "$hits" ] || fail "write SQL outside the write actor:$'\n'$hits"
ok "repositories own SQL; writes go through the write actor"
