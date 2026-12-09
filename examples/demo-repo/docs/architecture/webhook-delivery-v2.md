---
date: 2026-06-05
type: architecture
category: architecture
status: active
tags: [webhooks, outbox, retries, canonical]
title: Webhook Delivery v2 — Outbox Queue & Exponential Backoff
---

# Webhook Delivery v2 — Outbox Queue & Exponential Backoff

Durable outbox queue in `src/webhooks.ts` (`enqueueWebhook`, `dispatchWithBackoff`) decodes HMAC signatures via `src/crypto.py` (`sign_payload`).
Replaces synchronous inline webhook dispatch from [[webhook-delivery-v1]].
Links checkout completion from [[auth-session-v2]] to asynchronous event consumers.
