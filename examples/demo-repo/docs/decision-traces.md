---
date: 2026-06-15
type: decision-ledger
category: meta
status: active
tags: [decision-traces, architecture]
title: Decision Traces — Ideal vs. Real-Life Compromises
---

# Decision Traces — Contradictions vs. Facts & Ideal vs. Real-Life Compromises

> Every row preserves *why* a pragmatic compromise replaced an idealized design — and when to revisit it.

| Domain | Ideal / Initial Claim | Contradicting Fact / Constraint | Compromise Shipped | Re-eval Trigger | Sources |
|---|---|---|---|---|---|
| Rate Limiter | Per-request Redis Lua sliding-window counter across all POPs | Cross-region Redis RTT added 38ms tail latency on edge auth checks | Local in-memory token bucket + async 5s Redis quota sync | Regional Redis read replicas < 5ms p99 | [[rate-limiting-v2]] |
| Billing Pricing | Per-seat prorated usage billing from day one | Enterprise procurement teams demand predictable annual commit SKUs | Hybrid flat Starter tier ($49/mo) + annual seat bundles | Self-serve ARR exceeds $2M | [[billing-pricing-tier]] |
| Webhook Retries | Synchronous inline webhook delivery before HTTP 200 | Slow customer endpoints stalled worker threads during traffic spikes | Enqueue delivery jobs in SQLite outbox (`src/webhooks.ts`) with exponential backoff | Worker count > 50 or queue depth > 100k | [[webhook-delivery-v2]] |
