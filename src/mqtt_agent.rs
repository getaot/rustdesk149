use hbb_common::{
    anyhow::anyhow,
    bail,
    base64::{engine::general_purpose::STANDARD as BASE64, Engine},
    config::Config,
    log,
    tokio::{
        self,
        time::{sleep, Duration},
    },
    ResultType,
};
use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const OPT_BROKER: &str = "mqtt-broker";
const OPT_PORT: &str = "mqtt-port";
const OPT_USER: &str = "mqtt-user";
const OPT_PASSWORD: &str = "mqtt-password";
const OPT_TOPIC: &str = "mqtt-topic";
const OPT_ROOT: &str = "mqtt-root";
const SETTINGS_FILE: &str = "mqtt_agent.txt";
const KEEP_ALIVE_SECS: u64 = 60;
const RECONNECT_SECS: u64 = 5;
const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
const QUEUE_CAPACITY: usize = 64;

#[derive(Clone, Debug)]
struct Settings {
    host: String,
    port: u16,
    user: String,
    password: String,
    topic: String,
    root: PathBuf,
}

impl Settings {
    fn enabled(&self) -> bool {
        !self.host.is_empty() && !self.topic.is_empty()
    }

    fn from_config(explicit: &HashMap<String, String>, file: &HashMap<String, String>) -> Self {
        let pick = |key: &str| -> String {
            let from_option = explicit.get(key).cloned().unwrap_or_default();
            if !from_option.trim().is_empty() {
                return from_option.trim().to_owned();
            }
            file.get(key).cloned().unwrap_or_default().trim().to_owned()
        };
        let port = pick(OPT_PORT).parse::<u16>().unwrap_or(1883);
        let topic = {
            let t = pick(OPT_TOPIC);
            if t.is_empty() {
                String::new()
            } else {
                t
            }
        };
        let root = {
            let r = pick(OPT_ROOT);
            if r.is_empty() {
                default_root()
            } else {
                PathBuf::from(r)
            }
        };
        Self {
            host: pick(OPT_BROKER),
            port,
            user: pick(OPT_USER),
            password: pick(OPT_PASSWORD),
            topic,
            root,
        }
    }
}

fn config_dir() -> PathBuf {
    Config::get_home()
}

fn settings_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(target_os = "android")]
    {
        paths.push(PathBuf::from(
            "/data/user/0/com.carriez.flutter_hbb/app_flutter",
        ));
    }
    let home = config_dir();
    if !home.as_os_str().is_empty() {
        paths.push(home);
    }
    paths
}

fn default_root() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        let sdcard = PathBuf::from("/sdcard/Download/rustdesk");
        if sdcard.is_dir() {
            return sdcard;
        }
    }
    config_dir().join("mqtt_files")
}

fn load_config_options() -> HashMap<String, String> {
    let keys = [
        OPT_BROKER,
        OPT_PORT,
        OPT_USER,
        OPT_PASSWORD,
        OPT_TOPIC,
        OPT_ROOT,
    ];
    let mut out = HashMap::new();
    for key in keys {
        let value = Config::get_option(key);
        if !value.is_empty() {
            out.insert(key.to_owned(), value);
        }
    }
    out
}

fn load_file_options() -> HashMap<String, String> {
    let mut out = HashMap::new();
    for dir in settings_paths() {
        let path = dir.join(SETTINGS_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => continue,
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                out.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
        break;
    }
    out
}

fn load_settings() -> Settings {
    Settings::from_config(&load_config_options(), &load_file_options())
}

fn safe_path(root: &Path, requested: &str) -> ResultType<PathBuf> {
    if requested.trim().is_empty() {
        bail!("empty path");
    }
    let rel = Path::new(requested);
    let mut joined = root.to_path_buf();
    for part in rel.components() {
        match part {
            Component::Normal(name) => joined.push(name),
            Component::CurDir => {}
            _ => bail!("path must be relative to the mqtt root"),
        }
    }
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let parent = joined
        .parent()
        .unwrap_or(root)
        .canonicalize()
        .unwrap_or_else(|_| joined.parent().unwrap_or(root).to_path_buf());
    let target = parent.join(joined.file_name().unwrap_or_default());
    if !target.starts_with(&root_canon) {
        bail!("path escapes the mqtt root");
    }
    Ok(target)
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn handle_command(cmd: &Value, settings: &Settings) -> ResultType<Value> {
    let action = str_field(cmd, "action");
    let path = str_field(cmd, "path");
    let target = safe_path(&settings.root, path)?;

    match action {
        "write_file" | "append_file" => {
            let content = str_field(cmd, "content_b64");
            let data = BASE64
                .decode(content)
                .map_err(|e| anyhow!("invalid content_b64: {}", e))?;
            if data.len() > MAX_FILE_BYTES {
                bail!("file too large: {} bytes", data.len());
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let append = action == "append_file";
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(&target)?;
            file.write_all(&data)?;
            file.flush()?;
            Ok(json!({ "bytes": data.len() }))
        }
        "create_dir" => {
            std::fs::create_dir_all(&target)?;
            Ok(json!({}))
        }
        "delete_file" => {
            if target.is_dir() {
                bail!("path is a directory, use delete_dir");
            }
            if target.exists() {
                std::fs::remove_file(&target)?;
            }
            Ok(json!({}))
        }
        "delete_dir" => {
            if target.is_dir() {
                std::fs::remove_dir_all(&target)?;
            }
            Ok(json!({}))
        }
        "rename" | "move" => {
            let to = safe_path(&settings.root, str_field(cmd, "to"))?;
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&target, to)?;
            Ok(json!({}))
        }
        "read_file" => {
            if !target.is_file() {
                bail!("not a file");
            }
            let data = std::fs::read(&target)?;
            if data.len() > MAX_FILE_BYTES {
                bail!("file too large to read");
            }
            Ok(json!({ "content_b64": BASE64.encode(data) }))
        }
        "list_dir" => {
            let dir = if path.is_empty() {
                settings.root.clone()
            } else {
                let t = safe_path(&settings.root, path)?;
                if !t.is_dir() {
                    bail!("not a directory");
                }
                t
            };
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let is_dir = entry.file_type()?.is_dir();
                let size = if is_dir {
                    0
                } else {
                    entry.metadata().map(|m| m.len()).unwrap_or(0)
                };
                entries.push(json!({ "name": name, "dir": is_dir, "size": size }));
            }
            Ok(json!({ "entries": entries }))
        }
        "ping" => Ok(json!({})),
        other => Err(anyhow!("unknown action: {}", other)),
    }
}

fn process_payload(payload: &[u8], settings: &Settings) -> Value {
    let cmd: Value = match serde_json::from_slice(payload) {
        Ok(v) => v,
        Err(e) => {
            return json!({ "ok": false, "message": format!("invalid json: {}", e) });
        }
    };
    let reply_id = str_field(&cmd, "id").to_owned();
    let version = str_field(&cmd, "version").to_owned();
    let result = handle_command(&cmd, settings);
    let (ok, message, data) = match result {
        Ok(extra) => (true, "ok".to_owned(), extra),
        Err(e) => (false, e.to_string(), json!({})),
    };
    let mut out = json!({
        "type": "ack",
        "id": reply_id,
        "device_id": Config::get_id(),
        "ok": ok,
        "message": message,
    });
    if !version.is_empty() {
        out["version"] = json!(version);
    }
    if let (Some(map), Some(extra_map)) = (out.as_object_mut(), data.as_object()) {
        for (k, v) in extra_map {
            map.insert(k.clone(), v.clone());
        }
    }
    out
}

async fn run_session(settings: &Settings, client: &AsyncClient) -> ResultType<()> {
    client.subscribe(&settings.topic, QoS::AtLeastOnce).await?;
    log::info!("mqtt-agent: subscribed to {}", settings.topic);
    Ok(())
}

async fn run() {
    loop {
        let settings = load_settings();
        if !settings.enabled() {
            sleep(Duration::from_secs(RECONNECT_SECS * 2)).await;
            continue;
        }
        run_forever(settings).await;
        sleep(Duration::from_secs(RECONNECT_SECS)).await;
    }
}

async fn run_forever(settings: Settings) {
    let mut options = MqttOptions::new(Config::get_id(), &settings.host, settings.port);
    options.set_keep_alive(Duration::from_secs(KEEP_ALIVE_SECS));
    options.set_clean_session(true);
    if !settings.user.is_empty() {
        options.set_credentials(&settings.user, &settings.password);
    }
    let status_topic = format!("{}/status/{}", settings.topic, Config::get_id());
    let will = LastWill::new(&status_topic, b"offline".to_vec(), QoS::AtLeastOnce, true);
    options.set_last_will(will);
    options.set_max_packet_size(MAX_FILE_BYTES + 1024, MAX_FILE_BYTES + 1024);

    let (client, mut eventloop) = AsyncClient::new(options, QUEUE_CAPACITY);
    let ack_topic = format!("{}/ack/{}", settings.topic, Config::get_id());
    let command_topic = settings.topic.clone();
    let loop_settings = settings.clone();

    loop {
        match eventloop.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                log::info!(
                    "mqtt-agent: connected to {}:{}",
                    settings.host,
                    settings.port
                );
                if let Err(e) = run_session(&loop_settings, &client).await {
                    log::warn!("mqtt-agent: subscribe failed: {}", e);
                }
                if let Err(e) = client
                    .publish(&status_topic, QoS::AtLeastOnce, true, b"online".to_vec())
                    .await
                {
                    log::warn!("mqtt-agent: publish status failed: {}", e);
                }
            }
            Ok(Event::Incoming(Packet::Publish(publish))) => {
                if publish.topic != command_topic {
                    continue;
                }
                let payload = publish.payload.to_vec();
                let settings = loop_settings.clone();
                let ack_client = client.clone();
                let ack_topic = ack_topic.clone();
                tokio::spawn(async move {
                    let reply = tokio::task::spawn_blocking(move || {
                        process_payload(&payload, &settings)
                    })
                    .await
                    .unwrap_or_else(|e| {
                        json!({ "type": "ack", "ok": false, "message": format!("task failed: {}", e) })
                    });
                    let bytes = serde_json::to_vec(&reply).unwrap_or_default();
                    if let Err(e) = ack_client
                        .publish(&ack_topic, QoS::AtLeastOnce, false, bytes)
                        .await
                    {
                        log::warn!("mqtt-agent: publish ack failed: {}", e);
                    }
                });
            }
            Ok(_) => {}
            Err(e) => {
                log::warn!("mqtt-agent: connection error: {}", e);
            }
        }
    }
}

pub fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Err(e) = std::thread::Builder::new()
        .name("mqtt-agent".to_owned())
        .spawn(run_entry)
    {
        log::error!("mqtt-agent: failed to spawn thread: {}", e);
        STARTED.store(false, Ordering::SeqCst);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn run_entry() {
    run().await;
}
