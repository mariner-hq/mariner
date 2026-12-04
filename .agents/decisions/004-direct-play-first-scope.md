---
id: 004
title: "Direct-play-first scope"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-004: Direct-play-first scope

## Rule

Phase 1 ships headless scanning + direct play only. No transcoding, no
hardware acceleration, no Live TV/DVR. Do not scope-creep a task into
Phase 2 territory without updating the task queue (the project tracker) first.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
