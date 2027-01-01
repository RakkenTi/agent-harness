//! Local classification of requests, separate from permission and worker limits.
//! Detect the requested result at clause boundaries. A verb mentioned as the
//! subject of a question is different from a second instruction to act.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Default)]
pub(super) struct Intent {
    pub read_only: bool,
    pub single: bool,
    pub parallel: bool,
    pub requested: Option<usize>,
    pub actions: String,
    pub jobs: usize,
    pub sequential: bool,
}

pub(super) fn inspect(lower: &str) -> Intent {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[;?!\n]+|\.\s+|,\s*|\s+(?:and|then|but|also|afterwards)\s+)").unwrap()
    });
    static LEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:(?:and|then|also|please|just|only|briefly|first|next|finally|now|go ahead and|(?:can|could|would|will) you|i (?:want|need) you to)\s+)+"
    ).unwrap()
    });
    static QUERY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:explain|describe|inspect|identify|list|outline|review|audit|investigate|analy[sz]e|summari[sz]e|compare|diagnose|assess|evaluate|recommend|suggest|find|locate|show|tell|clarify|check|verify|trace|look into|walk me through|help me understand|give me (?:a |an )?(?:summary|explanation|overview|plan|report|update|example|prompt))\b"
    ).unwrap()
    });
    static QUESTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:who|what|when|where|why|how|which|whose|is|are|was|were|does|did|do|has|have|can|could|would|will|should|may|am)\b"
    ).unwrap()
    });
    static LOOKUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:look up|pull up|fetch|retrieve|get|give me|bring up|read)\s+(?:(?:my|our|assigned|the|me|a|an|all|available|current|pending|open|latest|active|project|linked|connector|next|list of|to do)\s+)*(?:tasks?|work items?|queue|assignments?|to-?dos?)\b").unwrap()
    });
    static CHANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:fix|repair|change|modify|edit|implement|make|create|build|add|remove|delete|move|replace|rename|rework|rewrite|write|patch|apply|generate|save|export|update|upgrade|improve|optimi[sz]e|install|run|execute|test|deploy|publish|release|integrate|refactor|migrate|design|draw|paint|model|animate|render|produce|correct|resolve|address|commit|push|open|launch|set up|configure|enable|disable|do it|go ahead|proceed)\b"
    ).unwrap()
    });
    // Restrictions have their own scope. Parse them before dropping negated
    // clauses, independently of job counting or the presence of a question.
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?x)\b(?:",
        r"read(?:\s|-)only(?:\s+(?:please|request|mode))?(?:\s*[^\w\s]|$)",
        r"|no\s+(?:(?:file|code)\s+)?(?:edits|changes|modifications)\b",
        r"|(?:do\s+not|don't|never|without)\s+",
        r"(?:(?:make|making|apply|applying)\s+(?:any\s+)?(?:(?:file|code)\s+)?(?:edits|changes|modifications)\b",
        r"|(?:modify|modifying|change|changing|edit|editing|touch|touching|write\s+to|writing\s+to)",
        r"(?:\s+(?:any\s+|the\s+)?(?:files|anything|code|project|repository|repo))?(?:\s*[^\w\s]|$))",
        r")"
    )).unwrap()
    });
    static SOLO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?x)\b(?:solo\s+only|single\s+(?:worker|agent)|one\s+(?:worker|agent)\s+(?:only|please)",
        r"|(?:use|with)\s+(?:a\s+)?(?:single|one)\s+(?:worker|agent)",
        r"|(?:no|do\s+not|don't|never|without|avoid)\b[^.!?;\n]{0,160}?",
        r"\b(?:delegat(?:e|ing|ion)|paralleliz\w*|swarms?|(?:sub(?:\s|-)?)?agents?|workers?))\b"
    )).unwrap()
    });
    static INDIRECT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:explain|describe|show|tell|outline|summari[sz]e|help me understand|walk me through)\b.{0,60}\b(?:how|why|whether|when|if)\b"
    ).unwrap()
    });
    static TEAM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"\b(?:(?:use|start|launch|deploy|form|assign|run|with|as) (?:a |the )?(?:swarm|separate (?:specialists|workers|agents))|(?:split|divide|delegate|parallelize) (?:this|the work|these tasks)|in parallel)\b"
    ).unwrap()
    });
    static COUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:^|\b(?:use|using|with|assign|start|launch|spawn|across|deploy|by|into|want|need)\s+)(\d{1,3})\s+(?:independent\s+)?(?:workers?|agents?)\b"
    ).unwrap()
    });
    static TEAM_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:use|using|with|assign|start|launch|deploy|spawn|run) (?:a |the |one |a single |\d+ )?(?:independent )?(?:swarm|agents?|workers?) (?:to |for )?"
    ).unwrap()
    });
    // Exclude fenced examples and quoted code from routing directives.
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)\x60\x60\x60.*?(?:\x60\x60\x60|$)|\x60[^\x60\n]*\x60").unwrap()
    });
    let normalized = lower.replace('’', "'").replace(['‐', '‑'], "-");
    let text = CODE.replace_all(&normalized, " ");
    let mut result = Intent {
        sequential: [
            "one at a time",
            "sequentially",
            "in sequence",
            "use the output of",
            "using its output",
            "depends on the previous",
            "then use that",
            "in order",
            "single change",
        ]
        .iter()
        .any(|s| text.contains(s)),
        single: SOLO.is_match(&text),
        ..Intent::default()
    };
    if super::reply_format(lower) {
        return Intent {
            read_only: true,
            single: true,
            ..Intent::default()
        };
    }
    let mut query = false;
    let mut change = false;
    for sentence in text
        .split(['?', '!', '\n', ';'])
        .flat_map(|line| line.split(". "))
    {
        let mut question = false;
        for (index, part) in BREAK.split(sentence).enumerate() {
            let part = part.trim_start_matches(|c: char| !c.is_alphanumeric());
            if part.is_empty() {
                continue;
            }
            let clause = LEAD.replace(part, "");
            if index == 0 {
                question = QUESTION.is_match(&clause) || INDIRECT.is_match(&clause);
            }
            // A question can mention a team size, parallelism or a series of
            // actions without requesting any of them.
            if question {
                query = true;
                // A new directed request can follow a question in the same sentence.
                if index == 0 || clause == part {
                    continue;
                }
                question = false;
            }
            if clause.starts_with("don't ") || clause.starts_with("do not ") {
                continue;
            }
            result.parallel |= TEAM.is_match(&clause);
            if let Some(count) = COUNT.captures(&clause) {
                result.requested = count[1].parse().ok();
            }
            let action = TEAM_PREFIX.replace(&clause, "");
            let action = LEAD.replace(&action, "");
            // A dependency can introduce the next action through an
            // infinitive ("use the result to ...", "proceed to ...").
            let instruction = if action.starts_with("use ") || action.starts_with("proceed ") {
                action
                    .split_once(" to ")
                    .map_or(action.as_ref(), |(_, next)| next)
            } else {
                action.as_ref()
            };
            let produces = CHANGE.is_match(instruction);
            let inspects = QUERY.is_match(instruction) || LOOKUP.is_match(instruction);
            change |= produces;
            query |= inspects;
            result.jobs += usize::from(produces || inspects);
            if !result.actions.is_empty() {
                result.actions.push_str(" and ");
            }
            result.actions.push_str(&action);
        }
    }
    result.read_only =
        LIMIT.is_match(&text) || (!change && (query || text.trim_end().ends_with('?')));
    result
}
