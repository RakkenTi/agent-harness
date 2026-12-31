use regex::Regex;
use std::sync::LazyLock;
// The same literal grammar is used for chat redaction and byte-stream checks.
// A quoted value may include spaces, punctuation or escaped quotes. A bare
// expression still needs a stronger signal before it can block a file.
const FIELD: &str = r#"(?:password|passphrase|api[_-]?key|private[_-]?key|client[_-]?secret|access[_-]?token|refresh[_-]?token|auth[_-]?token|secret[_-]?key|token|secret|(?:proxy-)?authorization)"#;
// JSON allows a line break on either side of the separator. Use the same
// grammar in the text and byte scanners, including UTF-16 projections.
const ASSIGN: &str = r#"["']?[\x20\t\r\n]*(?::[\x20\t\r\n]*(?:string|str|&str|String|Option<String>)[\x20\t\r\n]*=|[:=])[\x20\t\r\n]*"#;
const AUTH_HEADER: &str = r#"(?:proxy-)?authorization["']?\s*[:=]\s*["']?(?:bearer|basic|token|digest|apikey)\s+[^\r\n"',}]+"#;
// Match multiline forms first so a pair of adjacent delimiters cannot
// disguise a longer literal. An unterminated block protects through EOF.
// Line breaks are content inside ordinary quotes too. Consume escaped
// characters (including newlines), doubled quotes and incomplete tails.
const QUOTED: &str = r##"(?:[rubf]{1,2})?(?:
      """(?:\\(?:[\s\S]|\z)|[^\\])*?(?:"""|\z)
    | '''(?:\\(?:[\s\S]|\z)|[^\\])*?(?:'''|\z)
    | `(?:\\(?:[\s\S]|\z)|``|[^`\\])+(?:`|\z)
    | "(?:\\(?:[\s\S]|\z)|""|[^"\\])+(?:"|\z)
    | '(?:\\(?:[\s\S]|\z)|''|[^'\\])+(?:'|\z)
)"##;
static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&[r#"(?ix)"#, FIELD,ASSIGN,QUOTED,r#"
    | -----BEGIN\s+(?:[A-Z0-9]+\s+)*PRIVATE\s+KEY-----[\s\S]*?(?:-----END\s+(?:[A-Z0-9]+\s+)*PRIVATE\s+KEY-----|\z)
    | \b(?:(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-)[A-Za-z0-9_-]{12,}|(?-i:(?:AKIA|ASIA)[A-Z0-9]{16}))
    | (?:https?|ssh|postgres(?:ql)?|mysql|redis|mongodb(?:\+srv)?)://[^\s/:@]+:[^\s/@]+@
    | \bbearer\s+[A-Za-z0-9.+/_=-]{10,}
    | "#,AUTH_HEADER,r#"
    | eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}
"#].concat()).unwrap()
});
// Backslashes are literal in YAML and TOML single-quoted scalars. Recognize
// a complete scalar at a field boundary before treating a closing quote as
// an escape. Otherwise the first match can eat the next assignment's key.
// Stream checks only need the presence of a match, not its exact endpoint.
static SINGLE_SCALAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&[r"(?ix)\A", FIELD, ASSIGN, r"'[^'](?:''|[^'])*'"].concat())
        .expect("single-quoted scalar")
});

// Only an actual line boundary can separate a literal configuration value
// from an arbitrary next setting. A comma and key=value can be source data.
static NEXT_SETTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?x)\A [\x20\t]* (?:-[\x20\t]+)? ["']? [\w.-]+ ["']? [\x20\t]* [:=]"#)
        .expect("following configuration setting")
});

fn separate_setting(tail: &str, overlap: usize, yaml: bool) -> bool {
    let within = &tail[..overlap];
    // In an inline YAML pair the escaped interpretation can stop on the
    // first quote of the next key. Retain just that separator and quote.
    if yaml && let Some(rest) = within.trim_start_matches([' ', '\t']).strip_prefix(',') {
        let key = tail.trim_start_matches([' ', '\t', ',']);
        if rest.trim_start_matches([' ', '\t']) == "'" && NEXT_SETTING.is_match(key) {
            return true;
        }
    }
    let Some((line, _)) = within.split_once(['\r', '\n']) else {
        return false;
    };
    let suffix = line.trim_matches([' ', '\t']);
    if !(matches!(suffix, "" | ",") || suffix.starts_with('#') && !suffix.ends_with('\\')) {
        return false;
    }
    within
        .match_indices(['\r', '\n'])
        .any(|(i, _)| NEXT_SETTING.is_match(&tail[i + 1..]))
}

fn redact_tokens(text: &str) -> std::borrow::Cow<'_, str> {
    // Keep the end of the protected span independent from the next search.
    // Overlapping interpretations can extend protection without copying an
    // already matched part of a source literal back into the output.
    let mut scan = 0;
    let mut covered = 0;
    let mut output = String::new();
    while let Some(token) = TOKENS.find_at(text, scan) {
        let start = token.start();
        if start >= covered {
            output.push_str(&text[covered..start]);
            output.push_str("[redacted]");
        }
        scan = token.end();
        let mut end = scan;
        if token.as_str().contains("\\'")
            && let Some(scalar) = SINGLE_SCALAR.find(&text[start..])
        {
            scan = start + scalar.end();
            let yaml = scalar.as_str().split_once(':').is_some_and(|(key, rest)| {
                !key.contains('=') && rest.trim_start().starts_with('\'')
            });
            if scan >= end || separate_setting(&text[scan..], end - scan, yaml) {
                end = scan;
            }
            scan = scan.min(token.end());
        }
        covered = covered.max(end);
    }
    if covered == 0 {
        return text.into();
    }
    output.push_str(&text[covered..]);
    output.into()
}

pub fn redact(text: &str) -> String {
    // Remove explicit literals first so an expression cannot hide embedded
    // private text. For unquoted values use the same decisions as file checks.
    let filtered = redact_tokens(text);
    let mut result = String::new();
    let mut end = 0;
    for range in literal_assignments(filtered.as_bytes(), true) {
        if range.start < end {
            continue;
        }
        result.push_str(&filtered[end..range.start]);
        result.push_str("[redacted]");
        end = range.end;
        // A setting on its own line can contain spaces. In a paragraph
        // the next word belongs to the document, not the assignment.
        let before = filtered[..range.start].trim_end_matches(|ch: char| {
            !matches!(ch, '\n' | '\r') && (ch.is_whitespace() || ch == '\u{feff}')
        });
        let whole_line = before.is_empty()
            || before.ends_with(['\r', '\n'])
            || filtered[range.clone()]
                .to_ascii_lowercase()
                .starts_with("authorization");
        end += filtered[end..]
            .find(|ch: char| matches!(ch, '\r' | '\n') || (!whole_line && ch.is_whitespace()))
            .unwrap_or(filtered.len() - end);
    }
    if end == 0 {
        return filtered.into_owned();
    }
    result.push_str(&filtered[end..]);
    result
}
pub fn private(name: &str) -> bool {
    confidential_file(name)
        || name.split(['\\', '/']).any(|part| {
            let p = part.to_ascii_lowercase();
            matches!(
                p.as_str(),
                ".git"
                    | ".aws"
                    | ".ssh"
                    | ".gnupg"
                    | ".codex"
                    | ".npmrc"
                    | ".netrc"
                    | "auth.json"
                    | "credentials"
                    | "id_rsa"
                    | "id_ed25519"
                    | ".env"
            ) || p.starts_with(".env.")
                || [".pfx", ".p12", ".pem", ".key", ".kdbx"]
                    .iter()
                    .any(|ext| p.ends_with(ext))
        })
}
// A high-confidence gate for data crossing Git and artifact boundaries. It
// intentionally distinguishes a literal credential from source identifiers
// like "let token = next_token()". Read overlapping, bounded chunks so a
// multi-gigabyte asset does not have to be materialized in memory.
static MATERIAL: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(&[r#"(?ix-u)"#, FIELD,ASSIGN,QUOTED,r#"
    | -----BEGIN[\x20\t]+(?:[A-Z0-9]+[\x20\t]+)*PRIVATE[\x20\t]+KEY-----
    | \b(?:(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-)[A-Za-z0-9_-]{12,}|(?-i:(?:AKIA|ASIA)[A-Z0-9]{16}))
    | (?:https?|ssh|postgres(?:ql)?|mysql|redis|mongodb(?:\+srv)?)://[^\s/:@]{1,128}:[^\s/@]{1,768}@
    | "#,AUTH_HEADER,r#"
    | \bbearer\s+[A-Za-z0-9.+/_=-]{10,}
    | eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}
"#].concat()).expect("credential pattern")
});

// Match complete assignments, including short configuration values. Delay
// classification at a read boundary until the rest of the expression arrives.
static BARE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(
        &[
            r#"(?ix-u)\b(?:[a-z][a-z0-9]*[_-])*?"#,
            FIELD,
            ASSIGN,
            r#"([^\s"',;}\]]+)"#,
        ]
        .concat(),
    )
    .expect("bare assignment")
});

fn source_expression(prefix: &[u8], assignment: &[u8], value: &[u8]) -> bool {
    let value = String::from_utf8_lossy(value);
    let rhs = value.as_ref();
    let prefix = String::from_utf8_lossy(prefix);
    let prior = prefix.split_whitespace().next_back().unwrap_or("");
    let identifier = |s: &str| {
        s.as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let declaration = matches!(
        prior,
        "let" | "const" | "var" | "mut" | "val" | "final" | "pub" | "private" | "public"
    );
    let typed = assignment.contains(&b':')
        && (matches!(
            rhs,
            "string"
                | "String"
                | "str"
                | "&str"
                | "bool"
                | "number"
                | "Value"
                | "usize"
                | "unknown"
                | "undefined"
        ) || rhs.starts_with("Option<")
            || rhs.starts_with("Vec<"));
    let call = rhs.split_once('(').is_some_and(|(func, args)| {
        // A parenthesis in a configuration value is not enough. Require
        // complete syntax and a source context for calls with arguments.
        if !(args == ")" || declaration || func.contains('.') || func.contains("::"))
            || !func
                .trim_end_matches('!')
                .split("::")
                .flat_map(|v| v.split('.'))
                .all(identifier)
        {
            return false;
        }
        let mut depth = 1;
        for (i, b) in args.bytes().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1 == args.len();
                    }
                }
                _ => {}
            }
        }
        false
    });
    let comparison = matches!(rhs, "=" | "==" | ">") && assignment.contains(&b'=');
    typed
        || comparison
        || call
        || declaration && rhs.split('.').all(identifier)
        || rhs.starts_with("${")
        || [
            "process.env.",
            "import.meta.env.",
            "config.",
            "settings.",
            "env.",
        ]
        .iter()
        .any(|path| {
            rhs.strip_prefix(path)
                .is_some_and(|v| v.split('.').all(identifier))
        })
}

// A quoted environment variable name is an argument, not an assigned
// literal. Match the complete lookup, including its closing delimiter.
static ENV_READ: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(
        r#"(?x-u)^(?:
       (?:os\.getenv|os\.environ\.get|std::env::var|env::var|getenv|System\.getenv)
       \([\t\x20]*(?:"[A-Za-z_]\w*"|'[A-Za-z_]\w*')[\t\x20]*\)
       |(?:os\.environ|process\.env)\[[\t\x20]*(?:"[A-Za-z_]\w*"|'[A-Za-z_]\w*')[\t\x20]*\]
    )(?:\?|\.unwrap\(\))?(?:[\s,;)}]|\z)"#,
    )
    .expect("environment variable lookup")
});

fn literal_assignments(bytes: &[u8], eof: bool) -> impl Iterator<Item = std::ops::Range<usize>> {
    BARE.captures_iter(bytes).filter_map(move |m| {
        let field = m.get(0).unwrap();
        let rhs = m.get(1).unwrap();
        let tail = &bytes[rhs.start()..];
        if !eof && bytes.len() - field.start() < OVERLAP && !tail.contains(&b'\n') {
            return None;
        }
        if ENV_READ.is_match(tail) {
            return None;
        }
        let start = field.start();
        (!source_expression(
            &bytes[start.saturating_sub(64)..start],
            &bytes[start..rhs.start()],
            rhs.as_bytes(),
        ))
        .then(|| field.range())
    })
}

fn contains_material(bytes: &[u8], eof: bool) -> bool {
    MATERIAL.is_match(bytes) || literal_assignments(bytes, eof).next().is_some()
}

// Configuration files and redirected output can be UTF-16 even without a BOM.
// Check both byte orders and both possible alignments in the overlapping window.
// Only decode when there is an ASCII letter encoded as a wide code unit.
fn windows_material(bytes: &[u8], eof: bool) -> bool {
    if !bytes.contains(&0)
        || !bytes.windows(4).any(|w| {
            w[1] == 0 && w[3] == 0 && w[0].is_ascii_alphabetic() && w[2].is_ascii_alphabetic()
        })
    {
        return false;
    }
    for start in 0..2 {
        for decode in [u16::from_le_bytes, u16::from_be_bytes] {
            let units = bytes[start..]
                .chunks_exact(2)
                .map(|pair| decode([pair[0], pair[1]]));
            let text = char::decode_utf16(units)
                .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect::<String>();
            if contains_material(text.as_bytes(), eof) {
                return true;
            }
        }
    }
    false
}

const OVERLAP: usize = 2048;

pub fn inspect(mut reader: impl std::io::Read) -> anyhow::Result<()> {
    let mut buffer = vec![0; 65536 + 2 * OVERLAP];
    let mut retained = 0;
    loop {
        let count = reader.read(&mut buffer[retained..])?;
        let size = retained + count;
        anyhow::ensure!(
            !contains_material(&buffer[..size], count == 0)
                && !windows_material(&buffer[..size], count == 0),
            "Possible embedded credential. Remove the private material before continuing."
        );
        if count == 0 {
            return Ok(());
        }
        retained = size.min(2 * OVERLAP);
        buffer.copy_within(size - retained..size, 0);
    }
}

pub fn confidential_file(name: &str) -> bool {
    let base = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let example = [".example", ".template", ".sample", ".dist"]
        .iter()
        .any(|suffix| base.ends_with(suffix));
    !example
        && (matches!(
            base.as_str(),
            ".netrc"
                | ".npmrc"
                | "auth.json"
                | "credentials"
                | "credentials.json"
                | "service-account.json"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | "secrets.json"
                | "passwords.txt"
                | ".env"
        ) || base.starts_with(".env.")
            || [".env", ".pfx", ".p12", ".key", ".kdbx"]
                .iter()
                .any(|suffix| base.ends_with(suffix)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_auth_headers_quoted_values_and_embedded_tokens_are_removed() {
        for (text, secret) in [
            (
                "Authorization: Bearer invented-fixture-12345",
                "invented-fixture-12345",
            ),
            (
                r#"{"authorization":"Basic inventedfixture5678"}"#,
                "inventedfixture5678",
            ),
            (
                "proxy-authorization: token inventedfixture54321",
                "inventedfixture54321",
            ),
            ("password = 'two word fixture'", "word fixture"),
            (
                "postgresql://guest:example-only@localhost/test",
                "example-only",
            ),
            ("client_secret=\"two word fixture\"", "word fixture"),
            (
                "unknown: eyJfaW52ZW50ZWRf.eyJmaXh0dXJlX2Q.invented_signature",
                "invented_signature",
            ),
        ] {
            let shown = redact(text);
            assert!(!shown.contains(secret) && shown.contains("[redacted]"));
        }
        assert_eq!(
            redact("Access granted to the roadmap."),
            "Access granted to the roadmap."
        );
    }
    #[test]
    fn byte_scanner_handles_boundary_split_and_non_unicode_data() -> anyhow::Result<()> {
        let mut b = vec![0xff; 65536 + 2044];
        b.extend_from_slice(b"Authorization: Bearer synthetic-only-key-76543210");
        assert!(inspect(b.as_slice()).is_err());
        assert!(inspect(b"API_KEY=synthetic-fixture-92345".as_slice()).is_err());
        assert!(
            inspect(b"let token = new_token(); password = config.password();".as_slice()).is_ok()
        );
        assert!(inspect(b"task-previously-assigned: function".as_slice()).is_ok());
        assert!(inspect(b"const apiKey = resolve_credentials();".as_slice()).is_ok());
        assert!(inspect(b"api_key=private-secret-example-444".as_slice()).is_err());
        assert!(confidential_file("settings/credentials.json"));
        assert!(confidential_file("local/prod.env"));
        assert!(!confidential_file("fixtures/.env.example"));
        Ok(())
    }

    #[test]
    fn quoted_material_is_checked_even_when_streamed() -> anyhow::Result<()> {
        let cases = [
            r#"const token: string = "synthetic private example";"#.to_string(),
            "password = 'two word fixture'".to_string(),
            format!("passphrase = '{}'", "snow, fox!"),
            serde_json::json!({"client_secret":"lake \"blue\", hillside!"}).to_string(),
            format!("api-key: '{}'", "two acorns"),
            format!("token = \"{}\"", "pine, mist."),
            format!("Authorization: {} {}", "Bearer", "a".repeat(26)),
        ];
        for (i, value) in cases.iter().enumerate() {
            let output = redact(value);
            assert!(
                output.contains("[redacted]") && !output.contains("hillside"),
                "sample {i}"
            );
            for offset in [0, 65536 + 2048 - 3, 65536 + 2048 - 16] {
                let mut bytes = vec![0xff; offset];
                bytes.extend_from_slice(value.as_bytes());
                bytes.extend([b'\n', 0xfe]);
                let error = inspect(bytes.as_slice()).expect_err("private example should be held");
                assert!(!error.to_string().contains(value), "sample {i}");
            }
        }
        Ok(())
    }

    #[test]
    fn regression_bare_values_match_text_and_stream_without_flagging_source() {
        for (i, (key, value)) in [
            ("token", "sample-yellow-item"),
            ("secret", "moss"),
            ("password", "p2"),
            ("api_key", "fixture"),
            ("passphrase", "acorn!"),
            ("client_secret", "v1"),
            ("access_token", "abc.test"),
            ("refresh-token", "maple"),
            ("auth_token", "birch"),
            ("private-key", "c"),
            ("authorization", "demo"),
            ("EXAMPLE_API_KEY", "local-test-fixture"),
        ]
        .into_iter()
        .enumerate()
        {
            let input = format!("{key} = {value}\n");
            assert!(redact(&input).contains("[redacted]"), "chat case {i}");
            for count in [0, 65536 + 2048 - 3, 65536 + 2048 - key.len() - 4] {
                let mut buf = vec![0xff; count];
                buf.extend_from_slice(input.as_bytes());
                let err = inspect(buf.as_slice()).expect_err("literal reached the file boundary");
                assert!(!err.to_string().contains(value) || value.len() < 4);
            }
        }
        for expression in [
            "let token = next_token();",
            "const password = settings.password()",
            "const token = currentToken;",
            "let secret = state.secret;",
            "var api_key = process.env.API_KEY",
            "pub token: String,",
            "state.secret: Option<String>",
            "struct Entry { token: Option<Value> }",
            "token_count = total",
            "if (token === previous) return;",
            "const expose = token => token.label;",
            "token == config.fallback",
            "lasttoken = label",
            "set_token(value)",
            "token: source.clone(),",
            "type Config = { token: string }",
            "password = get_value()",
            "API_KEY = \u{24}{APP_KEY}",
        ] {
            assert!(
                inspect(expression.as_bytes()).is_ok() && redact(expression) == expression,
                "source expression {expression}"
            );
        }
    }
}

#[test]
fn unicode_file_checks_stream_both_orders_and_preserve_binaries() -> anyhow::Result<()> {
    for little in [false, true] {
        for bom in [false, true] {
            for offset in [0, 65536 + 2048 - 9, 65536 + 2048 - 22] {
                let mut bytes = vec![0x80u8; offset];
                let prefix = if bom { "\u{feff}" } else { "" };
                bytes.extend(
                    format!("{prefix}[example]\r\npassword = 'sample meadow'\n")
                        .encode_utf16()
                        .flat_map(|w| {
                            if little {
                                w.to_le_bytes()
                            } else {
                                w.to_be_bytes()
                            }
                        }),
                );
                assert!(
                    inspect(bytes.as_slice()).is_err(),
                    "{little} {bom} {offset}"
                );
            }
        }
    }
    inspect(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/32x32.png")).as_slice())?;
    inspect(&vec![0u8; 169001][..])?;
    Ok(())
}

#[test]
fn multiline_settings_and_basic_phrases_preserve_only_public_text() -> anyhow::Result<()> {
    let value = "frost-amber-example";
    for public in [
        "Improve basic accessibility before changing the layout.",
        "Write basic documentation and review basic transformations.",
        "Run basic verification on the configuration.",
        "Use Basic authentication for this integration.",
        "Do basic troubleshooting of the editor.",
    ] {
        assert_eq!(redact(public), public);
        inspect(public.as_bytes())?;
    }
    for newline in ["\n", "\r\n"] {
        for text in [
            format!("{{\"password\":{newline}    \"{value}\"}}"),
            format!("{{{newline} \"client_secret\" {newline}\t: {newline} \"{value}\"{newline}}}"),
            format!("[config]{newline}api_key ={newline}\t{value}"),
            format!("Proxy-Authorization: Basic {value}"),
            format!("Bearer {value}"),
            format!("Authorization: {newline}  Bearer {value}"),
        ] {
            let clean = redact(&text);
            assert!(clean.contains("[redacted]") && !clean.contains(value));
            for encoding in [0, 1, 2] {
                let raw = match encoding {
                    0 => text.as_bytes().to_vec(),
                    1 => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                    _ => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
                };
                for n in [0, 65536 + 2 * OVERLAP - 8, 65536 + 2 * OVERLAP - 17] {
                    let mut data = vec![b' '; n];
                    data.extend_from_slice(&raw);
                    let e = inspect(data.as_slice()).expect_err("Private text passed inspection");
                    assert!(!e.to_string().contains(value));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn multiline_literals_and_parentheses_are_filtered_in_streams_and_text() -> anyhow::Result<()> {
    for (index, (input, value)) in [
        (
            r#"password = """synthetic-private-value""""#,
            "synthetic-private-value",
        ),
        ("password=River(Blue)42", "River(Blue)42"),
        ("password=River(Blue)", "River(Blue)"),
        (
            "passphrase = '''multiple\r\nlines of text'''",
            "lines of text",
        ),
        ("api_key = r\"\"\"tab\nsecond\"\"\"", "second"),
        ("client_secret=b'quoted sample'", "quoted sample"),
        ("password = 'two words, here'", "here"),
        (
            "token = \"\"\"continued\nwithout terminator",
            "without terminator",
        ),
        ("password=Lake(Blue)2,more data", "more data"),
        ("secret = `fixture with spaces`", "spaces"),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("[settings]\r\n{input}\r\n");
        let clean = redact(&text);
        assert!(
            clean.contains("[redacted]") && !clean.contains(value),
            "fixture {index}"
        );
        for raw in [
            text.as_bytes().to_vec(),
            text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        ] {
            for k in [0, 1, raw.len() / 2, raw.len() - 6] {
                let mut stream = vec![b' '; if k == 0 { 0 } else { 65536 + 2 * OVERLAP - k }];
                stream.extend_from_slice(&raw);
                let blocked = inspect(stream.as_slice()).expect_err("Sensitive fixture accepted");
                assert!(!blocked.to_string().contains(value));
            }
        }
    }
    for input in [
        "let token = next_token();",
        "const password = read_value(user);",
        "password = settings.password()",
        "token = get_value()",
        "token: source.clone(),",
        "const secret = retrieve(nested(value));",
    ] {
        assert_eq!(redact(input), input);
        inspect(input.as_bytes())?;
    }
    Ok(())
}

#[test]
fn document_context_and_explicit_environment_lookups_are_preserved() -> anyhow::Result<()> {
    for sample in [
        "demo-doc-value",
        "River(Blue)42",
        "demo-pdf-value",
        "demo,punctuation",
    ] {
        let public = format!("Lighthouse brief password={sample} Confirm daytime");
        assert_eq!(
            redact(&public),
            "Lighthouse brief [redacted] Confirm daytime"
        );
        assert!(inspect(public.as_bytes()).is_err());
    }
    assert_eq!(
        redact("password=Lake(Blue)2,more data\r\nPublic note"),
        "[redacted]\r\nPublic note"
    );
    for input in [
        r#"password = os.getenv("DATABASE_PASSWORD")"#,
        r#"let token = std::env::var("ACCESS_TOKEN")?;"#,
        r#"secret = os.environ['APP_SECRET']"#,
        r#"const password = process.env["APP_PASSWORD"];"#,
    ] {
        assert_eq!(redact(input), input);
        inspect(input.as_bytes())?;
        let mut bytes = vec![b' '; 65536 + 2 * OVERLAP - 17];
        bytes.extend_from_slice(input.as_bytes());
        inspect(bytes.as_slice())?;
    }
    for input in [
        r#"password=os.getenv("EXAMPLE")42"#,
        r#"token=os.getenv("EXAMPLE","private")"#,
    ] {
        assert_eq!(redact(input), "[redacted]");
        assert!(inspect(input.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn ordinary_multiline_quotes_cover_continuations_and_preserve_document_text() -> anyhow::Result<()>
{
    for newline in ["\n", "\r\n", "\r"] {
        for delimiter in ['"', '\''] {
            for start in ["", "first part", "escape\\"] {
                let content = format!(
                    "password: {delimiter}{start}{newline}  synthetic-private-value{delimiter}"
                );
                let text = format!("Intro {content} public ending{newline}Other note");
                assert_eq!(
                    redact(&text),
                    format!("Intro [redacted] public ending{newline}Other note")
                );
                for bytes in [
                    text.as_bytes().to_vec(),
                    text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                    text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
                ] {
                    for edge in [0, 1, 13, 17, 29, 31] {
                        let mut raw = vec![
                            b' ';
                            if edge == 0 {
                                0
                            } else {
                                65536 + 2 * OVERLAP - edge
                            }
                        ];
                        raw.extend_from_slice(&bytes);
                        assert!(inspect(raw.as_slice()).is_err());
                    }
                }
            }
        }
        for input in [
            format!("token: 'it''s{newline}  continued'"),
            format!("proxy-authorization: \"Bearer example{newline}  continued\""),
            format!("password = \"two \\\"words\\\"{newline}  continued\""),
            format!("api_key: \"{newline}continued"),
            format!("secret = '{newline}continued\\"),
        ] {
            assert_eq!(redact(&input), "[redacted]");
            assert!(inspect(input.as_bytes()).is_err());
        }
    }
    Ok(())
}

#[test]
fn adjacent_quoted_settings_do_not_hide_each_other() {
    for newline in ["\n", "\r\n", "\r"] {
        for separator in [": ", " = "] {
            for suffix in ["\\", "\\\\", "\\\\\\"] {
                let first = format!("password{separator}'synthetic{suffix}'");
                for second in [
                    format!("client_secret{separator}'first{newline}  continued-private-value'"),
                    format!("token{separator}'{newline}  continued-private-value'"),
                    format!("api_key{separator}\"first{newline}  continued-private-value\""),
                    format!("secret{separator}continued-private-value"),
                ] {
                    let text = format!(
                        "Public intro{newline}{first}{newline}{second}{newline}Public ending"
                    );
                    assert_eq!(
                        redact(&text),
                        format!(
                            "Public intro{newline}[redacted]{newline}[redacted]{newline}Public ending"
                        )
                    );
                    for raw in [
                        text.as_bytes().to_vec(),
                        text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                        text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
                    ] {
                        assert!(inspect(raw.as_slice()).is_err());
                    }
                }
                let visible = format!("{newline}title: 'Public note'{newline}Other text");
                assert_eq!(
                    redact(&format!("{first}{visible}")),
                    format!("[redacted]{visible}")
                );
            }
        }
    }
    for between in [
        ", ",
        ",\r\n  ",
        " # example\n",
        "\r\n # comment\r\n  ",
        "\n- ",
        "\n---\n",
        "\n[other]\n",
    ] {
        let pair =
            format!("password: 'path\\'{between}'client_secret': 'a\n  continued-private-value'");
        assert_eq!(redact(&pair), format!("[redacted]{between}'[redacted]"));
    }
    for sample in [
        "password: 'path\\''continued-private-value'",
        "password = 'it\\'s a sample'",
        "client_secret: 'it''s a sample'",
        "password = 'first\\',continued-private-value'",
        "token = 'first\\' #continued-private-value'",
        "token = 'first\\'\n  continued-private-value'",
        "password = 'first\\'}continued-private-value'",
        "token = 'two \\'words\\' and more'",
    ] {
        assert_eq!(redact(sample), "[redacted]");
    }
}

#[test]
fn escaped_source_masks_assignment_shaped_continuations() {
    for field in ["password", "client_secret", "token"] {
        for suffix in [
            ",part=continued-private-value",
            ", part: continued-private-value",
            ",part=continued-private-value,other=more",
            ",token=first more-private-text",
            ",part=\\'second\\', end-private-value",
            "},part=continued-private-value",
            " # example,part=continued-private-value",
            ",part=partial\\\n  next=continued-private-value",
        ] {
            let literal = format!("{field} = 'source-private-marker\\'{suffix}'");
            let input = format!("Public intro\n{literal}\nPublic ending");
            assert_eq!(redact(&input), "Public intro\n[redacted]\nPublic ending");
            assert!(inspect(input.as_bytes()).is_err());
        }
    }
    // When both interpretations overlap, none of the protected bytes
    // may return to the output, even if the second key was unquoted.
    assert_eq!(
        redact(
            "password: 'path\\', client_secret: 'first\n  continued-private-value'\nPublic ending"
        ),
        "[redacted]\nPublic ending"
    );
    assert_eq!(
        redact("password = '''source\\'\npart=continued-private-value'''"),
        "[redacted]"
    );
}
