---
date: 2026-05-12
type: architecture
category: architecture
status: active
tags: [auth, session, opaque-token, canonical]
title: Session Authentication v2 — HttpOnly Opaque Session Tokens
---

# Session Authentication v2 — HttpOnly Opaque Session Tokens

Opaque 256-bit session tokens stored in HttpOnly, SameSite=Lax cookies backed by server-side revocation in `src/auth.py` (`validate_session`, `revoke_session`).
Replaces [[auth-session-v1]] after instant logout requirements were enforced.

See also [[rate-limiting-v2]] for gateway enforcement bounds.
