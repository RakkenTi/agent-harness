//! One explicitly selected window per project. A new window, changed place,
//! reinstalled adapter or revised permission generation invalidates reviews.
use super::{
    confirm, editor, installed,
    mcp::{self, Client},
    media, recheck,
};
use crate::{
    Harness,
    policy::Operation,
    store::{hash, s},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const READ: &[Operation] = &[Operation::Editor, Operation::ConnectorRead];
const START: &[Operation] = &[
    Operation::Editor,
    Operation::ConnectorRead,
    Operation::Terminal,
];
const EDIT: &[Operation] = &[
    Operation::Editor,
    Operation::ConnectorRead,
    Operation::ConnectorWrite,
    Operation::IsolatedEdit,
    Operation::Integrate,
];
const PLAY: &[Operation] = &[
    Operation::Editor,
    Operation::ConnectorRead,
    Operation::ConnectorWrite,
    Operation::GameTest,
];

fn nonce() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn revision(p: &Value) -> String {
    hash(
        json!([
            p["id"],
            p["root"],
            p["folderId"],
            p["trustId"],
            p["trusted"],
            p["permission"],
            p["preferencesRevision"],
            p["plugins"],
            p["kind"]
        ])
        .to_string(),
    )
}

#[derive(Clone, Debug)]
struct Place {
    id: String,
    name: String,
    file: String,
    place: String,
    cloud: bool,
    mode: String,
}
impl Place {
    fn from(v: &Value) -> Result<Self> {
        let field = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| v.get(*k).and_then(Value::as_str))
                .unwrap_or("")
                .to_owned()
        };
        let id = field(&["id", "studio_id", "studioId"]);
        let name = field(&["name", "studio_name", "placeName"]);
        let file = field(&["file", "fileName"]);
        let place = ["placeId", "place_id"]
            .iter()
            .find_map(|k| v.get(*k))
            .and_then(|n| {
                n.as_str()
                    .map(str::to_string)
                    .or_else(|| n.as_u64().map(|i| i.to_string()))
            })
            .unwrap_or_default();
        let cloud = v["persistedToCloud"] == true || !matches!(place.as_str(), "" | "0");
        let mode = field(&["mode"]);
        ensure!(
            !id.is_empty()
                && editor::clean(&id, 128)
                && editor::clean(&name, 180)
                && editor::clean(&file, 1024)
                && place.len() <= 24
                && place.bytes().all(|c| c.is_ascii_digit())
                && editor::clean(&mode, 32),
            "Studio returned an invalid session."
        );
        Ok(Self {
            id,
            name,
            file,
            place,
            cloud,
            mode,
        })
    }
    fn selectable(&self) -> bool {
        !self.name.is_empty()
            && (!self.file.is_empty()
                || (self.cloud && !self.place.is_empty())
                || self.mode == "Edit"
                || self.mode == "Play")
    }
    fn matches(&self, other: &Place) -> bool {
        self.id == other.id
            && self.file == other.file
            && self.name == other.name
            && self.place == other.place
            && self.cloud == other.cloud
    }
    fn view(&self) -> Value {
        json!({"id":self.id,"name":self.name,"mode":self.mode,"cloud":self.cloud,"placeId":self.place,"selectable":self.selectable()})
    }
    fn description(&self) -> String {
        let suffix = if self.cloud {
            format!("Cloud place {}", self.place)
        } else {
            "Local place".to_owned()
        };
        format!("{}\n{}\nStudio {}", self.name, suffix, self.id)
    }
}

fn parse_list(v: &Value) -> Result<Vec<Place>> {
    let rows = v["studios"]
        .as_array()
        .or_else(|| v.as_array())
        .context("Studio did not return a session list.")?;
    ensure!(rows.len() <= 48, "Too many open Studio windows.");
    let mut list = Vec::<Place>::new();
    for row in rows {
        let w = Place::from(row)?;
        ensure!(
            !list.iter().any(|x| x.id == w.id),
            "Duplicate Studio instance ID."
        );
        list.push(w);
    }
    Ok(list)
}

struct Review {
    ticket: String,
    edit: Value,
    preview: Value,
    expires: Instant,
    undo: Option<String>,
}
struct Undo {
    ticket: String,
    label: String,
    edit: Value,
}
struct Bridge {
    client: Client,
    tools: Vec<String>,
    windows: Vec<Place>,
    active: Option<Place>,
    token: String,
    review: Option<Review>,
    history: VecDeque<Undo>,
    capture: Option<media::Capture>,
}
impl Bridge {
    fn new(client: Client) -> Self {
        Self {
            client,
            tools: Vec::new(),
            windows: Vec::new(),
            active: None,
            token: nonce(),
            review: None,
            history: VecDeque::new(),
            capture: None,
        }
    }
    fn bind(&mut self, place: Option<Place>) {
        self.token = nonce();
        self.active = place;
        self.review = None;
        self.capture = None;
        self.history.clear();
    }
    fn list(&mut self) -> Result<Vec<Place>> {
        if self.client.schema("list_roblox_studios").is_none() {
            return Ok(Vec::new());
        }
        let v = self.client.call("list_roblox_studios", "", json!({}))?;
        parse_list(&mcp::content(&v, 256 * 1024)?)
    }
    fn refresh(&mut self, discover: bool) -> Result<()> {
        if discover {
            self.tools = self.client.discover()?;
        }
        self.windows = self.list()?;
        if let Some(chosen) = &self.active {
            let now = self.windows.iter().find(|w| w.matches(chosen)).cloned();
            if now.is_none() {
                self.bind(None)
            } else {
                self.active = now
            }
        }
        Ok(())
    }
    fn overview(&self, verified: bool) -> Value {
        json!({"installed":true,"running":self.client.live(),"connected":verified && self.active.is_some() && self.client.live(),
            "studios":self.windows.iter().map(Place::view).collect::<Vec<_>>(),"tools":self.tools,"token":self.token,
            "selected":self.active.as_ref().map(Place::view),"history":self.history.iter().map(|x|json!({"ticket":x.ticket,"label":x.label})).collect::<Vec<_>>()})
    }
}

struct Session {
    scope: String,
    generation: String,
    closed: AtomicBool,
    fresh: Mutex<Option<Instant>>,
    touched: Mutex<Instant>,
    bridge: Mutex<Bridge>,
}
impl Session {
    fn expire(&self) {
        self.closed.store(true, Ordering::Release)
    }
    fn valid(&self) -> Result<()> {
        ensure!(
            !self.closed.load(Ordering::Acquire),
            "This Studio session has been released."
        );
        Ok(())
    }
    fn mark(&self, ok: bool) {
        if let Ok(mut v) = self.fresh.lock() {
            *v = ok.then(Instant::now)
        }
    }
    fn verified(&self) -> bool {
        self.fresh
            .lock()
            .is_ok_and(|v| v.is_some_and(|t| t.elapsed() < Duration::from_secs(20)))
    }
    fn active(&self) -> bool {
        !self.closed.load(Ordering::Acquire)
            && self
                .touched
                .lock()
                .is_ok_and(|t| t.elapsed() < Duration::from_secs(15 * 60))
    }
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Arc<Session>>>> = LazyLock::new(Default::default);
static OPEN: Mutex<()> = Mutex::new(());
fn current(p: &Value) -> Option<Arc<Session>> {
    let scope = revision(p);
    SESSIONS
        .lock()
        .ok()?
        .get(s(p, "id"))
        .filter(|v| v.scope == scope && v.active())
        .cloned()
}
pub(super) fn status(p: &Value) -> &'static str {
    let Some(v) = current(p) else {
        return "disconnected";
    };
    match v.bridge.try_lock() {
        Ok(b) if !b.client.live() => "disconnected",
        _ if v.verified() => "connected",
        _ => "unverified",
    }
}
pub(super) fn setup_status(p: &Value) -> Value {
    json!({"studio":status(p),"installed":!installed::candidates().is_empty(),"session":current(p).map(|v|{
        let t=v.bridge.try_lock().ok().map(|b|b.token.clone()).unwrap_or_default();
        hash(format!("{}:{t}",v.generation))
    })})
}
pub(super) fn disconnect(project: &str) {
    if let Ok(mut sessions) = SESSIONS.lock() {
        if let Some(x) = sessions.remove(project) {
            x.expire()
        }
    }
}
pub(super) fn shutdown() {
    if let Ok(mut sessions) = SESSIONS.lock() {
        for (_, x) in sessions.drain() {
            x.expire()
        }
    }
}

fn closed() -> Value {
    json!({"installed":!installed::candidates().is_empty(),"running":false,"connected":false,"studios":[],"tools":[],"history":[]})
}
fn open(h: &Harness, p: &Value, approved: bool) -> Result<Arc<Session>> {
    let _guard = OPEN
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another Studio connection is being reviewed."))?;
    recheck(h, p, START)?;
    if let Some(exists) = current(p) {
        let b = exists
            .bridge
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Studio is busy."))?;
        if b.client.live() {
            drop(b);
            return Ok(exists);
        }
    }
    ensure!(
        !installed::candidates().is_empty(),
        "Install the official Roblox Studio and enable its built-in MCP server."
    );
    if !approved {
        confirm(
            "Connect Roblox Studio?",
            "Start the locally installed, publisher-verified Studio MCP helper and list open Studio windows for this project? No place will be selected or changed. Approve a specific window before reading its contents.",
        )?;
    }
    recheck(h, p, START)?;
    let mut b = Bridge::new(Client::open()?);
    let until = Instant::now() + Duration::from_secs(4);
    for _ in 0..7 {
        b.refresh(true)?;
        if !b.windows.is_empty() || Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(550));
    }
    recheck(h, p, START)?;
    let session = Arc::new(Session {
        scope: revision(p),
        generation: nonce(),
        closed: AtomicBool::new(false),
        fresh: Mutex::new(None),
        touched: Mutex::new(Instant::now()),
        bridge: Mutex::new(b),
    });
    let project = s(p, "id").to_owned();
    let mut sessions = SESSIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Reopen Studio controls."))?;
    sessions.retain(|_, s| s.active());
    ensure!(
        sessions.len() < 4 || sessions.contains_key(&project),
        "Disconnect another Studio project first."
    );
    if let Some(old) = sessions.insert(project.clone(), session.clone()) {
        old.expire()
    }
    let weak = Arc::downgrade(&session);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let Some(s) = weak.upgrade() else { return };
            if !s.active() {
                if let Ok(mut map) = SESSIONS.lock() {
                    if map.get(&project).is_some_and(|v| Arc::ptr_eq(v, &s)) {
                        map.remove(&project);
                        s.expire()
                    }
                }
                return;
            }
        }
    });
    Ok(session)
}
pub(super) fn setup(h: &Harness, p: &Value) -> Result<Value> {
    let session = open(h, p, true)?;
    let mut b = session
        .bridge
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Studio is busy."))?;
    b.refresh(true)?;
    session.mark(b.active.is_some());
    recheck(h, p, READ)?;
    let summary = if !b.tools.iter().any(|x| x == "execute_luau") {
        "Verified the signed Studio MCP helper. Editor tools are unavailable. Open Studio and enable its MCP server."
    } else if b.active.is_some() {
        "Verified the installed Studio MCP helper and the selected Studio identity. No place changed."
    } else if b.windows.iter().any(Place::selectable) {
        "Verified the signed MCP helper and detected Studio. Select the correct place in Studio controls."
    } else {
        "Verified the signed MCP helper. Open a place and enable Studio MCP, then refresh."
    };
    Ok(json!({"summary":summary,"settings":"roblox"}))
}

fn present(path: &Value) -> String {
    path.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" / ")
}
fn check_token(b: &Bridge, input: &Value) -> Result<()> {
    ensure!(
        input["token"] == b.token,
        "Studio selection changed. Refresh and review the action again."
    );
    Ok(())
}
fn fresh(session: &Session, b: &mut Bridge, input: &Value) -> Result<Place> {
    session.valid()?;
    check_token(b, input)?;
    session.mark(false);
    b.refresh(false)?;
    session.valid()?;
    check_token(b, input)?;
    let w = b.active.clone().context("Select an open Studio place.")?;
    session.mark(true);
    Ok(w)
}
fn need_mode(w: &Place, model: &str) -> Result<()> {
    ensure!(
        (model == "Edit" && w.mode == "Edit")
            || (matches!(model, "Client" | "Server") && w.mode == "Play"),
        "The active Studio mode changed. Refresh the session and choose the correct Edit, Client or Server view."
    );
    Ok(())
}
fn approve(
    h: &Harness,
    p: &Value,
    session: &Session,
    b: &mut Bridge,
    input: &Value,
    ops: &[Operation],
    label: &str,
    detail: &str,
) -> Result<Place> {
    recheck(h, p, ops)?;
    let before = b.active.clone().context("Select a place first.")?;
    confirm(label, &format!("{}\n\n{detail}", before.description()))?;
    let after = fresh(session, b, input)?;
    ensure!(
        before.mode == after.mode,
        "Play mode changed. Review the action again."
    );
    recheck(h, p, ops)?;
    session.valid()?;
    Ok(after)
}

fn run_control(op: &str, input: &Value) -> Result<(&'static str, Value, String)> {
    Ok(match op{
        "start"=>("start_stop_play",json!({"is_start":true}),"Start a local playtest? All place scripts will run with Studio's current permissions. Use a disposable copy with live service access off.".into()),
        "stop"=>("start_stop_play",json!({"is_start":false}),"Stop this playtest? Runtime changes will be discarded.".into()),
        "key"=>{
            let key=editor::text(input,"key",12)?;
            ensure!(matches!(key,"W"|"A"|"S"|"D"|"E"|"F"|"Q"|"R"|"Space"|"Up"|"Down"|"Left"|"Right"),"Choose a supported gameplay key.");
            ("user_keyboard_input",json!({"datamodel_type":"Client","actions":[{"action":"keyPress","key_code":key}]}),format!("Send {key} once to the running game client?"))
        }
        "click"=>{
            let coords=|k:&str|input[k].as_u64().filter(|x|*x<=16384).context("Enter nonnegative viewport coordinates.");
            let x=coords("x")?;let y=coords("y")?;
            ("user_mouse_input",json!({"datamodel_type":"Client","actions":[{"action":"mouseButtonClick","mouse_button":"left","x":x,"y":y}]}),format!("Click once at {x}, {y} inside this game client?"))
        }
        "move"=>{
            let number=|k:&str|input[k].as_f64().filter(|x|x.abs()<=100000.).context("Enter a finite world position.");
            let x=number("x")?;let y=number("y")?;let z=number("z")?;
            ("character_navigation",json!({"datamodel_type":"Client","x":x,"y":y,"z":z}),format!("Move the character toward {x}, {y}, {z} in this playtest?"))
        }
        _=>bail!("Unknown playtest control."),
    })
}

fn stage(b: &mut Bridge, w: &Place, edit: Value, undo: Option<String>) -> Result<Value> {
    need_mode(w, "Edit")?;
    let preview = editor::execute(
        &mut b.client,
        &w.id,
        "Edit",
        &json!({"op":"preview","edit":edit}),
    )?;
    ensure!(
        preview["before"].is_string()
            && preview["after"].is_string()
            && editor::clean(s(&preview, "label"), 104),
        "Invalid Studio preview."
    );
    let ticket = nonce();
    let out = json!({"ticket":ticket,"path":edit["path"],"change":preview,"undo":undo.is_some()});
    b.review = Some(Review {
        ticket,
        edit,
        preview,
        expires: Instant::now() + Duration::from_secs(300),
        undo,
    });
    Ok(out)
}

fn inverse(review: &Review, result: &Value) -> Option<Undo> {
    if review.preview["reversible"] != true || !result["actual"].is_string() {
        return None;
    }
    let mut undo = review.edit.clone();
    undo["expected"] = result["actual"].clone();
    undo["value"] = review.preview["before"].clone();
    undo["path"] = result["path"].clone();
    let label = format!(
        "{} · {}",
        s(&review.preview, "label"),
        present(&undo["path"])
    );
    editor::edit(&undo).ok().map(|edit| Undo {
        ticket: nonce(),
        edit,
        label,
    })
}

fn describe(review: &Review) -> String {
    let raw = s(&review.preview, "after");
    let after = if review.edit["kind"] == "source" {
        format!(
            "{} bytes of reviewed Luau. A changed source can run with Studio or place permissions during tests.\nSHA-256 {}",
            raw.len(),
            hash(raw)
        )
    } else if editor::clean(raw, 320) {
        raw.to_owned()
    } else {
        format!("{} bytes, SHA-256 {}", raw.len(), hash(raw))
    };
    format!(
        "{}\n{}\n\n{}\n\nApply this exact review to Studio? This can affect collaborators in Team Create. No separate save or publish will be made.",
        s(&review.preview, "label"),
        present(&review.edit["path"]),
        after
    )
}

pub(super) fn dispatch(h: &Harness, p: &Value, op: &str, input: &Value) -> Result<Value> {
    if op == "studio.disconnect" {
        disconnect(s(p, "id"));
        return Ok(closed());
    }
    recheck(h, p, READ)?;
    let session = if op == "studio.connect" {
        open(h, p, false)?
    } else {
        let Some(state) = current(p) else {
            if op == "studio.status" {
                return Ok(closed());
            }
            bail!("Connect to Studio first. Idle sessions close after 15 minutes.")
        };
        state
    };
    let mut b = session.bridge.try_lock().map_err(|_| {
        anyhow::anyhow!("Finish the current Studio action before starting another.")
    })?;
    session.valid()?;
    if op != "studio.status" {
        if let Ok(mut last) = session.touched.lock() {
            *last = Instant::now()
        }
    }
    if matches!(op, "studio.connect" | "studio.status") {
        return Ok(b.overview(session.verified()));
    }
    check_token(&b, input)?;
    if matches!(op, "studio.refresh" | "studio.select") {
        session.mark(false);
        b.refresh(true)?;
        if op == "studio.select" {
            let place = b
                .windows
                .iter()
                .find(|w| input["id"] == w.id && w.selectable())
                .cloned()
                .context("Open a place in Studio and refresh.")?;
            confirm(
                "Use this Studio window?",
                &format!(
                    "{}\n\nAllow local inspection from this project? Source and viewport previews stay in this panel. Changing a place or running a test needs a separate review.",
                    place.description()
                ),
            )?;
            recheck(h, p, READ)?;
            session.valid()?;
            b.refresh(false)?;
            let chosen = b
                .windows
                .iter()
                .find(|v| v.matches(&place))
                .cloned()
                .context("That Studio place changed.")?;
            b.bind(Some(chosen));
        }
        session.mark(b.active.is_some());
        recheck(h, p, READ)?;
        session.valid()?;
        return Ok(b.overview(session.verified()));
    }
    if op == "studio.saveCapture" {
        let cap = b.capture.as_ref().context("Capture a viewport first.")?;
        return super::save_copy(
            h,
            p,
            Operation::IsolatedEdit,
            cap.name,
            cap.bytes(s(input, "ticket"))?,
        );
    }
    let w = fresh(&session, &mut b, input)?;
    let mut required = READ;
    let out = match op {
        "studio.browse" | "studio.search" | "studio.assets" | "studio.inspect"
        | "studio.source" => {
            let model = editor::model(input)?;
            need_mode(&w, model)?;
            let req = editor::inspection(&op[7..], input)?;
            editor::execute(&mut b.client, &w.id, model, &req)?
        }
        "studio.preview" | "studio.rollback" => {
            required = EDIT;
            recheck(h, p, EDIT)?;
            if op == "studio.preview" {
                let edit = editor::edit(&input["edit"])?;
                stage(&mut b, &w, edit, None)?
            } else {
                let row = b
                    .history
                    .iter()
                    .find(|u| input["ticket"] == u.ticket)
                    .context("The selected edit expired.")?;
                let (edit, ticket) = (row.edit.clone(), row.ticket.clone());
                stage(&mut b, &w, edit, Some(ticket))?
            }
        }
        "studio.apply" => {
            required = EDIT;
            let review = b
                .review
                .take()
                .filter(|v| v.ticket == input["ticket"] && v.expires > Instant::now())
                .context("Review the current change again.")?;
            need_mode(&w, "Edit")?;
            approve(
                h,
                p,
                &session,
                &mut b,
                input,
                EDIT,
                "Review Studio edit",
                &describe(&review),
            )?;
            ensure!(
                review.expires > Instant::now(),
                "Review expired. Check this change again."
            );
            let result = editor::execute(
                &mut b.client,
                &w.id,
                "Edit",
                &json!({"op":"apply","edit":review.edit,"before":review.preview["before"]}),
            )?;
            if let Some(old) = &review.undo {
                b.history.retain(|u| &u.ticket != old)
            }
            if let Some(reverse) = inverse(&review, &result) {
                b.history.push_front(reverse);
                b.history.truncate(12)
            }
            json!({"result":result,"history":b.overview(true)["history"]})
        }
        "studio.animate" => {
            required = PLAY;
            let req = editor::animation(input)?;
            let mode = editor::model(input)?;
            need_mode(&w, mode)?;
            approve(
                h,
                p,
                &session,
                &mut b,
                input,
                PLAY,
                "Control playtest animation?",
                &format!(
                    "Use {} on {} in the {mode} simulation. Loading a track may fetch the selected animation asset from Roblox.\n{}",
                    s(&req, "action"),
                    present(&req["path"]),
                    req
                ),
            )?;
            editor::execute(&mut b.client, &w.id, mode, &req)?
        }
        "studio.console" | "studio.state" => {
            let tool = if op == "studio.console" {
                "get_console_output"
            } else {
                "get_studio_state"
            };
            let reply = b.client.call(tool, &w.id, json!({}))?;
            let result = mcp::content(&reply, 512 * 1024)?;
            let raw = result
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| result.to_string());
            let redacted = crate::secrets::redact(&raw);
            let clean = redacted
                .chars()
                .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
                .collect::<String>();
            let start = clean
                .char_indices()
                .rev()
                .nth(32000)
                .map(|x| x.0)
                .unwrap_or(0);
            json!({"text":&clean[start..],"truncated":start>0})
        }
        "studio.frame" | "studio.clip" => {
            let mode = editor::model(input)?;
            need_mode(&w, mode)?;
            let seconds = if op == "studio.clip" {
                required = PLAY;
                let secs = input["seconds"]
                    .as_u64()
                    .filter(|n| (1..=8).contains(n))
                    .context("Choose a duration from 1 to 8 seconds.")?;
                approve(
                    h,
                    p,
                    &session,
                    &mut b,
                    input,
                    PLAY,
                    "Record this game client?",
                    &format!(
                        "Capture {secs} seconds of the game viewport and its audio in Studio's local recording folder. Review the clip before sharing."
                    ),
                )?;
                secs
            } else {
                0
            };
            let cap = media::capture(&mut b.client, &w.id, mode, seconds, || {
                session.valid()?;
                recheck(h, p, required)
            })?;
            let view = cap.view();
            b.capture = Some(cap);
            view
        }
        "studio.start" | "studio.stop" | "studio.move" | "studio.key" | "studio.click" => {
            required = PLAY;
            let (name, args, detail) = run_control(&op[7..], input)?;
            need_mode(
                &w,
                if op == "studio.start" {
                    "Edit"
                } else {
                    "Client"
                },
            )?;
            approve(
                h,
                p,
                &session,
                &mut b,
                input,
                PLAY,
                "Studio playtest control",
                &detail,
            )?;
            b.client.call(name, &w.id, args)?;
            if name == "start_stop_play" {
                b.review = None;
                session.mark(false);
            }
            json!({"accepted":true})
        }
        "playtest.status" | "playtest.report" | "playtest.stage" => {
            need_mode(&w, "Edit")?;
            let req = editor::playtest(&op[9..], input)?;
            ensure!(!w.cloud, "Use an unpublished local test copy.");
            required = PLAY;
            recheck(h, p, PLAY)?;
            if op == "playtest.stage" {
                let plan = &req["request"];
                approve(
                    h,
                    p,
                    &session,
                    &mut b,
                    input,
                    PLAY,
                    "Stage this multiplayer test?",
                    &format!(
                        "Send a {} plan with {} players to the local plugin?\nChecks: {}\nTimeout: {} seconds.\n\nStart only after reviewing the request inside Studio.",
                        s(plan, "mode"),
                        plan["players"],
                        plan["checks"],
                        plan["durationSeconds"]
                    ),
                )?;
            }
            editor::execute(&mut b.client, &w.id, "Edit", &req)?
        }
        _ => bail!("Unknown Studio control."),
    };
    session.valid()?;
    recheck(h, p, required)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Open only the disposable BeaconWalk.rbxlx sample in Studio and opt in to reading its viewport."]
    fn live_sample_hierarchy_script_and_viewport() -> Result<()> {
        ensure!(std::env::var("HARNESS_TEST_BEACON").as_deref() == Ok("read-only"));
        let mut studio = Bridge::new(Client::open()?);
        let mut place = None;
        for _ in 0..9 {
            studio.refresh(true)?;
            let windows = studio
                .windows
                .iter()
                .filter(|x| x.selectable())
                .collect::<Vec<_>>();
            if !windows.is_empty() {
                ensure!(
                    windows.len() == 1
                        && !windows[0].cloud
                        && windows[0].mode == "Edit"
                        && windows[0].file == "BeaconWalk.rbxlx"
                        && windows[0].name == "BeaconWalk.rbxlx",
                    "Open only the local sample."
                );
                place = Some(windows[0].clone());
                break;
            }
            std::thread::sleep(Duration::from_millis(550));
        }
        let w = place.context("Open the local sample before starting this test.")?;
        studio.bind(Some(w.clone()));
        let mut inspect = |op: &str, path: Value| -> Result<Value> {
            studio.refresh(false)?;
            ensure!(
                studio
                    .active
                    .as_ref()
                    .is_some_and(|x| x.mode == "Edit" && x.matches(&w))
            );
            let request = editor::inspection(op, &json!({"model":"Edit","path":path}))?;
            editor::execute(&mut studio.client, &w.id, "Edit", &request)
        };
        let root = inspect("browse", json!([]))?;
        ensure!(
            root["items"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["class"] == "Workspace"))
        );
        let deck = inspect("inspect", json!(["Workspace", "Deck"]))?;
        ensure!(
            deck["class"] == "Part" && deck["properties"].as_array().is_some_and(|p| !p.is_empty())
        );
        let trail = inspect("source", json!(["ReplicatedStorage", "Trail"]))?;
        ensure!(
            trail["source"]
                .as_str()
                .is_some_and(|src| src.contains("return"))
        );
        studio.refresh(false)?;
        ensure!(
            studio
                .active
                .as_ref()
                .is_some_and(|x| x.mode == "Edit" && x.matches(&w))
        );
        let frame = media::capture(&mut studio.client, &w.id, "Edit", 0, || Ok(()))?;
        let size = frame.bytes(&frame.token)?.len();
        ensure!(size > 1024);
        println!(
            "Studio sample verified. {} services, {} properties, one script and {} viewport bytes.",
            root["items"].as_array().unwrap().len(),
            deck["properties"].as_array().unwrap().len(),
            size
        );
        Ok(())
    }

    #[test]
    fn studio_identity_ignores_play_state_but_never_retargets_a_changed_place() -> Result<()> {
        let source = json!({"id":"test-studio","file":"Sample.rbxlx","name":"Sample.rbxlx","mode":"Edit","persistedToCloud":false});
        let a = Place::from(&source)?;
        let mut b = a.clone();
        b.mode = "Play".into();
        assert!(a.matches(&b));
        for k in ["file", "name", "id", "placeId"] {
            let mut edit = source.clone();
            edit[k] = json!("76");
            assert!(!a.matches(&Place::from(&edit)?));
        }
        assert!(parse_list(&json!({"studios":[source,source]})).is_err());
        assert!(need_mode(&b, "Edit").is_err());
        Ok(())
    }
    #[test]
    fn query_and_write_honor_selected_session_and_invalidate_reviews() {
        let mut bridge = Bridge::new(mcp::simulated().0);
        let t = bridge.token.clone();
        let v = json!({"token":t});
        assert!(check_token(&bridge, &v).is_ok());
        bridge.history.push_back(Undo {
            ticket: nonce(),
            label: "previous".into(),
            edit: Value::Null,
        });
        bridge.bind(None);
        assert!(check_token(&bridge, &v).is_err() && bridge.history.is_empty());
        assert!(run_control("click", &json!({"x":-1,"y":40})).is_err());
        assert!(run_control("key", &json!({"key":"Return"})).is_err());
        assert_eq!(
            run_control("key", &json!({"key":"Space","plugin_gui_id":"test"}))
                .unwrap()
                .1,
            json!({"datamodel_type":"Client","actions":[{"action":"keyPress","key_code":"Space"}]})
        );
    }
    #[test]
    fn rollback_compares_the_actual_clamped_result_and_target_name() -> Result<()> {
        let r = Review {
            ticket: nonce(),
            edit: json!({"path":["Workspace","Old"],"class":"Part","kind":"set","key":"Name","expected":"Old","value":"New"}),
            preview: json!({"label":"Set Name","before":"Old","after":"New","reversible":true}),
            expires: Instant::now(),
            undo: None,
        };
        let undo = inverse(&r, &json!({"path":["Workspace","New"],"actual":"New"})).unwrap();
        assert_eq!(undo.edit["expected"], "New");
        assert_eq!(undo.edit["value"], "Old");
        assert_eq!(undo.edit["path"], json!(["Workspace", "New"]));
        Ok(())
    }
}
