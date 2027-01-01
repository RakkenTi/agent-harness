//! A deliberately narrow MCP client. Only the signed Studio bridge ever owns
//! these pipes. Do not forward arbitrary tool names or model-provided Luau.
use super::installed;
use crate::process;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    io::{self, BufRead, BufReader, Read, Write},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const FRAME: usize = 24 * 1024 * 1024;
const TOOLS: &[&str] = &[
    "list_roblox_studios",
    "execute_luau",
    "get_studio_state",
    "get_console_output",
    "start_stop_play",
    "screen_capture",
    "video_capture",
    "character_navigation",
    "user_keyboard_input",
    "user_mouse_input",
];

pub(super) struct Client {
    child: Option<process::Child>,
    send: SyncSender<Vec<u8>>,
    recv: Receiver<Value>,
    next: u64,
    schemas: HashMap<String, Value>,
    alive: bool,
}

fn read_frames(input: impl Read, output: SyncSender<Value>) {
    let mut source = BufReader::new(input);
    loop {
        let mut line = Vec::new();
        let Ok(length) = source
            .by_ref()
            .take(FRAME as u64 + 1)
            .read_until(b'\n', &mut line)
        else {
            break;
        };
        if length == 0 || length > FRAME || line.last() != Some(&b'\n') {
            break;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            break;
        };
        if msg["jsonrpc"] != "2.0" {
            break;
        }
        if msg["method"].is_string() && msg.get("id").is_none() {
            continue;
        }
        if output.send(msg).is_err() {
            break;
        }
    }
}

impl Client {
    pub fn open() -> Result<Self> {
        let (binary, _pin) = installed::approved_binary()?;
        let mut cmd = process::hidden(&binary);
        cmd.current_dir(binary.parent().context("Missing Studio folder.")?)
            .env_clear();
        for key in [
            "SystemRoot",
            "WINDIR",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "TEMP",
            "TMP",
            "ProgramData",
            "HOMEDRIVE",
            "HOMEPATH",
            "USERNAME",
        ] {
            if let Some(v) = env::var_os(key) {
                cmd.env(key, v);
            }
        }
        cmd.env(
            "PATH",
            process::system("cmd.exe")
                .parent()
                .context("Missing Windows system folder.")?,
        );
        let (mut child, out, err) = process::Child::piped(&cmd, None)?;
        let mut stdin = child.stdin.take().context("Missing Studio input.")?;
        let (send, input) = mpsc::sync_channel::<Vec<u8>>(4);
        let (output, recv) = mpsc::sync_channel(2);
        thread::spawn(move || {
            for msg in input {
                if stdin.write_all(&msg).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        thread::spawn(move || read_frames(out, output));
        thread::spawn(move || {
            let _ = io::copy(&mut err.take(8 * 1024 * 1024), &mut io::sink());
        });
        let mut client = Self {
            child: Some(child),
            send,
            recv,
            next: 0,
            schemas: HashMap::new(),
            alive: true,
        };
        client.handshake()?;
        Ok(client)
    }
    pub fn live(&self) -> bool {
        self.alive
            && self
                .child
                .as_ref()
                .is_none_or(|p| matches!(p.try_wait(), Ok(None)))
    }
    fn handshake(&mut self) -> Result<()> {
        let hello=self.request("initialize",json!({"protocolVersion":"2025-11-25",
            "clientInfo":{"name":"agent-harness","version":env!("CARGO_PKG_VERSION")},"capabilities":{}}))?;
        ensure!(
            matches!(
                hello["protocolVersion"].as_str(),
                Some("2025-11-25" | "2025-06-18" | "2025-03-26")
            ) && hello["serverInfo"]["name"] == "RobloxStudio"
                && hello["capabilities"]["tools"].is_object(),
            "Incompatible Studio MCP version. Update Roblox Studio."
        );
        self.write(json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}))?;
        Ok(())
    }
    fn write(&mut self, msg: Value) -> Result<()> {
        let mut data = serde_json::to_vec(&msg)?;
        ensure!(
            data.len() <= 1024 * 1024,
            "This Studio change is too large."
        );
        data.push(b'\n');
        if self.send.try_send(data).is_err() {
            self.alive = false;
            bail!("Studio stopped accepting requests. Inspect the place before reconnecting.")
        }
        Ok(())
    }
    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        ensure!(
            self.live(),
            "Studio has disconnected. Reconnect before continuing."
        );
        self.next += 1;
        let id = self.next;
        let deadline =
            Instant::now() + Duration::from_secs(if method == "tools/call" { 25 } else { 10 });
        self.write(json!({"jsonrpc":"2.0","method":method,"params":params,"id":id}))?;
        for _ in 0..8 {
            let Ok(mut msg) = self
                .recv
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                self.alive = false;
                if let Some(p) = self.child.take() {
                    let _ = p.kill();
                }
                bail!(
                    "Studio did not finish in time or closed. Check the place before reconnecting. Nothing will be retried."
                )
            };
            if let Some(method) = msg["method"].as_str() {
                let reply = if method == "ping" {
                    json!({"result":{}})
                } else {
                    json!({"error":{"code":-32601,"message":"Unsupported request"}})
                };
                let mut response = reply;
                response["jsonrpc"] = json!("2.0");
                response["id"] = msg["id"].take();
                self.write(response)?;
                continue;
            }
            if msg["id"] != id {
                self.alive = false;
                bail!("Unexpected Studio reply. Reconnect to continue.")
            }
            ensure!(
                msg.get("error").is_none()
                    && msg["result"].is_object()
                    && msg["result"]["isError"] != true,
                "Studio could not complete this request. Check Studio Output and the selected play mode before retrying."
            );
            return Ok(msg["result"].take());
        }
        self.alive = false;
        bail!("Too many unexpected messages from Studio. Reconnect to continue.")
    }

    pub fn discover(&mut self) -> Result<Vec<String>> {
        self.schemas.clear();
        let mut params = json!({});
        for _ in 0..4 {
            let response = self.request("tools/list", params)?;
            let tools = response["tools"]
                .as_array()
                .context("Invalid Studio tool list.")?;
            ensure!(tools.len() <= 512, "Unexpected Studio tool list.");
            for t in tools {
                let Some(name) = t["name"].as_str() else {
                    continue;
                };
                if !TOOLS.contains(&name) {
                    continue;
                }
                let schema = &t["inputSchema"];
                // No reliance on process-global active state. An individual
                // target is required even if Studio happens to have one place.
                if name != "list_roblox_studios" && !schema["properties"]["studio_id"].is_object() {
                    continue;
                }
                if name == "execute_luau"
                    && !(schema["properties"]["code"].is_object()
                        && schema["properties"]["datamodel_type"].is_object())
                {
                    continue;
                }
                self.schemas.insert(name.into(), schema.clone());
            }
            let Some(cursor) = response["nextCursor"].as_str().filter(|c| !c.is_empty()) else {
                break;
            };
            ensure!(cursor.len() <= 512, "Invalid Studio cursor.");
            params = json!({"cursor":cursor});
        }
        let mut names = self.schemas.keys().cloned().collect::<Vec<_>>();
        names.sort();
        Ok(names)
    }
    pub fn schema(&self, name: &str) -> Option<&Value> {
        self.schemas.get(name)
    }
    pub fn call(&mut self, name: &str, studio: &str, mut args: Value) -> Result<Value> {
        let schema=self.schemas.get(name).context("This Studio version does not offer that targeted tool. Enable Studio MCP or update Studio.")?;
        ensure!(
            args.is_object() && args.get("studio_id").is_none(),
            "Invalid Studio arguments."
        );
        if name != "list_roblox_studios" {
            ensure!(!studio.is_empty(), "Select a Studio first.");
            args["studio_id"] = json!(studio);
        } else {
            ensure!(args == json!({}), "The Studio list takes no arguments.");
        }
        for key in args.as_object().unwrap().keys() {
            ensure!(
                schema["properties"].get(key).is_some(),
                "This Studio version uses different tool arguments. Update Studio."
            );
        }
        if let Some(required) = schema["required"].as_array() {
            for key in required {
                ensure!(
                    key.as_str().is_some_and(|k| args.get(k).is_some()),
                    "This Studio version requires additional inputs. Update Studio."
                );
            }
        }
        self.request("tools/call", json!({"name":name,"arguments":args}))
    }
}

pub(super) fn content(result: &Value, limit: usize) -> Result<Value> {
    if let Some(data) = result.get("structuredContent").filter(|v| !v.is_null()) {
        ensure!(
            serde_json::to_vec(data)?.len() <= limit,
            "Studio result exceeds the local limit."
        );
        return Ok(data.clone());
    }
    let items = result["content"]
        .as_array()
        .context("No Studio response content.")?;
    let mut text = String::new();
    for item in items {
        if let Some(line) = item["text"].as_str().filter(|_| item["type"] == "text") {
            ensure!(
                text.len() + line.len() + 1 <= limit,
                "Studio result exceeds the local limit."
            );
            if !text.is_empty() {
                text.push('\n')
            }
            text.push_str(line);
        }
    }
    ensure!(!text.is_empty(), "No text returned. Review Studio Output.");
    Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

#[cfg(test)]
pub(super) fn simulated() -> (Client, Receiver<Vec<u8>>, SyncSender<Value>) {
    let (send, commands) = mpsc::sync_channel(4);
    let (responses, recv) = mpsc::sync_channel(2);
    (
        Client {
            child: None,
            send,
            recv,
            next: 0,
            schemas: HashMap::new(),
            alive: true,
        },
        commands,
        responses,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn official_server_handshake_when_requested() -> Result<()> {
        if env::var_os("HARNESS_TEST_STUDIO").is_none() {
            return Ok(());
        }
        let mut bridge = Client::open()?;
        let allowed = bridge.discover()?;
        println!(
            "Studio MCP publisher and handshake verified. {} supported tools now available.",
            allowed.len()
        );
        assert!(bridge.live());
        Ok(())
    }

    #[test]
    fn negotiated_tools_are_bounded_and_every_action_names_its_target() -> Result<()> {
        let (mut client, commands, reply) = simulated();
        let mock = thread::spawn(move || {
            let mut messages = Vec::new();
            for line in commands {
                assert_eq!(line.last(), Some(&b'\n'));
                let msg = serde_json::from_slice::<Value>(&line).unwrap();
                let result = match msg["method"].as_str().unwrap() {
                    "initialize" => {
                        json!({"protocolVersion":"2025-11-25","serverInfo":{"name":"RobloxStudio"},"capabilities":{"tools":{}}})
                    }
                    "notifications/initialized" => continue,
                    "tools/list" => {
                        json!({"tools":[{"name":"execute_luau","inputSchema":{"properties":{"studio_id":{},"code":{},"datamodel_type":{}}}},{"name":"list_roblox_studios","inputSchema":{}},{"name":"get_console_output","inputSchema":{"properties":{}}},{"name":"publish","inputSchema":{"properties":{"studio_id":{}}}}]})
                    }
                    "tools/call" => json!({"content":[{"type":"text","text":"{}"}]}),
                    _ => panic!(),
                };
                reply
                    .send(json!({"jsonrpc":"2.0","id":msg["id"],"result":result}))
                    .unwrap();
                messages.push(msg);
            }
            messages
        });
        client.handshake()?;
        assert_eq!(client.discover()?, ["execute_luau", "list_roblox_studios"]);
        assert!(client.call("publish", "123", json!({})).is_err());
        assert!(client.call("get_console_output", "123", json!({})).is_err());
        assert!(client.call("execute_luau", "", json!({})).is_err());
        assert!(
            client
                .call("execute_luau", "123", json!({"studio_id":"456"}))
                .is_err()
        );
        client.call(
            "execute_luau",
            "123",
            json!({"code":"return 23","datamodel_type":"Edit"}),
        )?;
        drop(client);
        let msgs = mock.join().unwrap();
        assert_eq!(msgs[2]["params"]["arguments"]["studio_id"], "123");
        Ok(())
    }
    #[test]
    fn framed_stdout_never_decodes_unknown_data_or_embedded_binary_paths() {
        let (tx, rx) = mpsc::sync_channel(1);
        read_frames(&b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/tools/list_changed\"}\n{\"jsonrpc\":\"2.0\",\"result\":{},\"id\":1}\nwrong\n"[..],tx);
        assert!(rx.recv().is_ok() && rx.recv().is_err());
        assert!(
            content(
                &json!({"content":[{"type":"resource_link","uri":"file:///anything"}]}),
                100
            )
            .is_err()
        );
        assert!(content(&json!({"content":[{"type":"text","text":"abcdef"}]}), 4).is_err());
    }
}
