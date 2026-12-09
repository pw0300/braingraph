---
date: 2026-02-01
type: architecture
category: architecture
status: superseded
superseded_by: [[docs/architecture/auth-session-v2]]
tags: [auth, session, jwt, legacy]
title: Session Authentication v1 — Stateless JWT Bearer Tokens
---

# Session Authentication v1 — Stateless JWT Bearer Tokens

Stateless JWT authentication with long-lived bearer tokens stored in browser localStorage.
Tokens expire after 24 hours with no server-side revocation table.

Legacy auth middleware validates HS256 JWT bearer signatures inline.
