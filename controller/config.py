"""Configuration for the MQTT command controller."""

import os
from dataclasses import dataclass


@dataclass(frozen=True)
class Settings:
    broker: str = os.environ.get("MQTT_BROKER", "127.0.0.1")
    port: int = int(os.environ.get("MQTT_PORT", "1883"))
    username: str = os.environ.get("MQTT_USER", "")
    password: str = os.environ.get("MQTT_PASSWORD", "")
    topic: str = os.environ.get("MQTT_TOPIC", "rustdesk/agent/cmd")
    api_token: str = os.environ.get("API_TOKEN", "")
    ack_timeout: float = float(os.environ.get("ACK_TIMEOUT", "15"))
    keep_alive: int = int(os.environ.get("MQTT_KEEP_ALIVE", "60"))


settings = Settings()
