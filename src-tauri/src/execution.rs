use crate::{
    plan,
    policy::{Operation, Policy},
    store::*,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Copy, Default, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Auto,
    Standard,
    Persistent,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub resolved_mode: Mode,
    pub mode_reason: &'static str,
}

// Source files can be the artwork. A rendering API alone is equally common
// in routine maintenance, so require a request to create something with it.
fn visual_request(normal: &str) -> bool {
    let words = normal
        .split(|c: char| !c.is_alphanumeric())
        .collect::<HashSet<_>>();
    let has = |terms: &[&str]| terms.iter().any(|term| words.contains(term));
    // Identify the requested output even when the worker owns only code.
    // Format names and rendering libraries are additional clues, never prerequisites.
    let visual = visual_subject(normal, &words)
        || has(&[
            "art",
            "artwork",
            "graphic",
            "graphics",
            "visual",
            "visuals",
            "illustration",
            "illustrations",
            "image",
            "images",
            "picture",
            "pictures",
            "portrait",
            "poster",
            "wallpaper",
            "logo",
            "logos",
            "sprite",
            "sprites",
            "spritesheet",
            "spritesheets",
            "icon",
            "icons",
            "texture",
            "textures",
            "drawing",
            "drawings",
            "painting",
            "paintings",
            "landscape",
            "scenery",
            "skybox",
            "sketch",
            "pixel",
            "pixels",
            "bitmap",
            "bitmaps",
            "raster",
            "silhouette",
            "photograph",
            "illustrate",
            "thumbnail",
            "decal",
            "emblem",
            "banner",
            "diagram",
            "illustrated",
            "artistic",
            "tilemap",
            "tileset",
            "pixelart",
            "png",
            "jpeg",
            "jpg",
            "webp",
            "svg",
            "mesh",
            "meshes",
            "sculpture",
        ]);
    let medium = has(&[
        "pillow",
        "pil",
        "aggdraw",
        "inkscape",
        "cairosvg",
        "imagebitmap",
        "canvas",
        "canvas2d",
        "offscreencanvas",
        "webgl",
        "webgl2",
        "webgpu",
        "svg",
        "p5",
        "pixijs",
        "processingjs",
        "java2d",
        "blender",
        "opengl",
        "cairo",
        "skia",
        "pygame",
        "turtle",
        "drawlist",
        "path2d",
    ]) || [
        "three.js",
        "threejs",
        "vector art",
        "vector shapes",
        "vector paths",
        "2d context",
        "bezier paths",
        "bézier paths",
        "html5 canvas",
        "drawing api",
    ]
    .iter()
    .any(|term| normal.contains(term));
    let draw = has(&[
        "draw",
        "draws",
        "drawing",
        "redraw",
        "sketch",
        "illustrate",
        "paint",
        "sculpt",
        "depict",
        "depicts",
    ]);
    let fresh = has(&["original", "new"])
        || [
            "from scratch",
            "blank canvas",
            "blank slate",
            "from zero",
            "from the ground up",
        ]
        .iter()
        .any(|term| normal.contains(term));
    let produces = has(&[
        "draw",
        "paint",
        "animate",
        "render",
        "renders",
        "model",
        "design",
        "make",
        "create",
        "craft",
        "generate",
        "produce",
        "illustrate",
        "depict",
        "compose",
        "sketch",
        "sculpt",
        "construct",
        "author",
        "recreate",
        "build",
    ]);
    let directed = draw
        || produces
        || fresh
            && has(&[
                "implement",
                "code",
                "write",
                "develop",
                "original",
                "procedural",
                "procedurally",
            ]);
    let depicting = has(&["draw", "sketch", "paint", "illustrate", "depict", "sculpt"])
        && !has(&["card", "cards", "lottery", "winner", "winners"]);
    let modeling = fresh
        && request_start(normal).starts_with("model ")
        && !has(&[
            "data",
            "schema",
            "database",
            "table",
            "entity",
            "function",
            "regression",
            "probability",
            "risk",
            "traffic",
            "cost",
            "costs",
            "population",
            "statistical",
            "statistic",
            "business",
            "domain",
            "process",
            "workflow",
            "prediction",
            "distribution",
            "market",
            "machine",
            "learning",
            "network",
            "financial",
            "mathematical",
            "algorithm",
            "language",
            "llm",
        ]);
    depicting || modeling || draw && fresh || (visual || medium) && directed
}

// An assignment can request sound synthesis through source code. Distinguish producing a cue from
// routine maintenance of the playback and analysis tools.
fn sound_request(normal: &str) -> bool {
    let words = normal
        .split(|c: char| !c.is_alphanumeric())
        .collect::<HashSet<_>>();
    let has = |terms: &[&str]| terms.iter().any(|term| words.contains(term));
    let sound = has(&[
        "sound",
        "sounds",
        "audio",
        "sfx",
        "foley",
        "soundscape",
        "chime",
        "chimes",
        "sonify",
        "sonification",
        "thunder",
        "thunderclap",
        "whoosh",
        "footsteps",
        "footstep",
        "chord",
        "beep",
        "chirp",
        "clang",
        "rumble",
        "swoosh",
        "timbre",
        "jingle",
        "melody",
        "ringtone",
        "percussion",
        "drumbeat",
        "siren",
        "roar",
        "footfalls",
        "ambience",
        "ambiance",
        "soundtrack",
        "oscillator",
        "waveform",
        "wav",
        "ogg",
        "webaudio",
        "audiocontext",
        "tonejs",
    ]) || normal.contains("tone.js");
    sound
        && (has(&[
            "create",
            "make",
            "design",
            "generate",
            "produce",
            "compose",
            "synthesize",
            "synthesise",
            "craft",
            "render",
            "sonify",
            "procedural",
            "original",
            "record",
            "recreate",
        ]) || normal.contains("from scratch")
            || normal.contains("from the ground up"))
}

pub(crate) fn assignment_actions(objective: &str) -> String {
    // Test names and source paths can describe a whole project, including
    // assets assigned to another worker. Exclude identifiers from intent
    // classification before splitting their separators into ordinary words.
    // Keep the original text in the task, instructions and required checks.
    static REFERENCE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            // Require a directory or a test marker. Plain names such as
            // Three.js and Tone.js can identify a creative tool.
            r"(?ix)\b(?:
                (?:[\w.-]+[/\\])+[\w.-]+\.(?:pyw?|pyi|rs|gd|cs|cpp|cc|hpp|h|c|java|kt|ts|tsx|jsx?|mjs|cjs|go|rb|sh|ps1|lua|swift|mdx?|rst)
                | (?:test|spec)[_-][\w-]+
                | [\w-]+[._-](?:test|spec)
            )\b"
        ).expect("source and test references")
    });
    let input = REFERENCE
        .replace_all(objective, "reference")
        .to_lowercase()
        .replace(['–', '—'], ", ")
        .replace(['-', '_', '/'], " ")
        .replace('’', "'");
    requested_work(input.trim()).into_owned()
}

// A media reference in a support brief is not a request to produce that media.
pub(crate) fn support_work(actions: &str, asset: bool) -> bool {
    let action = ["instead, ", "instead ", "only ", "also ", "and ", "just "]
        .iter()
        .fold(actions, |s, prefix| s.strip_prefix(prefix).unwrap_or(s));
    actions.is_empty() || support_only(actions, asset) || support_only(action, asset)
}

// The planner can classify the result even when a specialist uses unfamiliar
// terms. Declared media add obligations, never suppress independent checks.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    Visual,
    Motion,
    Audio,
}

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Production {
    pub visual: bool,
    pub audio: bool,
    pub motion: bool,
}
impl Production {
    pub fn checks(&self) -> Vec<&'static str> {
        [
            (self.visual, "visual"),
            (self.motion, "motion"),
            (self.audio, "audio"),
        ]
        .into_iter()
        .filter_map(|(needed, name)| needed.then_some(name))
        .collect()
    }

    fn declared(task: &Value) -> Self {
        let has = |kind: &str| {
            task["outputs"]
                .as_array()
                .is_some_and(|a| a.iter().any(|k| k == kind))
        };
        Self {
            visual: has("visual") || has("motion"),
            motion: has("motion"),
            audio: has("audio"),
        }
    }
}

// Identify a medium by the requested output or production operation.
// A dimensional object need not have a known name, and a synthesis request
// need not spell out a file format. Keep programming and analysis uses out.
pub(crate) fn production(actions: &str) -> Production {
    let tokens = actions
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<HashSet<_>>();
    let has = |names: &[&str]| names.iter().any(|n| tokens.contains(n));
    let dimensional = has(&["3d", "2d"])
        || ["3 d ", "2 d ", "three dimensional ", "two dimensional "]
            .iter()
            .any(|x| actions.contains(x));
    let computational = has(&[
        "array",
        "arrays",
        "matrix",
        "matrices",
        "tensor",
        "tensors",
        "vector3",
        "quaternion",
        "coordinates",
        "algorithm",
        "algorithms",
        "transformations",
        "indexer",
        "iterator",
        "utility",
        "utilities",
        "structure",
        "struct",
        "database",
        "serializer",
        "allocator",
        "renderer",
        "rasterizer",
        "pathfinding",
        "projection",
        "conversion",
        "equation",
        "interpolation",
        "printer",
        "controller",
        "physics",
        "collision",
        "pipeline",
        "compiler",
        "driver",
        "engine",
        "parser",
        "adapter",
    ]);
    let creates = tokens.iter().any(|word| production_action(word))
        || has(&[
            "original",
            "procedural",
            "procedurally",
            "modeling",
            "modelling",
        ])
        || actions.contains("from scratch");
    let synthesis = has(&[
        "synthesize",
        "synthesise",
        "synthesizing",
        "synthesising",
        "sonify",
    ]) && !has(&[
        "data",
        "dataset",
        "datasets",
        "report",
        "reports",
        "results",
        "findings",
        "notes",
        "research",
        "feedback",
        "summary",
        "summaries",
        "analysis",
        "examples",
        "information",
        "observations",
        "requirements",
        "plan",
        "documents",
        "document",
        "evidence",
        "review",
        "statistics",
        "records",
        "query",
        "tests",
        "logic",
        "expression",
        "protein",
        "chemical",
        "codebase",
        "recommendations",
    ]);
    use crate::verification::{Asset, output_format};
    let format = |kind| tokens.iter().any(|word| output_format(word) == Some(kind));
    let motion = creates
        && (format(Asset::Motion)
            || has(&[
                "animation",
                "animations",
                "animate",
                "animating",
                "animated",
                "cinematic",
                "cinematics",
                "video",
                "videos",
                "footage",
                "timelapse",
                "flipbook",
                "vfx",
                "keyframes",
                "tween",
                "animatic",
                "rotoscope",
                "showreel",
            ])
            || [
                "moving image",
                "frame sequence",
                "time lapse",
                "motion graphics",
                "particle effect",
                "particle system",
                "visual effect",
                "sprite animation",
                "animated sequence",
                "stop motion",
                "looping effect",
                "looping clip",
                "seamless loop",
            ]
            .iter()
            .any(|phrase| actions.contains(phrase)));
    let sound =
        sound_request(actions) || synthesis && !dimensional || creates && format(Asset::Sound);
    let visual = motion
        || visual_request(actions)
        || creates
            && (format(Asset::Image)
                || format(Asset::Material)
                || format(Asset::Model)
                || dimensional && !computational && !sound);
    Production {
        visual,
        audio: sound,
        motion,
    }
}

// These subjects may have no media extension when an artist generates the
// export in code. Both Auto and evidence collection need the same judgement.
fn visual_subject(text: &str, words: &HashSet<&str>) -> bool {
    [
        "watercolor",
        "watercolour",
        "watercolors",
        "watercolours",
        "typography",
        "lettering",
        "typeface",
        "iconography",
        "spritesheets",
        "brushwork",
        "skybox",
        "portraits",
        "sculptures",
        "illustrations",
        "shaders",
        "shader",
        "materials",
        "material",
    ]
    .iter()
    .any(|name| words.contains(name))
        || [
            "low poly",
            "albedo map",
            "normal map",
            "height map",
            "concept art",
            "cel shading",
            "character rig",
            "spell effect",
            "sprite atlas",
        ]
        .iter()
        .any(|name| text.contains(name))
}

// A deliverable may include its own tests. Interpret each directed action,
// keeping the subject of a test separate from an instruction to create it.
fn mentions_art(normal: &str) -> bool {
    let tokens = normal
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<HashSet<_>>();
    let contains = |words: &[&str]| {
        words
            .iter()
            .any(|w| tokens.contains(w) || w.contains(' ') && normal.contains(w))
    };
    let output = production(normal);
    output.visual
        || output.audio
        || visual_subject(normal, &tokens)
        || contains(&[
            "art",
            "artwork",
            "artist",
            "illustration",
            "illustrations",
            "graphic",
            "graphics",
            "icon",
            "icons",
            "sprite",
            "sprites",
            "spritesheet",
            "texture",
            "textures",
            "material",
            "materials",
            "animation",
            "animations",
            "animate",
            "animated",
            "3d prop",
            "3d object",
            "3d models",
            "3d model",
            "3d modelling",
            "3d modeling",
            "3d mesh",
            "3d asset",
            "mesh",
            "meshes",
            "sculpt",
            "modelling",
            "modeling",
            "vfx",
            "visual effect",
            "visual effects",
            "new effects",
            "shader",
            "shaders",
            "particle system",
            "particles",
            "sound effect",
            "sound effects",
            "sfx",
            "sound design",
            "foley",
            "soundscape",
            "audio effect",
            "logo",
            "concept art",
            "portrait",
            "environment art",
            "character design",
            "asset",
            "assets",
            "game art",
            "spell effect",
            "procedural art",
            "skybox",
            "illustrate",
            "albedo map",
            "height map",
            "normal map",
            "character rig",
            "character model",
            "impact sounds",
            "footstep sound",
            "foley sounds",
            "sound cues",
            "audio design",
            "iconography",
            "sprite atlas",
            "concept sketch",
            "rendered artwork",
            "cel shading",
            "vector art",
            "concept artist",
            "cinematic",
            "paint",
            "drawing",
            "drawings",
            "blender model",
            "low poly",
            "model in blender",
            "blender scene",
            "3d scene",
            "3d character",
            "3d environment",
            "particle effect",
            "keyframes",
            "pixel art",
            "poster",
            "sound cue",
            "footstep sounds",
            "procedural audio",
            "particle emitter",
            "sprite sheet",
        ])
        || tokens.contains("model") && contains(&["blender", "sculpt", "3d", "low poly", "mesh"])
}

fn request_start(mut text: &str) -> &str {
    for prefix in [
        "could you ",
        "can you ",
        "would you ",
        "i want you to ",
        "please ",
        "please, ",
        "kindly ",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim_start();
        }
    }
    text
}

fn supporting(intent: &str) -> bool {
    let support_first = [
        "verify ",
        "testing ",
        "checking ",
        "documenting ",
        "reviewing ",
        "validating ",
        "write tests",
        "add tests",
        "add a unit test",
        "write docs",
        "write documentation",
        "update tests",
        "include tests",
        "write a test",
        "test ",
        "review ",
        "inspect ",
        "explain ",
        "audit ",
        "how ",
        "check ",
        "document ",
        "benchmark ",
        "profile ",
        "integrate ",
        "package ",
        "validate ",
        "transcode ",
        "wire ",
        "hook up ",
        "connect ",
        "rename ",
        "move ",
        "remove ",
        "delete ",
        "import ",
        "load ",
        "debug ",
        "lint ",
        "catalog ",
        "list ",
        "compare ",
        "investigate ",
        "measure ",
        "diagnose ",
        "find ",
        "where ",
        "what ",
        "why ",
        "do not create ",
        "don't create ",
        "no new ",
    ]
    .iter()
    .any(|prefix| intent.starts_with(prefix));
    let support = [
        "test suite",
        "tests for",
        "tests of",
        "automated test",
        "integration test",
        "smoke test",
        "coverage for",
        "test plan",
        "test case",
        "test script",
        "test code",
        "test runner",
        "unit test",
        "unit tests",
        "test coverage",
        "regression test",
        "importer",
        "exporter",
        "linter",
        "benchmark",
        "profiling",
        "build script",
        "documentation",
        "integration code",
        "supporting code",
        "asset pipeline",
        "loader",
        "decoder",
        "encoder",
        "file watcher",
        "graphics settings",
        "graphics driver",
        "graphics options",
        "graphics api",
        "memory accounting",
        "memory management",
        "memory usage",
        "event listener",
        "event handler",
        "event binding",
        "playback",
        "routing for",
        "input binding",
        "audio router",
        "audio analyzer",
        "audio analyser",
        "audio library",
        "audio format",
        "audio parser",
        "audio metadata",
        "audio engine",
        "audio player",
        "audio utility",
        "audio processor",
        "audio converter",
        "audio mixer controls",
        "sound settings",
        "sound player",
        "sound library",
        "sound manager",
        "play sound",
        "trigger the existing",
        "resource manager",
        "dependency check",
        "crash guard",
        "null check",
        "pooling",
        "error handling",
        "runtime glue",
        "support code",
        "integration glue",
        "event hookup",
        "type definitions",
        "data schema",
        "log message",
        "error message",
        "loading code",
        "cache manager",
        "serialization",
        "ci pipeline",
        "file paths",
        "path references",
        "rename files",
        "package assets",
        "transcode",
        "metadata only",
        "convert file",
        "reference only",
        "path reference",
        "asset path",
        "asset reference",
        "playback code",
        "asset cache",
        "image cache",
        "image processor",
        "image processing pipeline",
        "image optimization",
        "image viewer",
        "image upload",
        "image download",
        "image converter",
        "image loader",
        "thumbnail converter",
        "file converter",
        "pillow adapter",
        "pillow wrapper",
        "pixel buffer",
        "vector database",
        "vector index",
        "container image",
        "docker image",
        "machine image",
        "disk image",
        "system image",
        "boot image",
        "path lookup",
        "test for the",
        "shader compiler",
        "runtime error",
        "memory leak",
        "null pointer",
        "volume control",
        "test harness",
        "cache invalidation",
        "render loop",
        "drawing tool",
        "drawing library",
        "drawing function for",
        "image resizing",
        "image comparison",
        "image parser",
        "sprite parser",
        "texture parser",
        "animation parser",
        "sound effect parser",
        "sound effect loader",
        "image path",
        "image format",
        "image validation",
        "image compression",
        "image metadata",
        "image processing library",
        "color conversion",
        "draw call",
        "render pipeline",
        "draw loop",
        "render queue",
        "a canvas renderer",
        "a new canvas renderer",
        "a webgl renderer",
        "a new webgl renderer",
        "canvas adapter",
        "canvas wrapper",
        "canvas controller",
        "canvas utility",
        "canvas helper",
        "canvas library",
        "canvas component",
        "rendering engine",
        "renderer from scratch",
        "state machine",
        "file format",
        "compatibility fix",
        "api binding",
        "bindings for",
        "resource path",
        "import settings",
        "test fixture",
    ]
    .iter()
    .any(|phrase| intent.contains(phrase));

    let technical = intent.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word,
            "decoder"
                | "encoder"
                | "codec"
                | "decoders"
                | "encoders"
                | "demuxer"
                | "muxer"
                | "transcoder"
                | "parser"
                | "importer"
                | "loader"
                | "validator"
                | "converter"
                | "reader"
                | "serializer"
        )
    }) || [
        "video player",
        "audio player",
        "media player",
        "animation player",
        "gif player",
        "animation api",
        "image viewer",
        "playback library",
        "file reader",
    ]
    .iter()
    .any(|phrase| intent.contains(phrase));
    support || support_first || technical
}

fn actions() -> &'static regex::Regex {
    static ACTIONS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?:[,;:\n()]+|[.!?]\s+|\s+(?:and(?: then)?|but(?: instead)?|yet|however|nevertheless|also|plus|then|&|as well as|alongside|together with|along with|with|including|include|includes|accompanied by|followed by|in addition to|while|before|after|and also|combined with|as part of)\s+)"
        ).expect("constant action separators")
    });
    &ACTIONS
}

fn production_action(action: &str) -> bool {
    matches!(
        action,
        "draw"
            | "paint"
            | "design"
            | "create"
            | "make"
            | "model"
            | "sculpt"
            | "build"
            | "illustrate"
            | "animate"
            | "generate"
            | "synthesize"
            | "synthesise"
            | "produce"
            | "compose"
            | "author"
            | "craft"
            | "construct"
            | "depict"
            | "render"
            | "sketch"
            | "add"
            | "recreate"
            | "redesign"
            | "rebuild"
            | "remake"
    )
}

// A tool name can contain several words. Find the next independent
// imperative, without treating an infinitive ("do not use X to draw")
// or a negated alternative as a request to produce the output.
fn after_tool_constraint(clause: &str) -> Option<&str> {
    static TOOL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:without|avoid|(?:do not|don't|never|must not) (?:add|use|install|include|require|import|rely on))\s+").expect("tool restriction")
    });
    let clause = request_start(clause);
    let mut rest = &clause[TOOL.find(clause)?.end()..];
    while let Some(end) = rest.find(char::is_whitespace) {
        let word = &rest[..end];
        rest = rest[end..].trim_start();
        let action = rest.split_whitespace().next()?;
        if matches!(
            word,
            "not"
                | "never"
                | "don't"
                | "without"
                | "avoid"
                | "can"
                | "could"
                | "would"
                | "should"
                | "must"
                | "that"
                | "which"
                | "do"
                | "than"
        ) || (matches!(word, "or" | "nor" | "for" | "to") && production_action(action))
            || (word == "to"
                && matches!(
                    action,
                    "help" | "also" | "only" | "actually" | "quickly" | "instead"
                ))
        {
            return Some("");
        }
        if production_action(action)
            || matches!(
                action,
                "test"
                    | "write"
                    | "document"
                    | "verify"
                    | "review"
                    | "fix"
                    | "adjust"
                    | "polish"
                    | "maintain"
                    | "update"
                    | "change"
                    | "tweak"
                    | "implement"
                    | "integrate"
                    | "check"
                    | "refine"
                    | "improve"
            )
        {
            return Some(rest);
        }
    }
    None
}

// A prohibition applies to the action it introduces, not every sentence in
// the objective, checks and specialty. Keep affirmative actions on either
// side of a constraint. The worker always receives the original instructions.
fn requested_work(text: &str) -> std::borrow::Cow<'_, str> {
    static LIMIT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"\b(?:no (?:new|need to|redesign|rebuild|additional|extra)|do not|don't|must not|never|without|avoid|keep the (?:original|current)|preserve the)\b",
        ).expect("constant production constraints")
    });
    if !LIMIT.is_match(text) {
        return text.into();
    }
    // Some fronted constraints omit the comma before the imperative.
    static PREFIX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:without|avoid|no|do not (?:add|use|install)|don't (?:add|use|install)) (?:(?:any|new|extra|more|additional|external|third party|adding|using|installing) )*(?:dependencies|tooling|tools|packages|libraries|files|scripts|plugins)\s+").expect("constant supporting restriction")
    });
    actions()
        .split(text)
        .map(|clause| {
            let clause = clause.trim();
            let part = after_tool_constraint(clause)
                .or_else(|| PREFIX.find(clause).map(|m| &clause[m.end()..]))
                .unwrap_or(clause);
            LIMIT.find(part).map_or(part, |m| &part[..m.start()]).trim()
        })
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(". ")
        .into()
}

// Size and style describe the requested output. Neither establishes that
// the output already exists. Decide which action the worker owns before
// considering references to approved source material or a small canvas.
fn creates_deliverable(text: &str, asset: bool) -> bool {
    actions().split(text).any(|part| {
        let part = request_start(part.trim());
        if supporting(part) {
            return false;
        }
        let mut words = part.split_whitespace();
        let Some(action) = words.next() else {
            return false;
        };
        if !production_action(action) {
            return false;
        }
        let subject = words
            .take_while(|v| {
                !matches!(
                    *v,
                    "in" | "using"
                        | "from"
                        | "to"
                        | "based"
                        | "following"
                        | "on"
                        | "like"
                        | "for"
                        | "matching"
                        | "into"
                )
            })
            .collect::<Vec<_>>();
        if subject.is_empty()
            || subject.iter().any(|v| {
                matches!(
                    *v,
                    "tweak"
                        | "tweaks"
                        | "edits"
                        | "edit"
                        | "change"
                        | "changes"
                        | "adjustment"
                        | "adjustments"
                        | "fix"
                        | "fixes"
                        | "improvement"
                        | "improvements"
                        | "correction"
                        | "corrections"
                        | "touchup"
                        | "update"
                        | "revision"
                        | "polish"
                )
            })
        {
            return false;
        }
        let distinct = subject.iter().any(|v| {
            matches!(
                *v,
                "new" | "original" | "fresh" | "another" | "different" | "second"
            )
        });
        let creates = matches!(
            action,
            "draw"
                | "paint"
                | "sculpt"
                | "design"
                | "model"
                | "create"
                | "synthesize"
                | "synthesise"
                | "compose"
                | "illustrate"
                | "depict"
                | "sketch"
                | "generate"
                | "craft"
        );
        let existing = subject.iter().any(|v| {
            matches!(
                *v,
                "existing" | "current" | "approved" | "accepted" | "same"
            )
        });
        // A direct creative object can be singular, plural or numbered.
        // Count words and articles do not establish prior ownership.
        let direct = creates
            || matches!(
                action,
                "make" | "produce" | "build" | "construct" | "animate" | "author"
            );
        let editing = subject.iter().any(|v| {
            matches!(
                *v,
                "darker"
                    | "lighter"
                    | "brighter"
                    | "quieter"
                    | "louder"
                    | "smaller"
                    | "larger"
                    | "bigger"
                    | "shorter"
                    | "longer"
            )
        });
        distinct && (creates || action == "build" || mentions_art(&subject.join(" ")))
            || !existing && !editing && direct && (asset || mentions_art(part))
    })
}

fn replaces_assignment(text: &str) -> bool {
    let text = request_start(text);
    [
        "instead ",
        "instead,",
        "only ",
        "just ",
        "do not ",
        "don't ",
        "stop ",
        "switch to ",
        "replace the assignment",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
        || text.ends_with(" instead")
        || text.ends_with(" instead.")
}

fn support_only(text: &str, asset: bool) -> bool {
    let mut clauses = actions()
        .split(text)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(request_start);
    let first = clauses.next().unwrap_or(text);
    if !supporting(first) {
        return false;
    }
    for clause in clauses {
        if supporting(clause) {
            continue;
        }
        let action = clause.split_whitespace().next().unwrap_or_default();
        let creative = matches!(
            action,
            "draw"
                | "drawing"
                | "paint"
                | "painting"
                | "model"
                | "modeling"
                | "modelling"
                | "animate"
                | "animating"
                | "sculpt"
                | "sculpting"
                | "illustrate"
                | "illustrating"
                | "synthesize"
                | "synthesise"
                | "synthesizing"
                | "redesign"
                | "recreate"
                | "render"
                | "rendering"
        );
        let produce = matches!(
            action,
            "create"
                | "creating"
                | "author"
                | "authoring"
                | "make"
                | "making"
                | "produce"
                | "producing"
                | "generate"
                | "generating"
                | "build"
                | "building"
                | "design"
                | "designing"
                | "rebuild"
                | "implement"
                | "implementing"
                | "develop"
                | "developing"
                | "add"
                | "adding"
                | "craft"
                | "write"
                | "writing"
                | "code"
                | "coding"
        );
        if creative
            || (produce
                && (mentions_art(clause)
                    || asset && (clause.contains("from scratch") || clause.contains("original "))))
        {
            return false;
        }
    }
    true
}

pub fn resolve(
    request: Mode,
    role: &str,
    deliverable: &str,
    paths: &[String],
    verified: bool,
) -> Selection {
    resolve_revisions(
        request,
        role,
        deliverable,
        paths,
        AssetHistory {
            verified,
            missing: false,
        },
        false,
        std::iter::empty(),
    )
}

#[derive(Default)]
struct AssetHistory {
    verified: bool,
    missing: bool,
}

// Evaluate each directed correction in order. Positive feedback carries over
// to subsequent tweaks, but a rebuild or a rejected draft resets that signal.
fn resolve_revisions<'a>(
    request: Mode,
    role: &str,
    objective: &'a str,
    paths: &[String],
    history: AssetHistory,
    declared_output: bool,
    corrections: impl Iterator<Item = &'a str>,
) -> Selection {
    let pick = |resolved_mode, mode_reason| Selection {
        resolved_mode,
        mode_reason,
    };
    match request {
        Mode::Persistent => return pick(Mode::Persistent, "Persistent selected for this worker."),
        Mode::Standard => return pick(Mode::Standard, "Standard selected for this worker."),
        Mode::Auto => {}
    }
    if !matches!(role, "implementer" | "assistant") {
        return pick(Mode::Standard, "Coordination, inspection or verification.");
    }
    let asset = paths
        .iter()
        .any(|p| crate::verification::asset(p).is_some());
    let mut creative = asset || declared_output;
    let mut established = history.verified;
    let mut choice = pick(
        Mode::Standard,
        "Routine engineering, research or supporting work.",
    );
    for (revision, deliverable) in std::iter::once(objective).chain(corrections).enumerate() {
        let requested = assignment_actions(deliverable);
        let normal = requested.trim();
        if normal.is_empty() {
            continue;
        }
        static REFERENCE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(
            r"\b(?:approved|accepted|established|finalized|previously reviewed|already good|quality reviewed)\s+(?:art\s+|color\s+|colour\s+|visual\s+)?(?:style|palette|reference|references|guide|brief|direction|example|sample|inspiration|theme|concept)\b"
        ).expect("reference qualities")
        });
        let qualified = REFERENCE.replace_all(normal, "reference");
        let tokens = qualified
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<HashSet<_>>();
        let contains = |words: &[&str]| {
            words
                .iter()
                .any(|w| tokens.contains(w) || w.contains(' ') && qualified.contains(w))
        };
        let redirect = revision > 0 && supersedes(normal);
        if !(declared_output && revision == 0) && support_work(normal, asset) {
            // Additional checks belong to the existing creative assignment.
            // A replacement instruction can change the work to support only.
            if revision > 0 && !redirect {
                continue;
            }
            choice = pick(
                Mode::Standard,
                "Routine engineering, research or supporting work.",
            );
            continue;
        }
        creative |= mentions_art(normal);
        if !creative {
            continue;
        }
        if creates_deliverable(&qualified, asset || declared_output)
            || contains(&[
                "from scratch",
                "from the ground up",
                "redesign",
                "rebuild",
                "recreate",
                "overhaul",
                "replace entirely",
                "brand new",
                "remake",
                "rework substantially",
                "fresh creation",
                "start over",
                "new 3d",
                "new original",
                "new asset",
                "new model",
                "new animation",
                "new sprite",
                "new illustration",
                "new texture",
                "new icon",
                "new vfx",
                "new shader",
                "new sfx",
                "new sound",
                "new graphics",
                "new graphic",
                "new material",
            ])
        {
            established = false;
            choice = pick(
                Mode::Persistent,
                "Original creative production or a substantial rebuild.",
            );
            continue;
        }
        if contains(&[
            "unfinished",
            "first draft",
            "rough draft",
            "rough pass",
            "placeholder",
            "work in progress",
            "unapproved",
            "not yet approved",
            "prototype",
            "incomplete",
            "not approved",
            "not accepted",
            "not good enough",
        ]) {
            established = false;
            choice = pick(Mode::Persistent, "Creative work is still a draft.");
            continue;
        }
        established |= contains(&[
            "already good",
            "already looks good",
            "already sounds good",
            "this is good",
            "great as is",
            "looks good",
            "sounds good",
            "approved",
            "accepted",
            "quality reviewed",
            "passed review",
            "passed quality",
            "happy with",
            "established",
            "finalized",
            "user likes",
            "i like",
            "love the",
            "keep the existing design",
            "already looks great",
            "already sounds great",
            "looks great",
            "sounds great",
            "i love",
            "good as is",
            "previously reviewed",
            "passed qa",
        ]);
        let small = contains(&[
            "adjust",
            "tweak",
            "a little",
            "slight",
            "polish",
            "refine",
            "touch up",
            "minor",
            "incremental",
            "small",
            "recolor",
            "recolour",
            "fix",
            "trim",
            "resize",
            "optimize",
            "optimise",
            "tune",
            "change",
            "retouch",
            "align",
            "only",
            "edit",
            "enhance",
            "nudge",
            "rotate",
            "scale",
            "lighten",
            "darken",
            "slightly",
            "subtle",
            "reduce",
            "lower",
            "raise",
            "sharpen",
            "saturate",
            "soften",
            "reposition",
            "louder",
            "quieter",
        ]);
        if established && small && !history.missing {
            choice = pick(
                Mode::Standard,
                "Incremental edit to an accepted or positively reviewed asset.",
            );
            continue;
        }
        let asks_for_creation = contains(&[
            "create",
            "build",
            "draw",
            "sketch",
            "author",
            "construct",
            "depict",
            "redraw",
            "paint",
            "model",
            "design",
            "animate",
            "write",
            "generate",
            "implement",
            "produce",
            "make",
            "craft",
            "render",
            "synthesize",
            "synthesise",
            "develop",
            "sculpt",
            "compose",
            "illustrate",
            "original",
            "new",
            "finish",
            "polish",
            "refine",
            "improve",
            "add",
            "modelling",
            "modeling",
            "vfx",
            "sfx",
            "illustration",
            "procedural",
        ]);
        // Constraints such as a new file boundary leave the active mode intact.
        if revision > 0 && !asks_for_creation {
            continue;
        }
        if !asset && !declared_output && !asks_for_creation {
            choice = pick(Mode::Standard, "No original creation requested.");
            continue;
        }
        choice = pick(
            Mode::Persistent,
            "Original creative deliverable without an established quality pass.",
        );
    }
    choice
}

// A filename cannot establish that the current artwork passed review. Older
// receipts without byte identities can still be superseded by explicit feedback.
fn reviewed_assets(tx: &Tx, task: &Value, run: &Value, paths: &[String]) -> Result<AssetHistory> {
    let project = s(task, "project");
    let previous = tx.scoped("runs", project, None)?;
    let accepted = previous
        .iter()
        .filter(|r| {
            r["id"] != run["id"]
                && r["technical"] == "verified"
                && r["commit"].is_string()
                && r["user"] != "changes_requested"
        })
        .filter_map(|r| r["reviewedAssets"].as_object())
        .flatten()
        .filter_map(|(path, digest)| Some((crate::integration::path_key(path), digest.as_str()?)))
        .collect::<Vec<_>>();
    let known = paths.iter().all(|path| {
        let key = crate::integration::path_key(path);
        accepted.iter().any(|(file, _)| *file == key)
    });
    if !known
        && !paths
            .iter()
            .any(|path| crate::verification::asset(path).is_some())
    {
        return Ok(AssetHistory::default());
    }
    let p = tx.get("projects", project)?;
    if Policy::load(tx, &p, Some(task))?
        .require(Operation::Read, true)
        .is_err()
    {
        return Ok(AssetHistory::default());
    }
    let _pinned = crate::projects::identity::pin(&p)?;
    let root = std::path::Path::new(s(&p, "root"));
    // A good reference or a reviewed peer does not establish quality for
    // an absent output. Check each concrete media target on every dispatch.
    let missing = paths
        .iter()
        .filter(|p| crate::verification::asset(p).is_some())
        .any(|path| !crate::projects::within(root, path, true).is_ok_and(|file| file.is_file()));
    let verified = known
        && !missing
        && paths.iter().all(|path| {
            crate::projects::within(root, path, true)
                .and_then(|file| crate::artifacts::digest(&file))
                .is_ok_and(|digest| {
                    let key = crate::integration::path_key(path);
                    accepted
                        .iter()
                        .any(|(file, reviewed)| *file == key && *reviewed == digest)
                })
        });
    Ok(AssetHistory { missing, verified })
}

// A plan row stores the current work. The immutable original and the
// run's ordered correction records are retained for history and recovery.
// Use the same projection for dispatch, worker instructions and acceptance.
pub(crate) struct ActiveAssignment<'a> {
    declared: Production,
    pub brief: String,
    pub criteria: Vec<&'a str>,
    pub additions: Vec<&'a str>,
    pub replaced: bool,
}

pub(crate) fn supersedes(text: &str) -> bool {
    let lower = text.trim().to_lowercase().replace('’', "'");
    let message = request_start(&lower);
    let actions = assignment_actions(message);
    // A file, tool or dependency constraint is cumulative. Changing just
    // the polish level also needs the previous acceptance history.
    if actions.is_empty() || !replaces_assignment(message) {
        return false;
    }
    let work = actions
        .trim_start_matches("instead")
        .trim_start_matches([',', ' ', ':']);
    // A tool choice changes the method, not the requested output.
    if [
        "use ",
        "using ",
        "work in ",
        "do it in ",
        "keep ",
        "avoid ",
        "without ",
    ]
    .iter()
    .any(|prefix| work.trim_start_matches("only ").starts_with(prefix))
        && !work.split_whitespace().any(production_action)
    {
        return false;
    }
    let support = support_work(work, false);
    support
        || (message.starts_with("instead")
            || message.starts_with("switch to ")
            || message.starts_with("replace the assignment")
            || message.trim_end_matches('.').ends_with(" instead"))
            && !message.starts_with("do not ")
            && !message.starts_with("don't ")
}

pub(crate) fn active_assignment<'a>(task: &'a Value, run: &'a Value) -> ActiveAssignment<'a> {
    let changes = run["corrections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            task["id"].is_string()
                && c["targets"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&task["id"]))
        })
        .collect::<Vec<_>>();
    let start = changes.iter().rposition(|c| {
        c["replaces"]
            .as_bool()
            .unwrap_or_else(|| supersedes(s(c, "text")))
    });
    let additions = changes
        .iter()
        .skip(start.map_or(0, |n| n + 1))
        .map(|v| s(v, "text"))
        .collect::<Vec<_>>();
    if let Some(i) = start {
        let objective = s(changes[i], "text");
        return ActiveAssignment {
            declared: Production::default(),
            brief: objective.to_owned(),
            criteria: std::iter::once(objective)
                .chain(additions.iter().copied())
                .collect(),
            additions,
            replaced: true,
        };
    }
    let objective = s(task, "objective");
    let criteria = task["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(task["checks"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let mut brief = format!("{objective} {}", s(task, "specialty"));
    for &criterion in &criteria {
        if criterion != objective && !additions.contains(&criterion) {
            brief.push_str(". ");
            brief.push_str(criterion);
        }
    }
    ActiveAssignment {
        declared: Production::declared(task),
        brief,
        criteria,
        additions,
        replaced: task["assignmentSince"].is_number(),
    }
}

impl ActiveAssignment<'_> {
    pub fn media(&self) -> Production {
        let mut needs = self.declared;
        for part in std::iter::once(self.brief.as_str()).chain(self.additions.iter().copied()) {
            let actions = assignment_actions(part);
            if !support_work(&actions, false) {
                let request = production(&actions);
                needs.audio |= request.audio;
                needs.motion |= request.motion;
                needs.visual |= request.visual;
            }
        }
        needs
    }
}

pub fn assign(tx: &Tx, task: &mut Value, run: &Value) -> Result<()> {
    let role = plan::role(task);
    let worker = n(task, "number").to_string();
    let manual = task["astra"]
        .as_str()
        .or_else(|| run["options"]["workerModes"][&worker].as_str())
        .or_else(|| run["options"]["astra"].as_str())
        .unwrap_or("auto");
    let mode = if task["astra"].is_string()
        || matches!(role, "implementer" | "assistant" | "researcher")
    {
        serde_json::from_value(json!(manual))?
    } else {
        Mode::Auto
    };
    let paths = plan::paths(task);
    let history = if mode == Mode::Auto && role == "implementer" && !paths.is_empty() {
        reviewed_assets(tx, task, run, &paths)?
    } else {
        AssetHistory::default()
    };
    let active = active_assignment(task, run);
    let outputs = active.media().checks();
    let selected = resolve_revisions(
        mode,
        role,
        &active.brief,
        &paths,
        history,
        !active.declared.checks().is_empty(),
        active.additions.iter().copied(),
    );
    let (selected,ultra) = crate::strategy::Strategy::of(run).select(mode,selected,role,
        outputs.contains(&"visual") || outputs.contains(&"motion"));
    task["ultra"] = json!(ultra);
    task["outputChecks"] = json!(outputs);
    task["astra"] = json!(mode);
    task["resolvedMode"] = json!(selected.resolved_mode);
    task["modeReason"] = json!(selected.mode_reason);
    if selected.resolved_mode == Mode::Persistent {
        task["effort"] = Value::Null;
    }
    Ok(())
}

pub fn set_mode(
    tx: &Tx,
    project: &Value,
    chat: &Value,
    task: &str,
    revision: i64,
    mode: Mode,
) -> Result<()> {
    let mut t = tx.get("tasks", task)?;
    ensure!(
        t["chat"] == chat["id"]
            && t["branch"] == chat["branch"]
            && t["project"] == project["id"]
            && t["revision"] == revision,
        "Worker changed. Refresh its mode first."
    );
    ensure!(
        matches!(
            plan::role(&t),
            "implementer"
                | "assistant"
                | "researcher"
                | "advisor"
                | "planner"
                | "lead"
                | "teamLead"
                | "critic"
        ),
        "This task uses a local tool."
    );
    let mut r = tx.get("runs", s(&t, "run"))?;
    ensure!(
        r["commit"].is_null()
            && r["permission"] == project["permission"]
            && t["status"] != "completed",
        "This worker finished or its permission changed."
    );
    Policy::load(tx, project, Some(&t))?.require(
        if plan::role(&t) == "implementer" {
            Operation::IsolatedEdit
        } else {
            Operation::Read
        },
        false,
    )?;
    let old = (t["resolvedMode"].clone(), yes(&t, "ultra"));
    t["astra"] = json!(mode);
    assign(tx, &mut t, &r)?;
    ensure!(t["status"] != "stopping", "Wait for this worker to stop.");
    let changed = old.0 != t["resolvedMode"] || old.1 != yes(&t, "ultra");
    if changed {
        t["effort"] = Value::Null;
    }
    tx.put("tasks", &t)?;
    if changed {
        r["revision"] = json!(n(&r, "revision") + 1);
        let targets = HashSet::from([task.into()]);
        plan::invalidate(tx, &r, &targets, "Applying your Astra mode selection.")?;
        crate::scheduler::aggregate(tx, &mut r)?;
    }
    plan::checkpoint(tx, &r)?;
    tx.audit(
        &json!({"project":project["id"],"chat":chat["id"],"run":r["id"],"task":task}),
        "Worker mode",
        s(&t, "modeReason"),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_references_do_not_turn_engineering_into_an_art_assignment() {
        // The same test file was named by several workers in a real, unstarted
        // plan. Keep criteria visible to workers while classifying their work.
        for (path, specialty, objective, check, outputs, expected) in [
            (
                "crystal.obj",
                "3D modeling",
                "Model an original 3D crystal from scratch in crystal.obj. Create one closed, faceted, convex crystal using consistently wound OBJ triangles with positive indices and no material references.",
                "The local test_closed_crystal check in tests/test_assets.py passes.",
                json!(["visual"]),
                Mode::Persistent,
            ),
            (
                "comet.svg",
                "SVG illustration",
                "Draw an original small comet from scratch in comet.svg in the approved style. Use SVG paths and a simple gradient for a readable silhouette, with explicit width and height of 64 each, no text and no external references.",
                "The comet-specific assertions of test_art in tests/test_assets.py pass locally.",
                json!(["visual"]),
                Mode::Persistent,
            ),
            (
                "tap.wav",
                "Procedural sound design",
                "Create original nonmusical SFX from scratch in tap.wav. Use inline Python standard-library synthesis to produce one 80 ms decaying noise click with exactly 1764 frames of PCM 16-bit mono at 22050 Hz. Use no samples, melody or clipping. Keep synthesis and export with this worker and save only tap.wav.",
                "The local test_tap check in tests/test_assets.py passes.",
                json!(["audio"]),
                Mode::Persistent,
            ),
            (
                "approved.svg",
                "SVG polish",
                "Polish the already-good approved icon in approved.svg. Only change #117788 to #127788 and leave every other byte untouched.",
                "A local byte comparison against the original confirms that the sole difference is the requested color replacement.",
                json!(["visual"]),
                Mode::Standard,
            ),
            (
                "helper.py",
                "Python engineering",
                "Add supporting Python code in helper.py containing one function clamp01(x) returning x clamped to [0,1].",
                "The local test_helper check in tests/test_assets.py passes with bytecode writing disabled.",
                json!([]),
                Mode::Standard,
            ),
            (
                "helper.py",
                "Implementation",
                "Add a range clamp.",
                "Run tests/test_typography.py::test_sprite_assets locally.",
                json!([]),
                Mode::Standard,
            ),
            (
                "src/util.rs",
                "Engineering",
                "Add a range clamp.",
                "The new test_audio_effect passes.",
                json!([]),
                Mode::Standard,
            ),
            (
                "src/util.cs",
                "Engineering",
                "Add a range clamp.",
                r"Run tests\animation\Checks.cs.",
                json!([]),
                Mode::Standard,
            ),
            (
                "draw.py",
                "Python",
                "Create a new watercolor from scratch using Python.",
                "Check it with tests/test_assets.py.",
                json!([]),
                Mode::Persistent,
            ),
        ] {
            let task = json!({"role":"implementer","paths":[path],"specialty":specialty,"objective":objective,"criteria":[check],"outputs":outputs});
            let run = json!({});
            let work = active_assignment(&task, &run);
            assert!(work.brief.contains(check));
            let mode = resolve_revisions(
                Mode::Auto,
                "implementer",
                &work.brief,
                &plan::paths(&task),
                AssetHistory::default(),
                !work.declared.checks().is_empty(),
                std::iter::empty(),
            );
            assert_eq!(mode.resolved_mode, expected, "{path} {check}");
            if outputs.as_array().unwrap().is_empty() {
                assert_eq!(work.media().visual, expected == Mode::Persistent, "{check}");
                assert!(!work.media().audio && !work.media().motion, "{check}");
            }
        }
    }

    #[test]
    fn named_tool_constraints_keep_the_affirmative_assignment() {
        let path = ["portrait.py".to_owned()];
        for brief in [
            "Without using Pillow draw a new portrait from scratch in Python.",
            "Without Pillow draw an original portrait in Python.",
            "Without using the Pillow library please draw a new portrait.",
            "Without using Pillow or Cairo draw an original portrait from scratch.",
            "Without switching to a different tool draw a new portrait from scratch.",
            "Do not use Pillow draw a new portrait from scratch.",
            "Avoid using Adobe Photoshop paint a new portrait.",
            "Without installing Blender model an original 3D crystal.",
            "Without using Web Audio synthesize an original thunder sound effect from scratch.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", brief, &path, false).resolved_mode,
                Mode::Persistent,
                "{brief}"
            );
            assert_eq!(
                resolve(Mode::Standard, "implementer", brief, &path, false).resolved_mode,
                Mode::Standard
            );
        }
        for brief in [
            "Without using Pillow test the sprite parser.",
            "Without using Pillow polish the existing approved icon.",
            "Do not use Pillow to draw a new portrait from scratch.",
            "Do not use tools to draw a new portrait from scratch.",
            "Do not use Pillow or draw a new portrait.",
            "Avoid using Blender to model a new 3D crystal.",
            "Do not draw or create a new portrait in Pillow.",
            "Test the parser without creating a new sprite.",
            "Without using Pillow do not create a new portrait.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", brief, &path, false).resolved_mode,
                Mode::Standard,
                "{brief}"
            );
        }
    }

    #[test]
    fn restrictions_leave_contrastive_actions_in_scope() {
        let asset = ["portrait.png".into()];
        for brief in [
            "Do not add dependencies but draw a new portrait from scratch.",
            "No new tools yet create an original portrait.",
            "Avoid new files but please draw a new small portrait in the approved style.",
            "Do not install tooling. Instead, create a new portrait.",
            "Don't add dependencies — draw a new portrait from scratch.",
            "Without additional tooling draw a new portrait from scratch.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", brief, &asset, true).resolved_mode,
                Mode::Persistent,
                "{brief}"
            );
        }
        for brief in [
            "Do not add dependencies but lightly polish the approved portrait.",
            "Test the existing portrait parser but do not create a new portrait.",
            "Do not draw a new portrait from scratch.",
            "Do not draw or create a new portrait.",
            "Do not create a new asset but make a small adjustment to the approved one.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", brief, &asset, false).resolved_mode,
                Mode::Standard,
                "{brief}"
            );
        }
    }

    #[test]
    fn creative_intent_survives_unrelated_constraints() {
        let asset = ["portrait.png".into()];
        let fresh = "Draw a new small portrait from scratch in the approved style.";
        for condition in [
            "No new dependencies.",
            "No new files outside art.",
            "Do not create tools or change the build.",
            "Keep the original source untouched.",
            "Do not rebuild the application.",
            "No new tooling, keep the current export settings.",
            "Don't create any extra scripts.",
        ] {
            for text in [
                format!("{fresh} {condition}"),
                format!("{condition} {fresh}"),
                format!("{fresh} and {condition}"),
            ] {
                assert_eq!(
                    resolve(Mode::Auto, "implementer", &text, &asset, true).resolved_mode,
                    Mode::Persistent,
                    "{text}"
                );
            }
        }
        for text in [
            "Make a small adjustment to the approved portrait. No new dependencies.",
            "Keep the current design. Only change the lighting on the approved icon.",
            "Do not draw a new portrait from scratch. Make a small change to the approved one.",
            "No new models, only tweak the approved crystal.",
            "Only adjust the approved icon and do not create a new one.",
            "Make a minor adjustment to the approved portrait. Keep the original made from scratch.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", text, &asset, true).resolved_mode,
                Mode::Standard,
                "{text}"
            );
        }
    }

    #[test]
    fn creation_intent_is_distinct_from_reference_quality_and_asset_size() {
        let asset = ["portrait.png".into()];
        for text in [
            "Draw a new small portrait in the approved style.",
            "Create a small original character in an accepted palette.",
            "Design a new miniature portrait using the approved reference and only two colors.",
            "Paint a small landscape in the accepted style.",
            "Build a new small 3D prop based on the approved sketch.",
            "Create a new short impact sound based on the approved sample, only quieter.",
            "Draw a small new icon and add tests for the approved library.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", text, &asset, true).resolved_mode,
                Mode::Persistent,
                "{text}"
            );
        }
        for text in [
            "Make a small adjustment to the approved portrait.",
            "Only make minor edits to this already good picture.",
            "Create a new unit test for the approved icon.",
            "Add a small highlight to the approved portrait.",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", text, &asset, true).resolved_mode,
                Mode::Standard,
                "{text}"
            );
        }
    }

    #[test]
    fn supplemental_requirements_do_not_replace_the_active_deliverable() {
        for direction in [
            "Instead, use Pillow.",
            "Use Python instead.",
            "Instead, keep the same file name.",
        ] {
            assert!(!supersedes(direction), "{direction}");
        }
        assert!(supersedes("Instead, only add tests for the portrait."));
        let base = "Draw a portrait from scratch.";
        let files = ["portrait.png".into()];
        for text in [
            "Also add tests",
            "Include a smoke test",
            "Write docs too",
            "And add a unit test for the output.",
            "Do not create new dependencies.",
            "No new tools, no additional files.",
        ] {
            assert_eq!(
                resolve_revisions(
                    Mode::Auto,
                    "implementer",
                    base,
                    &files,
                    AssetHistory::default(),
                    false,
                    [text].into_iter()
                )
                .resolved_mode,
                Mode::Persistent,
                "{text}"
            );
        }
        for text in [
            "Instead, only add tests for the existing portrait.",
            "Only write documentation for the portrait.",
        ] {
            assert_eq!(
                resolve_revisions(
                    Mode::Auto,
                    "implementer",
                    base,
                    &files,
                    AssetHistory::default(),
                    false,
                    [text].into_iter()
                )
                .resolved_mode,
                Mode::Standard,
                "{text}"
            );
        }
    }

    #[test]
    fn technical_support_and_negated_requests_do_not_spend_persistent_capacity() {
        let examples = [
            "Maintain the existing Canvas renderer. Fix path cache invalidation only.",
            "Write unit tests for code that draws a dragon from scratch with Canvas",
            "Benchmark the WebGL render loop",
            "Fix the existing WebGL draw loop",
            "Create a Canvas renderer from scratch for unit tests",
            "Reduce the WebGL draw call count",
            "Implement a VFX playback controller for the new shader",
            "Add playback glue for the new SFX",
            "Update the graphics driver probe",
            "Implement routing for the sound effects in the mixer",
            "Implement GPU memory accounting for texture uploads",
            "Create a new animation event listener for an existing timeline",
            "Create a graphics settings panel",
            "Create a new unit test for a sprite from scratch",
            "Create a new Canvas renderer from scratch",
            "Build a Canvas adapter to measure memory use",
            "Build an importer for an original 3D model",
            "Write unit tests for the new graphics and update documentation",
            "Write tests for a new dragon sprite from scratch including unit tests and a new loader.",
            "Create a test suite for a new dragon sprite from scratch",
            "Create a new importer for sprites including unit tests",
            "Implement graphics settings including a test harness",
            "Review the new sprite and add unit tests for the artwork",
            "Write documentation for the sprite alongside unit tests",
            "Test the new 3D model and create a new loader",
            "Document the new art and build a new sprite importer",
            "Add a crash guard around the particle emitter",
            "Please review the approved animation and suggest changes",
            "Please import the new 3D model from the artist",
            "Document the animation API",
            "Wire the existing VFX to the hit event",
            "Only adjust the already good icon. Do not create a new icon.",
            "No new graphics. Just tweak the colors in the approved sprite.",
            "Don't create assets. Add tests for the texture decoder.",
            "Preserve the approved mesh, just rotate it slightly.",
            "Fix a null check in the sprite pooling handler",
            "Add a file watcher for the artist's new assets",
            "Please update the SFX file paths.",
        ];
        let wrong: Vec<_> = examples
            .into_iter()
            .filter(|objective| {
                resolve(Mode::Auto, "implementer", objective, &[], false).resolved_mode
                    != Mode::Standard
            })
            .collect();
        assert!(
            wrong.is_empty(),
            "These supporting assignments selected Persistent: {wrong:?}"
        );
        assert_eq!(
            resolve(
                Mode::Auto,
                "implementer",
                "Change the approved text in the mockup. Keep the original art.",
                &[],
                false
            )
            .resolved_mode,
            Mode::Standard
        );
    }

    #[test]
    fn original_work_can_be_produced_with_code_or_creative_tools() {
        for text in [
            "Draw an original dragon from scratch using HTML Canvas paths.",
            "Create a new dragon entirely with HTML Canvas paths, starting from a blank canvas.",
            "Create a dragon with Canvas",
            "Generate a landscape using WebGL",
            "Sketch a bird with Path2D",
            "Draw an original landscape using the existing Canvas renderer",
            "Write a script that draws a castle in WebGL",
            "Generate an original island using Three.js",
            "Create an original landscape in p5.js alongside unit tests",
            "Please model a small lantern in Blender from scratch",
            "Author an original hand-painted albedo map",
            "Create a procedural shockwave particle effect using GDScript",
            "Write code that draws original graphics and then add unit tests",
            "Write code that draws original graphics and add unit tests",
            "Create a new sprite from scratch and add unit tests",
            "Create a new dragon sprite from scratch including unit tests.",
            "Create a new dragon sprite from scratch with unit tests.",
            "Create a new dragon sprite from scratch, accompanied by documentation.",
            "Create a new in-game sprite from scratch as well as the loader.",
            "Create a new sprite from scratch alongside regression coverage.",
            "Add unit tests, then implement a new dragon sprite from scratch.",
            "Write a test suite and create a new sprite from scratch.",
            "Test coverage for artwork along with creating a new dragon sprite from scratch.",
            "Draw an original dragon sprite from scratch and build a new loader.",
            "Create a new sprite from scratch and then add unit tests",
            "Author original SFX from scratch with regression tests",
            "Draw a new portrait plus documentation",
            "Create new effects for a beacon and write a loader",
            "Add tests and draw an original icon from scratch",
            "Draw a new portrait in the approved style",
            "Render original vector illustrations for the menu",
            "Create new effects for footsteps using procedural audio",
            "Synthesize the impact sounds for a hammer",
            "Make original voxel art with a script",
            "Rebuild the accepted character rig and animations from scratch",
            "Sculpt a low-poly creature, then write unit tests for the loader",
            "Restore the unfinished first draft of the VFX and finish it",
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", text, &[], false).resolved_mode,
                Mode::Persistent,
                "{text}"
            );
        }
    }
    #[test]
    fn decisions_are_per_deliverable() {
        for (text, expected) in [
            ("Create a new 3D model from scratch", Mode::Persistent),
            ("Code a procedural shader for a VFX burst", Mode::Persistent),
            ("Generate original graphics through code", Mode::Persistent),
            ("Design new sound effects", Mode::Persistent),
            (
                "Polish the already-good character animation",
                Mode::Standard,
            ),
            (
                "Substantially rebuild the approved material from scratch",
                Mode::Persistent,
            ),
            ("Finish the first draft of the icon", Mode::Persistent),
            ("Write tests for the VFX importer", Mode::Standard),
            ("Fix routing for code paths", Mode::Standard),
            ("Review the 3D model for issues", Mode::Standard),
            ("Tweak the approved shader", Mode::Standard),
            ("Polish unfinished graphics", Mode::Persistent),
            (
                "Create a VFX shader from scratch, then write tests for it",
                Mode::Persistent,
            ),
            (
                "Write tests for a new VFX shader from scratch",
                Mode::Standard,
            ),
            (
                "Implement a shader compiler for visual effects",
                Mode::Standard,
            ),
            ("Model a lantern in Blender", Mode::Persistent),
            (
                "Add a new animation to the approved character",
                Mode::Persistent,
            ),
            (
                "No need to rebuild the accepted material, just tweak the color",
                Mode::Standard,
            ),
            (
                "Fix a texture path reference in the asset cache",
                Mode::Standard,
            ),
            ("Design a new skybox through code", Mode::Persistent),
            (
                "Polish a first draft of the icon, not approved",
                Mode::Persistent,
            ),
            ("Create a particle emitter using code", Mode::Persistent),
            (
                "Adjust the volume on an already-good sound effect",
                Mode::Standard,
            ),
        ] {
            assert_eq!(
                resolve(Mode::Auto, "implementer", text, &[], false).resolved_mode,
                expected,
                "{text}"
            );
        }
        assert_eq!(
            resolve(
                Mode::Auto,
                "implementer",
                "Polish crystal",
                &["crystal.glb".into()],
                true
            )
            .resolved_mode,
            Mode::Standard
        );
        assert_eq!(
            resolve(
                Mode::Standard,
                "implementer",
                "Create original graphics",
                &[],
                false
            )
            .resolved_mode,
            Mode::Standard
        );
        assert_eq!(
            resolve(Mode::Persistent, "implementer", "Run tests", &[], false).resolved_mode,
            Mode::Persistent
        );
    }

    #[test]
    fn original_image_production_is_independent_of_medium_and_engineering_support() {
        for (brief, expected) in [
            (
                "Create an original dragon image from scratch using Python and Pillow. Generate every pixel procedurally.",
                Mode::Persistent,
            ),
            ("Generate a new picture in code", Mode::Persistent),
            (
                "Draw a green dragon entirely in JavaScript",
                Mode::Persistent,
            ),
            (
                "Create a new vector container with data processing support",
                Mode::Standard,
            ),
            ("Draw the next card in the deck", Mode::Standard),
            (
                "Make an original pixel illustration in Lua",
                Mode::Persistent,
            ),
            (
                "Design a procedurally generated landscape with vector shapes",
                Mode::Persistent,
            ),
            (
                "Maintain the existing Pillow image loader. Fix the resize bug.",
                Mode::Standard,
            ),
            (
                "Create a new Pillow image cache from scratch",
                Mode::Standard,
            ),
            (
                "Create a thumbnail converter for existing JPG images",
                Mode::Standard,
            ),
            ("Write tests for the Python image generator", Mode::Standard),
            ("Build a new container image from scratch", Mode::Standard),
            (
                "Improve the already approved picture slightly",
                Mode::Standard,
            ),
        ] {
            assert_eq!(
                resolve(
                    Mode::Auto,
                    "implementer",
                    brief,
                    &["dragon.py".into()],
                    false
                )
                .resolved_mode,
                expected,
                "{brief}"
            );
        }
    }
}
