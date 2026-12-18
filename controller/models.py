"""Request / response schemas (framework-agnostic dict builders)."""

import uuid
from typing import Any


def command_payload(action: str, **fields: Any) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "type": "command",
        "id": uuid.uuid4().hex,
        "action": action,
        "version": "1",
    }
    payload.update(fields)
    return payload
