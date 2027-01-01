//! Validate typed requests before constructing a fixed Studio operation.
//! Even script source is encoded as data for ScriptEditorService, never executed.
use super::mcp::{Client, content};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

const SCOPE: &str = include_str!("../../../roblox-studio/editor/scope.luau");
const PROPS: &str = include_str!("../../../roblox-studio/editor/properties.luau");
const EXPLORE: &str = include_str!("../../../roblox-studio/editor/explore.luau");
const CHANGES: &str = include_str!("../../../roblox-studio/editor/changes.luau");
const ANIMATE: &str = include_str!("../../../roblox-studio/editor/animation.luau");
const STAGE: &str = r#"
local function stage(r)
    editOnly()
    local endpoint=child(game:GetService("ServerStorage"),"AgentHarnessPlaytestsV1")
    requireThat(endpoint and endpoint:IsA("BindableFunction") and not endpoint.Archivable,"bridge")
    local json=game:GetService("HttpService")
    local raw=endpoint:Invoke(r.op, if r.op=="stage" then json:JSONEncode(r.request) else r.id)
    requireThat(type(raw)=="string" and #raw<=49152,"report")
    return json:JSONDecode(raw)
end"#;
pub(super) fn clean(text: &str, limit: usize) -> bool {
    text.len() <= limit
        && !text.chars().any(|c| {
            c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')
        })
}
pub(super) fn text<'a>(r: &'a Value, key: &str, max: usize) -> Result<&'a str> {
    r[key]
        .as_str()
        .filter(|s| clean(s, max))
        .context("Enter a valid, single-line Studio value.")
}
fn path(v: &Value, root: bool) -> Result<()> {
    let list = v.as_array().context("Choose an Explorer path.")?;
    ensure!(
        (root || !list.is_empty())
            && list.len() <= 32
            && list
                .iter()
                .all(|v| v.as_str().is_some_and(|n| !n.is_empty() && clean(n, 160))),
        "Choose a shorter, unambiguous Explorer path."
    );
    Ok(())
}
pub(super) fn model(v: &Value) -> Result<&str> {
    v["model"]
        .as_str()
        .filter(|x| matches!(*x, "Edit" | "Client" | "Server"))
        .context("Select Edit, Client or Server.")
}
pub(super) fn inspection(op: &str, r: &Value) -> Result<Value> {
    let m = model(r)?;
    let listing = matches!(op, "browse" | "search" | "assets");
    path(&r["path"], listing)?;
    let mut v = json!({"op":op,"path":r["path"]});
    if listing {
        let offset = r["offset"].as_u64().unwrap_or(0);
        ensure!(offset <= 8000, "Narrow the Explorer search.");
        v["offset"] = json!(offset);
        v["filter"] = json!(if r.get("filter").is_some() {
            text(r, "filter", 96)?
        } else {
            ""
        });
    } else {
        ensure!(
            op == "inspect" || (op == "source" && m == "Edit"),
            "Read scripts in Edit mode."
        );
    }
    Ok(v)
}

pub(super) fn edit(r: &Value) -> Result<Value> {
    let mut v = json!({"path":r["path"],"kind":text(r,"kind",16)?,"class":text(r,"class",64)?});
    path(&v["path"], false)?;
    ensure!(v["path"][0] != "Players", "Player data is read-only.");
    match v["kind"].as_str().unwrap_or_default() {
        "set" | "source" => {
            let script = v["kind"] == "source";
            if !script {
                v["key"] = json!(text(r, "key", 64)?)
            }
            for k in ["value", "expected"] {
                let data = r[k]
                    .as_str()
                    .context("Missing original or proposed value.")?;
                ensure!(
                    data.len() <= if script { 65536 } else { 2048 } && !data.contains('\0'),
                    "This change exceeds the Studio text limit."
                );
                v[k] = json!(data);
            }
        }
        "create" => {
            ensure!(
                v["path"].as_array().unwrap().len() < 32,
                "Choose a shallower parent."
            );
            v["childClass"] = json!(text(r, "childClass", 64)?);
            v["name"] = json!(text(r, "name", 120)?);
        }
        "organize" => {
            path(&r["destination"], false)?;
            v["destination"] = r["destination"].clone();
        }
        "terrain" => {
            let material = text(r, "material", 32)?;
            ensure!(
                matches!(
                    material,
                    "Rock"
                        | "Grass"
                        | "Ground"
                        | "Mud"
                        | "LeafyGrass"
                        | "Snow"
                        | "Water"
                        | "Sand"
                        | "Sandstone"
                        | "Slate"
                        | "Glacier"
                        | "Basalt"
                        | "Concrete"
                        | "Salt"
                        | "Ice"
                ),
                "Choose a supported terrain material."
            );
            v["material"] = json!(material);
            v["size"] = json!(text(r, "size", 72)?);
            v["position"] = json!(text(r, "position", 72)?);
        }
        _ => bail!("Choose a supported Studio edit."),
    }
    Ok(v)
}

pub(super) fn animation(r: &Value) -> Result<Value> {
    path(&r["path"], false)?;
    ensure!(
        model(r)? != "Edit",
        "Use the client or server of a running playtest."
    );
    let op = text(r, "action", 8)?;
    ensure!(
        matches!(op, "load" | "speed" | "stop" | "seek"),
        "Select an animation control."
    );
    let mut v = json!({"op":"animate","path":r["path"],"action":op});
    if op == "load" {
        if r.get("sequence").is_some() {
            path(&r["sequence"], false)?;
            v["sequence"] = r["sequence"].clone();
        } else {
            v["asset"] = json!(text(r, "asset", 32)?)
        }
        v["loop"] = json!(r["loop"].as_bool().unwrap_or(false));
    } else {
        v["id"] = json!(text(r, "id", 256)?)
    }
    if matches!(op, "load" | "speed") {
        let speed = r["speed"].as_f64().context("Choose a playback speed.")?;
        ensure!(
            (0.0..=4.0).contains(&speed),
            "Speed must be between 0 and 4."
        );
        v["speed"] = json!(speed);
    }
    if op == "seek" {
        let time = r["time"].as_f64().context("Choose a time in seconds.")?;
        ensure!(
            (0.0..=3600.).contains(&time),
            "Choose a time within the track."
        );
        v["time"] = json!(time);
    }
    Ok(v)
}

const SCHEMA: &str = "agent-harness.playtest/1";
fn identifier(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub(super) fn playtest(op: &str, r: &Value) -> Result<Value> {
    if matches!(op, "report" | "status") {
        let id = text(r, "id", 64)?;
        ensure!(identifier(id), "Invalid run ID.");
        return Ok(json!({"op":op,"id":id}));
    }
    ensure!(op == "stage", "Choose a supported playtest action.");
    let p = &r["request"];
    let id = text(p, "id", 64)?;
    ensure!(
        identifier(id)
            && p["schema"] == SCHEMA
            && matches!(p["mode"].as_str(), Some("demo" | "instrumented"))
            && p["demoFault"].is_boolean()
            && (p["demoFault"] == false || p["mode"] == "demo")
            && p.as_object().is_some_and(|m| m.keys().all(|k| matches!(
                k.as_str(),
                "schema"
                    | "id"
                    | "mode"
                    | "players"
                    | "checks"
                    | "seed"
                    | "durationSeconds"
                    | "demoFault"
                    | "baselineId"
            ))),
        "Invalid playtest plan."
    );
    if p.get("baselineId").is_some() {
        let prior = text(p, "baselineId", 64)?;
        ensure!(
            identifier(prior) && prior != id,
            "Choose a different run ID."
        )
    }
    let players = p["players"].as_u64().unwrap_or(0);
    ensure!(
        (1..=8).contains(&players)
            && p["seed"]
                .as_u64()
                .is_some_and(|x| (1..=2147483647).contains(&x))
            && p["durationSeconds"]
                .as_u64()
                .is_some_and(|x| (15..=180).contains(&x)),
        "Review player count, seed and timeout."
    );
    let checks = p["checks"].as_array().context("Choose playtest checks.")?;
    ensure!(
        (1..=10).contains(&checks.len()),
        "Choose distinct playtest checks."
    );
    for (i, c) in checks.iter().enumerate() {
        ensure!(
            !checks[..i].contains(c)
                && matches!(
                    c.as_str(),
                    Some(
                        "lobby"
                            | "matchmaking"
                            | "movement"
                            | "combat"
                            | "inventory"
                            | "progression"
                            | "leave"
                            | "reconnect"
                            | "rewards"
                            | "profile"
                    )
                )
                && (c != "leave" || players > 1)
                && (c != "reconnect" || (2..8).contains(&players)),
            "Review the selected checks and available player slots."
        );
    }
    Ok(json!({"op":op,"request":p,"id":id}))
}

// Decimal escapes are always three digits, including before a literal digit.
// This also prevents a data string from terminating the program's quotation.
fn literal(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::from("\"");
    for &b in bytes {
        match b {
            b' '..=b'~' if b != b'"' && b != b'\\' => s.push(char::from(b)),
            _ => write!(&mut s, "\\{b:03}").unwrap(),
        }
    }
    s.push('"');
    s
}
fn program(input: &Value, marker: &str) -> Result<String> {
    let (section, func, props) = match input["op"].as_str() {
        Some("preview" | "apply") => (CHANGES, "changes", PROPS),
        Some("inspect" | "source" | "browse" | "search" | "assets") => (EXPLORE, "explore", PROPS),
        Some("stage" | "report" | "status") => (STAGE, "stage", ""),
        Some("animate") => (ANIMATE, "animate", ""),
        _ => bail!("Unknown Studio operation."),
    };
    let data = literal(&serde_json::to_vec(input)?);
    Ok(format!(
        r#"local json = game:GetService("HttpService")
local function request(r)
{SCOPE}
{props}
{section}
return {func}(r)
end
local ok, result = pcall(request,json:JSONDecode({data}))
return "{marker}" .. json:JSONEncode(if ok then {{ok=true,value=result}} else {{ok=false,code=string.match(tostring(result),"^AH/(%a+)$") or "studio"}})"#
    ))
}
fn decode(value: Value, marker: &str) -> Result<Value> {
    let raw = value
        .as_str()
        .or_else(|| value["result"].as_str())
        .and_then(|v| v.strip_prefix(marker))
        .context(
            "Incomplete Studio response. Check Output and inspect the place before trying again.",
        )?;
    let reply: Value = serde_json::from_str(raw)
        .context("Studio returned a shortened or unreadable result. Narrow the request.")?;
    if reply["ok"] == true && reply["value"].is_object() {
        return Ok(reply["value"].clone());
    }
    bail!(
        "{}",
        match reply["code"].as_str().unwrap_or_default() {
            "stale" | "missing" =>
                "The object or value changed. Refresh Explorer and review it again.",
            "name" | "ambiguous" =>
                "Use a unique, nonempty name. Rename duplicate siblings directly in Studio first.",
            "number" | "color" | "bounds" =>
                "Check the number of components and range. Colors use values between 0 and 1.",
            "occupied" => "That terrain volume contains material. Choose an empty region.",
            "asset" => "Use a numeric Roblox asset reference such as rbxassetid://123.",
            "history" => "Finish the current Studio undo recording, then try again.",
            "bridge" =>
                "Open the optional Playtests plugin and enable its local bridge for this place.",
            "report" => "The playtest report is incomplete or exceeds 48 KiB.",
            "size" => "Use Rojo for scripts larger than 64 KiB.",
            "edit" => "Stop the playtest and switch to Edit.",
            "play" => "Start a local playtest first.",
            "unchanged" => "The new value is the same as the original.",
            "class" | "value" => "This object, parent or property does not accept that value.",
            _ =>
                "Studio declined this operation. Check Output and inspect the result before retrying.",
        }
    )
}

pub(super) fn execute(client: &mut Client, id: &str, model: &str, input: &Value) -> Result<Value> {
    let marker = format!("AH-{}:", uuid::Uuid::new_v4().simple());
    let code = program(input, &marker)?;
    let reply = client.call(
        "execute_luau",
        id,
        json!({"code":code,"datamodel_type":model}),
    )?;
    let data = decode(content(&reply, 512 * 1024)?, &marker)?;
    if matches!(input["op"].as_str(), Some("stage" | "report" | "status")) {
        ensure!(
            data["schema"] == SCHEMA
                && data["id"] == input["id"]
                && serde_json::to_vec(&data)?.len() <= 49152,
            "Studio returned a different or oversized test report."
        );
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_edits_remain_json_data_and_unrelated_fields_never_reach_luau() -> Result<()> {
        let attack = "\"\\\nend -- ]] é";
        let change = edit(
            &json!({"kind":"source","class":"ModuleScript","path":["ReplicatedStorage","Guide"],"expected":"return 1","value":attack,"extra":"DO_NOT_INCLUDE"}),
        )?;
        let source = program(&json!({"op":"preview","edit":change}), "nonce")?;
        assert!(
            !source.contains(attack)
                && !source.contains("DO_NOT_INCLUDE")
                && !source.contains("loadstring")
        );
        assert!(decode(json!(r#"other:{"ok":true,"value":{}}"#), "nonce").is_err());
        assert!(edit(&json!({"kind":"raw","path":["Workspace"],"class":"Workspace"})).is_err());
        Ok(())
    }
    #[test]
    fn multiplayer_plan_has_no_executable_field_or_duplicate_steps() -> Result<()> {
        let mut r = json!({"request":{"schema":SCHEMA,"id":"test-run","mode":"demo","players":4,
            "checks":["lobby","matchmaking","leave","rewards"],"seed":37,"durationSeconds":75,"demoFault":false}});
        assert!(playtest("stage", &r).is_ok());
        for (k, v) in [
            ("players", json!(1)),
            ("checks", json!(["leave", "leave"])),
            ("seed", json!(0)),
            ("code", json!("")),
        ] {
            r["request"][k] = v;
            assert!(playtest("stage", &r).is_err());
            r = match k {
                "players" => {
                    r["request"]["players"] = json!(4);
                    r
                }
                "checks" => {
                    r["request"]["checks"] = json!(["rewards"]);
                    r
                }
                "seed" => {
                    r["request"]["seed"] = json!(37);
                    r
                }
                _ => r,
            };
        }
        Ok(())
    }
}
