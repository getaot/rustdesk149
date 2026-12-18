"""MQTT transport and command/ACK correlation layer.

Kept independent of FastAPI so it can be unit tested with a fake broker.
"""

import logging
import threading
import time
import uuid
from dataclasses import dataclass, field
from typing import Any

import paho.mqtt.client as mqtt

from config import settings

log = logging.getLogger("mqtt_service")


@dataclass
class PendingCommand:
    event: threading.Event = field(default_factory=threading.Event)
    result: dict[str, Any] = field(default_factory=dict)


class MqttService:
    def __init__(self, host: str, port: int, username: str, password: str,
                 topic: str, keep_alive: int = 60) -> None:
        self.host = host
        self.port = port
        self.topic = topic.rstrip("/")
        self.ack_topic = f"{self.topic}/ack/+"
        self.status_topic = f"{self.topic}/status/+"
        self._client = mqtt.Client(mqtt.CallbackAPIVersion.VERSION2)
        self._client.on_connect = self._on_connect
        self._client.on_message = self._on_message
        self._client.on_disconnect = self._on_disconnect
        if username:
            self._client.username_pw_set(username, password or None)
        self._pending: dict[str, PendingCommand] = {}
        self._lock = threading.Lock()
        self.devices: dict[str, str] = {}
        self.started = False

    def _on_connect(self, client, userdata, flags, reason_code, properties=None) -> None:
        if int(reason_code) != 0:
            log.error("MQTT connect failed: %s", reason_code)
            return
        client.subscribe(self.ack_topic, qos=1)
        client.subscribe(self.status_topic, qos=1)
        log.info("MQTT connected, subscribed %s and %s", self.ack_topic, self.status_topic)

    def _on_disconnect(self, client, userdata, disconnect_flags, reason_code, properties=None) -> None:
        log.warning("MQTT disconnected: %s", reason_code)

    def _on_message(self, client, userdata, msg: mqtt.MQTTMessage) -> None:
        payload = msg.payload.decode("utf-8", "replace")
        parts = msg.topic.split("/")
        try:
            if len(parts) >= 2 and parts[-2] == "ack":
                self._handle_ack(parts[-1], payload)
            elif len(parts) >= 2 and parts[-2] == "status":
                self.devices[parts[-1]] = payload
        except Exception:
            log.exception("Failed to handle MQTT message on %s", msg.topic)

    def _handle_ack(self, device_id: str, payload: str) -> None:
        import json
        try:
            data = json.loads(payload)
        except ValueError:
            log.warning("Invalid ACK json from %s: %s", device_id, payload)
            return
        command_id = data.get("id", "")
        with self._lock:
            pending = self._pending.get(command_id)
        if pending is None:
            return
        data["device_id"] = device_id
        pending.result = data
        pending.event.set()

    def start(self) -> None:
        if self.started:
            return
        self._client.connect_async(self.host, self.port, settings.keep_alive)
        self._client.loop_start()
        self.started = True

    def stop(self) -> None:
        if self.started:
            self._client.loop_stop()
            self.started = False

    def send_command(self, payload: dict[str, Any], timeout: float = 15.0) -> dict[str, Any]:
        """Publish one command and wait for the matching device ACK."""
        import json
        command_id = payload.get("id") or uuid.uuid4().hex
        payload = {**payload, "id": command_id}
        pending = PendingCommand()
        with self._lock:
            self._pending[command_id] = pending
        try:
            info = self._client.publish(
                self.topic, json.dumps(payload, ensure_ascii=False), qos=1
            )
            info.wait_for_publish(timeout=timeout)
            if not pending.event.wait(timeout):
                raise TimeoutError(f"device did not ACK command {command_id} within {timeout}s")
            return pending.result
        finally:
            with self._lock:
                self._pending.pop(command_id, None)


service = MqttService(
    settings.broker, settings.port, settings.username, settings.password,
    settings.topic, settings.keep_alive,
)
