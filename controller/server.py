"""FastAPI controller: HTTP in, MQTT out, ACK back.

The web UI is served from ./web so it can be expanded later without touching
the API layer.
"""

import base64
import logging
import os
import uuid
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Any

from fastapi import FastAPI, File, Form, HTTPException, UploadFile
from fastapi.responses import FileResponse
from fastapi.staticfiles import StaticFiles

from config import settings
from models import command_payload
from mqtt_service import service

logging.basicConfig(level=logging.INFO)
log = logging.getLogger("controller")
WEB_DIR = Path(__file__).parent / "web"


@asynccontextmanager
async def lifespan(app: FastAPI):
    service.start()
    yield
    service.stop()


app = FastAPI(title="RustDesk MQTT file controller", lifespan=lifespan)


def check_token(token: str) -> None:
    if settings.api_token and token != settings.api_token:
        raise HTTPException(401, "invalid token")


def dispatch(payload: dict[str, Any]) -> dict[str, Any]:
    try:
        return service.send_command(payload, settings.ack_timeout)
    except TimeoutError as exc:
        raise HTTPException(504, str(exc)) from exc
    except Exception as exc:
        log.exception("Failed to send command")
        raise HTTPException(502, f"MQTT error: {exc}") from exc


def require_ok(ack: dict[str, Any]) -> dict[str, Any]:
    if not ack.get("ok", False):
        raise HTTPException(400, f"device error: {ack.get('message', 'unknown')}")
    return ack


@app.get("/api/health")
async def health() -> dict[str, Any]:
    return {"ok": True, "mqtt_started": service.started, "broker": settings.broker}


@app.get("/api/devices")
async def devices() -> dict[str, Any]:
    return {"devices": dict(service.devices)}


@app.post("/api/command")
async def generic_command(
    action: str = Form(...),
    payload_json: str = Form("{}"),
    token: str = Form(""),
) -> dict[str, Any]:
    check_token(token)
    import json
    try:
        extra = json.loads(payload_json)
    except ValueError as exc:
        raise HTTPException(400, f"invalid payload_json: {exc}") from exc
    if not isinstance(extra, dict):
        raise HTTPException(400, "payload_json must be an object")
    ack = dispatch(command_payload(action, **extra))
    return require_ok(ack)


@app.post("/api/file/write")
async def write_file(
    path: str = Form(...),
    content: str = Form(""),
    encoding: str = Form("utf-8"),
    token: str = Form(""),
) -> dict[str, Any]:
    """Write a text file (e.g. XML) on the device."""
    check_token(token)
    data = content.encode(encoding)
    ack = dispatch(command_payload(
        "write_file", path=path, content_b64=base64.b64encode(data).decode("ascii")
    ))
    return require_ok(ack)


@app.post("/api/file/upload")
async def upload_file(
    path: str = Form(...),
    token: str = Form(""),
    file: UploadFile = File(...),
) -> dict[str, Any]:
    check_token(token)
    data = await file.read()
    ack = dispatch(command_payload(
        "write_file", path=path, content_b64=base64.b64encode(data).decode("ascii")
    ))
    return require_ok(ack)


@app.post("/api/file/read")
async def read_file(
    path: str = Form(...),
    token: str = Form(""),
) -> dict[str, Any]:
    check_token(token)
    ack = require_ok(dispatch(command_payload("read_file", path=path)))
    return {"path": path, "content_b64": ack.get("content_b64", "")}


@app.post("/api/file/delete")
async def delete_file(
    path: str = Form(...),
    token: str = Form(""),
) -> dict[str, Any]:
    check_token(token)
    return require_ok(dispatch(command_payload("delete_file", path=path)))


@app.post("/api/dir/create")
async def create_dir(
    path: str = Form(...),
    token: str = Form(""),
) -> dict[str, Any]:
    check_token(token)
    return require_ok(dispatch(command_payload("create_dir", path=path)))


@app.post("/api/dir/list")
async def list_dir(
    path: str = Form(""),
    token: str = Form(""),
) -> dict[str, Any]:
    check_token(token)
    ack = require_ok(dispatch(command_payload("list_dir", path=path)))
    return {"path": path, "entries": ack.get("entries", [])}


@app.get("/")
async def index() -> FileResponse:
    return FileResponse(WEB_DIR / "index.html")


app.mount("/static", StaticFiles(directory=WEB_DIR), name="static")
