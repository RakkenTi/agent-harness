//! The question selects a fixed read. Its text is never passed to the adapter.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Query {
    Tasks,
    Outstanding,
    Queue,
    Designs,
    Library,
    Unknown,
}

impl Query {
    pub(super) fn tasks(self) -> bool {
        matches!(self, Self::Tasks | Self::Outstanding)
    }
    pub(super) fn read(self) -> Option<Read> {
        Some(match self {
            Self::Tasks | Self::Outstanding => Read::Tasks,
            Self::Queue => Read::Queue,
            Self::Designs => Read::Designs,
            Self::Library => Read::Library,
            Self::Unknown => return None,
        })
    }
}

fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|v| !v.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}
fn source(value: &str, metadata: &Value) -> bool {
    if matches!(
        value,
        "connector" | "project connector" | "linked source" | "linked workspace"
    ) {
        return true;
    }
    let connector = words(s(&metadata["connector"], "name"));
    let adapter = words(s(metadata, "name"));
    [connector, adapter].iter().any(|name| {
        !name.is_empty()
            && (name == value
                || name.split_whitespace().next().is_some_and(|word| {
                    word.chars().count() >= 3
                        && !matches!(word, "the" | "our" | "project" | "local" | "task" | "my")
                        && word == value
                }))
    })
}

pub(super) fn parse(text: &str, metadata: &Value) -> Option<Query> {
    if text.len() > 512 || text.contains(['\n', '\r', ';', '\u{0060}']) {
        return None;
    }
    let normalized = words(text);
    let mut rest = normalized.as_str();
    for prefix in [
        "please ",
        "could you ",
        "can you ",
        "will you ",
        "would you ",
        "please ",
        "go ahead and ",
    ] {
        if let Some(body) = rest.strip_prefix(prefix) {
            rest = body;
        }
    }
    let verb = [
        "get ",
        "retrieve ",
        "list ",
        "pull ",
        "fetch ",
        "show ",
        "find ",
        "display ",
        "give ",
        "read ",
        "check ",
        "verify ",
        "refresh ",
        "what tasks do i have ",
        "tell ",
        "what are ",
        "which are ",
        "what s on ",
        "what is on ",
        "do i have ",
    ]
    .into_iter()
    .find_map(|p| rest.strip_prefix(p))?;
    let mut tokens = verb.split_whitespace().collect::<Vec<_>>();
    if tokens.len() > 35 {
        return None;
    }
    let kind = if rest.starts_with("what tasks do i have ")
        || tokens.contains(&"tasks")
        || tokens.windows(2).any(|w| w == ["task", "list"])
    {
        if tokens.iter().any(|v| {
            matches!(
                *v,
                "outstanding"
                    | "remaining"
                    | "pending"
                    | "open"
                    | "unfinished"
                    | "incomplete"
                    | "active"
            )
        }) {
            Query::Outstanding
        } else {
            Query::Tasks
        }
    } else if tokens.contains(&"queue") || tokens.contains(&"requests") {
        Query::Queue
    } else if tokens.contains(&"designs") {
        Query::Designs
    } else if tokens.contains(&"library") || tokens.contains(&"entries") {
        Query::Library
    } else {
        return None;
    };
    let explicit = tokens
        .iter()
        .any(|v| matches!(*v, "connector" | "from" | "portal" | "linked"));
    tokens.retain(|v| {
        !matches!(
            *v,
            "for"
                | "me"
                | "i"
                | "all"
                | "of"
                | "my"
                | "our"
                | "the"
                | "a"
                | "an"
                | "any"
                | "current"
                | "currently"
                | "latest"
                | "outstanding"
                | "remaining"
                | "pending"
                | "open"
                | "unfinished"
                | "incomplete"
                | "active"
                | "assigned"
                | "to"
                | "tasks"
                | "task"
                | "list"
                | "queue"
                | "designs"
                | "requests"
                | "writing"
                | "library"
                | "entries"
                | "from"
                | "on"
                | "in"
                | "using"
                | "via"
                | "with"
                | "through"
                | "please"
                | "now"
                | "right"
                | "today"
                | "this"
        )
    });
    let subject = tokens.join(" ");
    if source(&subject, metadata)
        || ["project ", "connector ", "plugin "].iter().any(|prefix| {
            subject
                .strip_prefix(*prefix)
                .is_some_and(|v| source(v, metadata))
        })
        || [" connector", " plugin", " project", " workspace", " portal"]
            .iter()
            .any(|suffix| {
                subject
                    .strip_suffix(*suffix)
                    .is_some_and(|v| source(v, metadata))
            })
    {
        return Some(kind);
    }
    // Local project requests are unrelated. Keep clearly named but missing
    // integrations local too, including when their package is unavailable.
    let local = tokens.iter().any(|v| {
        matches!(
            *v,
            "project"
                | "chat"
                | "file"
                | "files"
                | "folder"
                | "branch"
                | "repository"
                | "repo"
                | "code"
                | "board"
                | "sprint"
                | "week"
                | "yesterday"
                | "history"
        )
    });
    let named = kind.tasks()
        && tokens.len() <= 3
        && verb.contains("my ")
        && verb.ends_with(" tasks")
        && text.split(|c: char| !c.is_alphanumeric()).any(|part| {
            part.starts_with(char::is_uppercase) && tokens.contains(&part.to_lowercase().as_str())
        });
    if (explicit || named) && !local && !subject.is_empty() {
        return Some(Query::Unknown);
    }
    None
}

pub(super) fn candidate(req: &crate::Request) -> Option<Query> {
    let crate::Action::Send { text, .. } = &req.action else {
        return None;
    };
    parse(text, &crate::extensions::metadata())
}

pub(super) fn current_permission(req: &crate::Request, p: &Value) -> bool {
    matches!(&req.action,crate::Action::Send{options,..} if options.permission.is_none_or(|n|Some(n)==p["permission"].as_i64()))
}

pub(super) fn eligible(req: &crate::Request) -> bool {
    let crate::Action::Send {
        text,
        options,
        attachments,
    } = &req.action
    else {
        return false;
    };
    attachments.is_empty()
        && options.hub.is_none()
        && options.after.is_none()
        && !options.text_research
        && !options.roblox_team
        && !options.review_routes
        && options.target.is_empty()
        && matches!(options.route.as_str(), "" | "auto" | "queue")
        && matches!(options.mode.as_str(), "" | "auto" | "solo")
        && options.assignments.is_empty()
        && options.paths.is_empty()
        && options.checks.is_empty()
        && secrets::redact(text) == *text
        && crate::plan::validate_options(options).is_ok()
}
