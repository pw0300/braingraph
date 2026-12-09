import crypto


class SessionStore:
    def __init__(self) -> None:
        self._revoked: set[str] = set()

    def validate_session(self, token: str, signature: str, secret: str) -> bool:
        if token in self._revoked:
            return False
        return crypto.verify_signature(secret, token.encode("utf-8"), signature)

    def revoke_session(self, token: str) -> None:
        self._revoked.add(token)
