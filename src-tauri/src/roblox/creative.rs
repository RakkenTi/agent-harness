//! Build private drafts in the exact formats consumed by Game Wiki and Voice
//! Studio. The caller owns project authorization and the native Save As dialog.
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn plain(text: &str, max: usize) -> bool {
    !text.trim().is_empty()
        && text.trim() == text
        && text.encode_utf16().count() <= max
        && !text.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    id: String,
    version: String,
    kind: String,
    title: String,
    text: String,
    stats: BTreeMap<String, f64>,
}

pub(super) fn document(input: &Value) -> Result<Vec<u8>> {
    let page: Page = serde_json::from_value(input.clone())
        .map_err(|_| anyhow::anyhow!("Review the Game Wiki fields and numeric balance values."))?;
    ensure!(
        (1..=64).contains(&page.id.len())
            && page.id.as_bytes()[0].is_ascii_lowercase()
            && page
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "Use a lowercase page ID starting with a letter."
    );
    ensure!(
        (1..=80).contains(&page.version.len())
            && page.version.as_bytes()[0].is_ascii_alphanumeric()
            && page
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "Use a short version label starting with a letter or number."
    );
    ensure!(
        matches!(
            page.kind.as_str(),
            "item" | "character" | "ability" | "enemy" | "mechanic" | "location"
        ) && plain(&page.title, 140)
            && plain(&page.text.replace('\n', " "), 4000),
        "Choose a page type and enter a title and description."
    );
    ensure!(
        (1..=8).contains(&page.stats.len())
            && page.stats.iter().all(|(key, value)| {
                (1..=48).contains(&key.len())
                    && key.trim() == key
                    && key.as_bytes()[0].is_ascii_alphabetic()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" _-".contains(&b))
                    && value.is_finite()
                    && value.abs() <= 1_000_000_000.0
            }),
        "Use up to eight named numeric stats between −1 billion and 1 billion."
    );
    Ok(serde_json::to_vec_pretty(&json!({
        "format":"game-wiki/1", "source":"roblox-studio", "version":page.version,
        "entries":[{
            "id":page.id, "kind":page.kind, "title":page.title, "text":page.text, "stats":page.stats,
            "private":true, "spoiler":false, "unreleased":true
        }]
    }))?)
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Cue {
    Line { speaker: String, text: String },
    Sfx { tenths: u16, text: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    cues: Vec<Cue>,
}

fn cell(text: &str, max: usize) -> bool {
    plain(text, max) && !text.starts_with(['=', '+', '-', '@'])
}

pub(super) fn cues(input: &Value) -> Result<Vec<u8>> {
    let script: Script = serde_json::from_value(input.clone())
        .map_err(|_| anyhow::anyhow!("Review the cue fields and effect durations."))?;
    ensure!((1..=32).contains(&script.cues.len()), "Use 1 to 32 cues.");
    let mut lines = String::new();
    for cue in script.cues {
        match cue {
            Cue::Line { speaker, text } => {
                ensure!(
                    cell(&speaker, 80) && cell(&text, 1000),
                    "Check the speaker and dialogue. Use a single line without tabs or formula prefixes."
                );
                lines.push_str(&format!("{speaker}\t{text}\n"));
            }
            Cue::Sfx { tenths, text } => {
                ensure!(
                    (5..=300).contains(&tenths) && cell(&text, 450),
                    "Describe the effect on one line and choose a duration from 0.5 to 30 seconds."
                );
                lines.push_str(&format!("@sfx\t{}.{}\t{text}\n", tenths / 10, tenths % 10));
            }
        }
    }
    Ok(lines.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_export_is_private_and_rejects_unexpected_metadata() -> Result<()> {
        let mut page = json!({
            "id":"signal-lantern", "kind":"item", "version":"v1.2", "title":"Signal lantern",
            "text":"Marks a dock for the crew.", "stats":{"Radius studs":14.5, "Cooldown seconds":9}
        });
        let result: Value = serde_json::from_slice(&document(&page)?)?;
        assert_eq!(result["format"], "game-wiki/1");
        assert_eq!(result["entries"][0]["private"], true);
        assert_eq!(result["entries"][0]["unreleased"], true);
        assert_eq!(result["entries"][0]["stats"]["Radius studs"], 14.5);
        for (key, value) in [
            ("id", json!("../unsafe")),
            ("version", json!("")),
            ("title", json!("foo\u{202e}bar")),
            ("kind", json!("other")),
            ("stats", json!({"bad.name": 0})),
            ("stats", json!({"x":1e14})),
            ("stats", json!({})),
            ("stats", json!({"x":"4"})),
        ] {
            let original = page[key].take();
            page[key] = value;
            assert!(document(&page).is_err());
            page[key] = original;
        }
        page["private"] = json!(false);
        assert!(document(&page).is_err());
        Ok(())
    }

    #[test]
    fn cue_sheet_accepts_ordered_voice_and_sfx_only() -> Result<()> {
        let mut input = json!({"cues":[
            {"kind":"line","speaker":"Guide","text":"At the dock."},
            {"kind":"sfx","tenths":15,"text":"Brass latch clicks."}
        ]});
        assert_eq!(
            cues(&input)?,
            b"Guide\tAt the dock.\n@sfx\t1.5\tBrass latch clicks.\n"
        );
        for text in ["x\ty", "x\n@sfx", "", "=formula", " +1", "@sfx"] {
            input["cues"][0]["text"] = json!(text);
            assert!(cues(&input).is_err());
        }
        input["cues"][0]["text"] = json!("Ready.");
        input["cues"][1]["tenths"] = json!(301);
        assert!(cues(&input).is_err());
        input["cues"][1]["tenths"] = json!(5);
        input["cues"][1]["voiceId"] = json!("unknown");
        assert!(cues(&input).is_err());
        assert!(cues(&json!({"cues":[]})).is_err());
        Ok(())
    }
}
