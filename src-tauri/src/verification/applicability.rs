//! Choose checks from the deliverable and the runtime that can exercise it.
use super::{Asset, asset};
use std::collections::BTreeSet;

// Compare whole words, including file-name components and camelCase names.
// A path such as dashboard.ts has no dash action or animation.
fn words(value: &str) -> String {
    let mut out = String::from(" ");
    let mut previous_lower = false;
    for c in value.chars() {
        if c.is_alphanumeric() {
            if previous_lower && c.is_uppercase() {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
        previous_lower = c.is_lowercase();
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

// Ignore only unambiguous exclusions in prose. The prompt, explicit checks,
// planned outputs and actual files still reach their respective consumers.
fn evidence_terms(value: &str) -> std::borrow::Cow<'_, str> {
    static EXCLUDED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?ix)\b(?:no|without|avoid|do\s+not\s+(?:add|include|create|generate))\s+(?:(?:any|background|additional|a|an)\s+)?(?:(?:text\s+overlays?|captions?|titles?|voiceovers?|music|audio|sounds?|sfx|sound\s+effects?)\s*(?:,\s*(?:(?:and|or)\s+)?|(?:and|or)\s+))*(?:music|audio|sound\s+effects?|sounds?|sfx|soundtrack|synchroni[sz]ed\s+(?:movement|motion))\b"
    ).unwrap()
    });
    EXCLUDED.replace_all(value, " ")
}
pub(super) fn export_rate(value: &str) -> bool {
    static RATE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\b\d{1,3}(?:\.\d+)?\s*fps\b").unwrap());
    RATE.is_match(value)
}

pub(super) fn for_project(
    paths: &[String],
    objective: &str,
    explicit: &[String],
    godot: bool,
) -> Vec<String> {
    let suffix = |exts: &[&str]| {
        paths.iter().any(|path| {
            path.rsplit_once('.')
                .is_some_and(|(_, ext)| exts.iter().any(|e| ext.eq_ignore_ascii_case(e)))
        })
    };
    let scene = suffix(&["tscn", "scn"]);
    let engine = scene || suffix(&["gd", "tres", "godot", "gdshader"]);
    let actions = crate::execution::assignment_actions(&evidence_terms(objective));
    let brief = words(&actions);
    let path_words = words(&paths.join(" "));
    let says = |terms: &[&str]| terms.iter().any(|v| brief.contains(&format!(" {v} ")));
    let mentions = |terms: &[&str]| {
        says(terms) || terms.iter().any(|v| path_words.contains(&format!(" {v} ")))
    };
    let game = godot
        || engine
        || mentions(&[
            "gameplay",
            "in game",
            "godot",
            "player controller",
            "game engine",
        ]);
    let support = crate::execution::support_work(&actions, false);
    // Outside an engine a source name like test_sprite.py is not a
    // production brief. Keep actual media types and explicit checks.
    let media_mentions = |terms: &[&str]| {
        if game {
            mentions(terms)
        } else {
            !support && says(terms)
        }
    };
    let docs = paths.iter().all(|p| super::runtime::documentation(p));
    let typed = |kind| paths.iter().any(|p| asset(p) == Some(kind));
    let named = |key| explicit.iter().any(|v| v.trim() == key);

    let hitbox = named("hitbox") || mentions(&["hitbox", "hitboxes", "hit box", "hurtbox"]);
    let output = crate::execution::production(&actions);
    let motion = !support && output.motion
        || hitbox
        || named("motion")
        || typed(Asset::Motion)
        || media_mentions(&[
            "animation",
            "animations",
            "animate",
            "animated",
            "vfx",
            "particle effect",
            "particle system",
            "spell effect",
            "motion graphics",
            "attack telegraph",
            "motion capture",
            "dash ability",
            "dash timing",
            "moving sprite",
        ])
        || says(&[
            "verify motion",
            "verify movement",
            "video capture",
            "record playback",
        ])
        || game
            && mentions(&[
                "motion",
                "spell",
                "spells",
                "transition",
                "telegraph",
                "dash",
                "particle",
                "particles",
                "projectile",
                "keyframes",
            ]);
    let create = !support
        && says(&[
            "draw",
            "design",
            "create",
            "redraw",
            "redesign",
            "render",
            "produce",
            "illustrate",
            "generate",
            "model",
            "sculpt",
            "paint",
            "synthesize",
            "synthesise",
            "from scratch",
        ]);
    let visual = !support && output.visual
        || motion
        || scene
        || named("visual")
        || named("audiovisual")
        || paths.iter().any(|p| {
            matches!(
                asset(p),
                Some(Asset::Model | Asset::Image | Asset::Material)
            )
        })
        || media_mentions(&[
            "3d model",
            "3d mesh",
            "3d scene",
            "3d modelling",
            "3d modeling",
            "illustration",
            "sprite",
            "sprites",
            "texture",
            "textures",
            "portrait",
            "pixel art",
            "vector art",
            "concept art",
            "shader",
            "shaders",
            "material preview",
            "visual effect",
            "visual effects",
            "procedural art",
        ])
        || says(&[
            "verify visual",
            "visual check",
            "visual review",
            "visual design",
            "static visual",
            "visual appearance",
            "compare screenshots",
            "create graphics",
            "original graphics",
            "new graphics",
            "render the scene",
            "redesign the interface",
            "screen layout",
            "change the appearance",
            "design a logo",
            "draw an icon",
        ])
        || create
            && says(&[
                "art",
                "artwork",
                "icon",
                "icons",
                "logo",
                "graphics",
                "illustrations",
                "textures",
                "3d character",
                "3d asset",
                "3d environment",
                "3d assets",
                "visual",
                "visuals",
            ])
        || game
            && mentions(&[
                "visual",
                "graphics",
                "menu",
                "ui",
                "hud",
                "screen",
                "appearance",
                "interface",
            ]);
    let audio = !support && output.audio
        || typed(Asset::Sound)
        || named("audio")
        || named("audiovisual")
        || media_mentions(&[
            "sfx",
            "foley",
            "sound effect",
            "sound effects",
            "sound design",
            "sound cue",
            "audio cue",
            "soundtrack",
            "soundscape",
            "procedural audio",
        ])
        || says(&[
            "verify sound",
            "verify audio",
            "new sound",
            "new audio",
            "generate audio",
            "create audio",
            "synthesize audio",
            "synthesise audio",
            "audio playback",
            "audio levels",
            "compose music",
            "play a sound",
            "check the sound",
            "with sound",
            "with audio",
            "synchronized audio",
        ])
        || create && says(&["audio", "sound", "sounds", "music"])
        || game && mentions(&["sound", "sounds", "audio", "music"]);
    // A business application's network client and performance tests belong to
    // its own runtime suite. A request for real player sync or frame timing
    // requires that evidence even if a suitable capture engine is unavailable.
    let multiplayer = mentions(&[
        "multiplayer",
        "host and guest",
        "late join",
        "both players",
        "two players",
        "networked gameplay",
        "player synchronization",
    ]) || game && mentions(&["network", "networked", "reconnect", "rpc"]);
    let video = typed(Asset::Motion)
        || says(&[
            "video",
            "movie",
            "animation",
            "blender",
            "mp4",
            "cinematic",
            "showcase",
            "clip",
            "export",
        ]);
    let timing = (mentions(&["fps"])
        && (game
            || !video
            || !export_rate(objective)
            || mentions(&[
                "benchmark",
                "measure fps",
                "minimum fps",
                "real time",
                "performance",
                "stutter",
            ])))
        || mentions(&[
            "frame time",
            "frame timing",
            "frame rate",
            "framerate",
            "frame pacing",
        ])
        || game && mentions(&["performance", "benchmark", "stutter"]);
    let mut checks = BTreeSet::from(["ownership".to_owned(), "diff".to_owned()]);
    for (needed, kind) in [
        (!docs, "runtime"),
        (engine, "parser"),
        (visual, "visual"),
        (motion, "motion"),
        (hitbox, "hitbox"),
        (audio, "audio"),
        (visual && audio, "audiovisual"),
        (multiplayer, "multiplayer"),
        (timing, "performance"),
    ] {
        if needed {
            checks.insert(kind.into());
        }
    }
    checks.extend(
        explicit
            .iter()
            .map(|e| e.trim())
            .filter(|e| !e.is_empty())
            .map(str::to_owned),
    );
    checks.into_iter().collect()
}

pub(super) fn linked_timing(objective: &str) -> bool {
    let text = words(&evidence_terms(objective));
    [
        "sync",
        "synchronize",
        "synchronise",
        "synchronized",
        "synchronised",
        "audiovisual",
        "impact",
        "simultaneous",
        "timed cue",
        "in time",
        "at the same time",
    ]
    .iter()
    .any(|w| text.contains(&format!(" {w} ")))
}
