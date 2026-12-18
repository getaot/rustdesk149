"""End-to-end test with a fake MQTT service (no broker required)."""

import base64
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
os.environ["API_TOKEN"] = "secret"

import server
from config import settings

FILES: dict[str, bytes] = {}


class FakeService:
    started = True
    devices = {"DEV-001": "online"}

    def __init__(self):
        self.commands = []

    def start(self):
        self.started = True

    def stop(self):
        self.started = False

    def send_command(self, payload, timeout=15.0):
        self.commands.append(payload)
        action = payload["action"]
        path = payload.get("path", "")
        ack = {"type": "ack", "id": payload["id"], "ok": True, "message": "ok"}
        if action in ("write_file", "append_file"):
            data = base64.b64decode(payload.get("content_b64", ""))
            if action == "append_file":
                FILES[path] = FILES.get(path, b"") + data
            else:
                FILES[path] = data
            ack["bytes"] = len(data)
        elif action == "read_file":
            if path not in FILES:
                ack.update(ok=False, message="not found")
            else:
                ack["content_b64"] = base64.b64encode(FILES[path]).decode()
        elif action == "create_dir":
            pass
        elif action == "delete_file":
            FILES.pop(path, None)
        elif action == "list_dir":
            ack["entries"] = [{"name": p.split("/")[-1], "dir": False, "size": len(v)}
                              for p, v in FILES.items()]
        elif action != "ping":
            ack.update(ok=False, message="unknown action")
        return ack


def main():
    from fastapi.testclient import TestClient

    fake = FakeService()
    server.service = fake
    with TestClient(server.app) as client:
        assert client.get("/api/health").json()["ok"] is True
        assert client.get("/api/devices").json()["devices"] == {"DEV-001": "online"}

        xml = b'<?xml version="1.0"?><config><mode>1</mode></config>'
        r = client.post("/api/file/write", data={
            "path": "config/app.xml", "content": xml.decode(), "token": "secret",
        })
        assert r.status_code == 200, r.text
        assert FILES["config/app.xml"] == xml
        print("write_file: OK")

        r = client.post("/api/file/read", data={"path": "config/app.xml", "token": "secret"})
        assert base64.b64decode(r.json()["content_b64"]) == xml
        print("read_file: OK")

        r = client.post("/api/dir/list", data={"path": "", "token": "secret"})
        assert len(r.json()["entries"]) == 1
        print("list_dir: OK")

        r = client.post("/api/file/delete", data={"path": "config/app.xml", "token": "secret"})
        assert r.status_code == 200 and "config/app.xml" not in FILES
        print("delete_file: OK")

        assert client.post("/api/file/write", data={
            "path": "x.xml", "content": "x", "token": "wrong",
        }).status_code == 401
        print("auth rejection: OK")

        assert "RustDesk" in client.get("/").text
        print("frontend: OK")

        assert fake.commands and all(c["type"] == "command" for c in fake.commands)
        print("command envelope: OK")

    print("ALL TESTS PASSED")


if __name__ == "__main__":
    main()
