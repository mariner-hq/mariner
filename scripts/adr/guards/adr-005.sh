#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q 'pub trait MatchProvider' crates/providers/src/traits.rs || fail "MatchProvider trait missing"
grep -q 'pub trait FieldEnricher' crates/providers/src/traits.rs || fail "FieldEnricher trait missing"
for f in crates/providers/src/providers/{tmdb,tvdb,tvmaze,musicbrainz,itunes,wikipedia}.rs; do
  grep -qE 'impl (MatchProvider|FieldEnricher|ArtworkFetcher) for' "$f" || fail "$f does not implement a provider trait"
done
hits="$(rust_grep 'crate::providers::(tmdb|tvdb|tvmaze|musicbrainz|itunes)' crates/core/src)"
[ -z "$hits" ] || fail "core must not import concrete providers:$'\n'$hits"
ok "providers implement the shared traits; core stays provider-agnostic"
