#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rniE 'AUTOINCREMENT|INTEGER[[:space:]]+PRIMARY[[:space:]]+KEY' migrations | grep -v -- '--' || true)"
[ -z "$hits" ] || fail "numeric/autoincrement primary keys are banned:$'\n'$hits"

python3 - <<'PY'
import re, sys
from pathlib import Path
bad = []
for path in sorted(Path("migrations").glob("*.sql")):
    sql = path.read_text()
    for match in re.finditer(r"CREATE\s+TABLE(?:\s+IF\s+NOT\s+EXISTS)?\s+(\w+)\s*\((.*?)\)\s*(?:WITHOUT\s+ROWID\s*)?;", sql, re.S | re.I):
        table, body = match.group(1), match.group(2)
        if table == "playback_sync" and not re.search(
            r"PRIMARY\s+KEY\s*\(\s*user_id\s*,\s*media_item_id\s*\)", body, re.I
        ):
            bad.append(f"{path.name}: playback_sync must be keyed by viewer and item")
        if re.search(r"PRIMARY\s+KEY", body, re.I):
            continue
        bad.append(f"{path.name}: table `{table}` has no PRIMARY KEY")
if bad:
    for line in bad:
        print("ERROR: " + line, file=sys.stderr)
    sys.exit(1)
PY

grep -q 'id_type!' crates/types/src/domain.rs || fail "id newtypes must use the id_type! macro"
hits="$(rust_grep 'Uuid::new_v4\(\)' crates/types/src/domain.rs)"
[ -z "$hits" ] || fail "entity ids must be v7, not v4:$'\n'$hits"
ok "UUID v7 ids, TEXT/composite primary keys, no autoincrement"
