---
date: 2026-03-01
type: architecture
category: architecture
status: superseded
superseded_by: [[docs/architecture/webhook-delivery-v2]]
tags: [webhooks, delivery, legacy]
title: Webhook Delivery v1 — Inline Synchronous HTTP POST
---

# Webhook Delivery v1 — Inline Synchronous HTTP POST

API handlers dispatch outbound webhook POST payloads inline during the checkout request lifecycle.
Blocked threads whenever customer webhook receivers timed out.
