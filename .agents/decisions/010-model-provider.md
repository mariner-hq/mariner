---
id: 010
title: "Model provider"
area: process
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-010: Model provider

## Rule

DeepSeek via an OpenAI-compatible endpoint. `deepseek-v4-flash` is the
default model for routine tasks; `deepseek-v4-pro` is reserved for
architecturally tricky work (streaming protocol design, the transcoding
pipeline, subtitle sync logic). The model choice is a local convention,
not a hard dependency -- swap the endpoint and model name in whatever
tool you use to interact with the project.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
