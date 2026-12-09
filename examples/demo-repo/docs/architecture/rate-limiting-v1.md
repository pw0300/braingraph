---
date: 2026-02-10
type: architecture
category: architecture
status: superseded
superseded_by: [[docs/architecture/rate-limiting-v2]]
tags: [gateway, rate-limit, redis, legacy]
title: Rate Limiting v1 — Central Synchronized Redis Gatekeeper
---

# Rate Limiting v1 — Central Synchronized Redis Gatekeeper

Every edge request synchronously executes a central Redis Lua sliding-window counter before routing upstream.
Fixed ceiling of 100 requests per minute across all API endpoints.
