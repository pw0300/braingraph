---
date: 2026-05-20
type: architecture
category: architecture
status: active
tags: [gateway, rate-limit, token-bucket, canonical]
title: Rate Limiting v2 — Edge Token Bucket with Async Sync
---

# Rate Limiting v2 — Edge Token Bucket with Async Sync

In-process edge token bucket implemented in `src/limiter.rs` (`TokenBucket`, `check_quota`), synchronized asynchronously every 5 seconds with Redis.
Supersedes [[rate-limiting-v1]] to eliminate 38ms tail-latency spikes documented in [[decision-traces]].
