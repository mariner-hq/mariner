---
name: Bug report
about: Something is broken
title: ''
labels: bug
assignees: ''
---

## Description

<!-- What happened, and what did you expect to happen instead? -->

## Reproduction steps

1. …
2. …
3. …

## Environment

- **Deployment:** Docker / single binary / `cargo run` (from source)
- **Version or commit:** `mariner --version` output or git commit hash
- **Config surface used:** which `[server]`, `[database]`, `[hls]`, `[subtitles]`,
  `[providers]`, … sections are relevant (redact secrets)

## Logs

<!-- Server logs, ideally with the `x-request-id` from the failing request so
the request span can be correlated. If the server is in JSON log mode, paste
the relevant lines as-is. -->

## Related task / route

<!-- The `/api/v1/…` endpoint(s) involved, and the MAR-### task if this
regresses a known feature. -->
