//! A fresh stdio session for each explicit inspection or invocation.
//! No server requests, sampling, roots or remote resources. A user-approved
//! request can read one byte-pinned offline resource for its signed tool.
use super::*;
use std::{
    io::Write,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};
const VERSION: &str = "2025-11-25";
const APP_URI: &str = "ui://agent-harness/review-v1.html";
const APP_MIME: &str = "text/html;profile=mcp-app";
const APP_HTML: &str = include_str!("../../../src/addons/review-app.html");
const PANEL_HTML: &str = include_str!("../../../src/addons/panel-app.html");
const INVALID: &str = "The MCP server did not return a compatible tool response.";
#[derive(Debug)]
pub(super) struct ToolRejected;
impl std::fmt::Display for ToolRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The tool returned an error. No changes were made.")
    }
}
impl std::error::Error for ToolRejected {}
pub(super) fn exchange(
    writer: impl Write + Send + 'static,
    lines: &Receiver<(bool, String)>,
    manifest: &Manifest,
    call: Option<(&str, &Value, bool)>,
    check: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(12);
    let (tx, rx) = std::sync::mpsc::sync_channel::<Value>(1);
    let (acked, written) = std::sync::mpsc::sync_channel(1);
    // The peer can refuse to read input. Keep all pipe writes off the watchdog.
    std::thread::spawn(move || {
        let mut pipe = writer;
        for row in rx {
            if serde_json::to_writer(&mut pipe, &row).is_err()
                || pipe.write_all(b"\n").and_then(|_| pipe.flush()).is_err()
                || acked.send(()).is_err()
            {
                break;
            }
        }
    });
    let send = |message: Value| -> Result<()> {
        check()?;
        tx.try_send(message).map_err(|_| anyhow::anyhow!(INVALID))?;
        while Instant::now() < deadline {
            match written.recv_timeout(Duration::from_millis(150)) {
                Ok(()) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => check()?,
                Err(_) => bail!("The tool stopped reading requests."),
            }
        }
        bail!("The tool did not accept its request in time.")
    };
    let mut count = 0usize;
    let mut bytes = 0usize;
    let mut reply = |id: u64| -> Result<Value> {
        while Instant::now() < deadline {
            check()?;
            let (diagnostic, line) = match lines.recv_timeout(Duration::from_millis(150)) {
                Ok(item) => item,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(_) => bail!(INVALID),
            };
            count += 1;
            bytes += line.len();
            ensure!(count <= 48 && bytes <= 131072, INVALID);
            if diagnostic {
                continue;
            }
            let v: Value = serde_json::from_str(&line).map_err(|_| anyhow::anyhow!(INVALID))?;
            ensure!(v["jsonrpc"] == "2.0", INVALID);
            if v.get("id").is_none()
                && v["method"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("notifications/"))
            {
                continue;
            }
            ensure!(
                v["id"] == id
                    && v.get("method").is_none()
                    && v.get("error").is_none()
                    && v["result"].is_object(),
                INVALID
            );
            return Ok(v["result"].clone());
        }
        bail!("MCP request timed out. The isolated tool was stopped.")
    };
    let request_app = call.is_some_and(|(_, _, app)| app);
    let capabilities = if request_app {
        ensure!(
            manifest
                .tools
                .iter()
                .any(|t| t.review_app && call.is_some_and(|(name, _, _)| t.id == name)),
            INVALID
        );
        json!({"extensions":{"io.modelcontextprotocol/ui":{"mimeTypes":[APP_MIME]}}})
    } else {
        json!({})
    };
    check()?;
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":VERSION,
        "capabilities":capabilities,"clientInfo":{"name":"agent-harness","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    let hello = reply(1)?;
    ensure!(
        hello["protocolVersion"] == VERSION && hello["capabilities"]["tools"].is_object(),
        "The server did not negotiate MCP 2025-11-25 with tool support. Check the package version."
    );
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
    send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}))?;
    let discovered = reply(2)?;
    let tools = discovered["tools"].as_array().context(INVALID)?;
    ensure!(
        discovered["nextCursor"].is_null() && tools.len() == manifest.tools.len(),
        "The server's tool count or pagination differs from the signed package. Review the installed version."
    );
    for spec in &manifest.tools {
        let mut found = tools.iter().filter(|v| v["name"] == spec.id);
        let entry = found
            .next()
            .context("A signed tool is missing. Check the installed package with its publisher.")?;
        ensure!(
            found.next().is_none() && entry["inputSchema"] == spec.schema(),
            "The server tool contract differs from the signed manifest."
        );
    }
    let Some((name, arguments, _)) = call else {
        return Ok(json!({"verified":true,"count":tools.len(),"protocol":VERSION}));
    };
    let tool = manifest
        .tools
        .iter()
        .find(|v| v.id == name)
        .context(INVALID)?;
    tool.verify_arguments(arguments)?;
    check()?;
    send(
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":arguments}}),
    )?;
    let answer = reply(3)?;
    if answer["isError"] == true {
        bail!(ToolRejected);
    }
    ensure!(
        answer["isError"].as_bool() == Some(false) || answer.get("isError").is_none(),
        "The tool returned an error. No changes were made."
    );
    let content = answer["content"].as_array().context(INVALID)?;
    let mut output = super::inline::display(content).context(INVALID)?;
    let result = output["text"].as_str().context(INVALID)?;
    ensure!(
        usable(result, 32768),
        "The tool response is empty, sensitive or too large to display."
    );
    // Only return display data. Ignore other structured output, including server-supplied actions.
    if let Some(table) = display_table(&answer["structuredContent"]) {
        output["table"] = table;
    }
    let (uri, document) = if tool.panel.is_some() {
        (format!("ui://agent-harness/panels/{name}.html"), PANEL_HTML)
    } else {
        (APP_URI.to_owned(), APP_HTML)
    };
    if request_app
        && tool
            .panel
            .as_ref()
            .is_none_or(|p| p.accepts(&output["table"]))
        && hello["capabilities"]["resources"].is_object()
        && tools
            .iter()
            .any(|v| v["name"] == name && v["_meta"]["ui"]["resourceUri"] == uri)
    {
        check()?;
        // Never follow links, accept server-selected code, start a second
        // process or replay a successful tool to recover a missing view.
        let response =
            send(json!({"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":uri}}))
                .and_then(|_| reply(4));
        check()?;
        if response.is_ok_and(|v| approved_view(&v, &uri, document)) {
            output["reviewApp"] = json!(true);
            if let Some(panel) = &tool.panel {
                output["panel"] = json!(panel);
            }
        }
    }
    Ok(output)
}

fn approved_view(response: &Value, uri: &str, document: &str) -> bool {
    let Some(contents) = response["contents"].as_array() else {
        return false;
    };
    let [resource] = contents.as_slice() else {
        return false;
    };
    resource.as_object().is_some_and(|v| v.len() == 3)
        && resource["uri"] == uri
        && resource["mimeType"] == APP_MIME
        && resource["text"]
            .as_str()
            .is_some_and(|html| html.replace("\r\n", "\n") == document.replace("\r\n", "\n"))
}

fn display_table(data: &Value) -> Option<Value> {
    let object = data.as_object()?;
    let columns = data.get("columns")?.as_array()?;
    let rows = data.get("rows")?.as_array()?;
    if object.len() != 2 || !(1..=8).contains(&columns.len()) || !(1..=100).contains(&rows.len()) {
        return None;
    }
    let mut seen = BTreeSet::new();
    for column in columns {
        let text = column.as_str()?;
        if !usable(text, 80)
            || text.chars().any(char::is_control)
            || !seen.insert(text.to_lowercase())
        {
            return None;
        }
    }
    for row in rows {
        let cells = row.as_array()?;
        if cells.len() != columns.len()
            || !cells.iter().all(|cell| {
                cell.as_str().is_some_and(|s| usable(s, 512))
                    || cell.is_boolean()
                    || cell
                        .as_i64()
                        .is_some_and(|n| n.unsigned_abs() <= 9_007_199_254_740_991)
            })
        {
            return None;
        }
    }
    let encoded = serde_json::to_string(data).ok()?;
    usable(&encoded, 32768).then(|| data.clone())
}
pub(super) fn schema() -> Value {
    json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false})
}
