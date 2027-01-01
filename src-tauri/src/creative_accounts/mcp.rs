//! A small, closed MCP client. Remote schemas can remove a capability, never
//! introduce a route, a new argument, a URL, or an instruction to execute.
use super::{Http, Provider, Reply};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

mod catalog;
mod generation;
mod results;
#[cfg(test)]
mod tests;
mod wire;

type Outcome<T> = Result<T, &'static str>;
pub(super) const SIGN_IN: &str = "Account sign-in expired or was refused. Reconnect this account.";
pub(super) const PERMISSION: &str =
    "This operation is unavailable for the connected account. Review its permissions.";
const INVALID: &str = "The provider returned an unsupported response.";
const UNAVAILABLE: &str =
    "The connected service did not offer this operation in a supported format.";
const UNCONFIRMED: &str = "Suno did not confirm both songs. Credits may have been spent. Check your Suno library before generating again.";
const PAGE_SIZE: usize = 10;

#[derive(Serialize, Clone)]
pub(super) struct Capabilities {
    pub(super) balance: bool,
    pub(super) library: bool,
    pub(super) create: bool,
    pub(super) generate: bool,
    pub(super) items: bool,
    pub(super) tools: Vec<String>,
}

#[derive(Serialize, Clone)]
pub(super) struct Balance {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) remaining: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) limit: Option<u64>,
    pub(super) unit: String,
}

#[derive(Serialize, Clone)]
pub(super) struct Song {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) status: String,
}

#[derive(Serialize, Clone)]
pub(super) struct Item {
    pub(super) label: String,
    pub(super) status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) choice: Option<String>,
}

#[derive(Serialize, Clone)]
pub(super) struct Receipt {
    pub(super) id: String,
    pub(super) kind: String,
}

// No Debug or Serialize. The private session belongs to one provider and
// bearer for its lifetime. The caller owns sign-in and the spending gate.
pub(super) struct Session {
    wire: wire::Client,
    tools: catalog::Tools,
    generation: std::sync::Mutex<generation::State>,
}

pub(super) fn connect(http: &dyn Http, provider: Provider, token: &str) -> Outcome<Session> {
    let wire = wire::Client::connect(http, provider, token)?;
    let tools = catalog::discover(&wire, http, token)?;
    Ok(Session {
        wire,
        tools,
        generation: Default::default(),
    })
}

impl Session {
    pub(super) fn capabilities(&self) -> Capabilities {
        self.tools.capabilities()
    }

    pub(super) fn balance(&self, http: &dyn Http, token: &str) -> Outcome<Balance> {
        let tool = self.tools.balance.ok_or(UNAVAILABLE)?;
        let result = self.wire.call(http, token, tool, json!({}))?;
        results::balance(self.wire.provider, &result)
    }

    pub(super) fn library(&self, http: &dyn Http, token: &str) -> Outcome<Vec<Song>> {
        let tool = self.tools.library.ok_or(UNAVAILABLE)?;
        let result = self
            .wire
            .call(http, token, tool, json!({"limit":PAGE_SIZE}))?;
        results::songs(&result, false, token, self.wire.session())
    }

    pub(super) fn items(&self, http: &dyn Http, token: &str) -> Outcome<Vec<Item>> {
        let tool = self.tools.items.ok_or(UNAVAILABLE)?;
        let args = match tool {
            "list_tasks" | "creative_list_voices" => json!({"page_size":PAGE_SIZE}),
            "voices_list_mine" => json!({"limit":PAGE_SIZE}),
            _ => return Err(UNAVAILABLE),
        };
        let mut state = self.generation.try_lock().map_err(|_| UNAVAILABLE)?;
        if tool == "creative_list_voices" {
            state.replace_voices(&[]);
        }
        let result = self.wire.call(http, token, tool, args)?;
        let mut items = results::items(tool, &result, token, self.wire.session())?;
        if tool == "creative_list_voices" {
            if self.tools.generate.is_none() {
                for item in &mut items {
                    item.choice = None;
                }
            }
            state.replace_voices(&items);
        }
        Ok(items)
    }

    pub(super) fn create(
        &self,
        http: &dyn Http,
        token: &str,
        description: &str,
        instrumental: bool,
    ) -> Outcome<Vec<Song>> {
        let (tool, limits) = self.tools.create.clone().ok_or(UNAVAILABLE)?;
        if description.trim().is_empty()
            || !limits.contains(&description.chars().count())
            || description
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            || description.contains(token)
        {
            return Err("Review the description and keep it within the supported length.");
        }
        // Each approval covers one simple, standard two-song submission.
        // Never retry or poll after an ambiguous result, even with this key.
        let args = json!({
            "description":description, "instrumental":instrumental,
            "idempotency_key":Uuid::new_v4().to_string()
        });
        self.wire
            .call(http, token, tool, args)
            .and_then(|v| results::songs(&v, true, token, self.wire.session()))
            .map_err(|e| match e {
                SIGN_IN | PERMISSION => e,
                _ => UNCONFIRMED,
            })
    }
}
