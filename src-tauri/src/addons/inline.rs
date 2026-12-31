//! A small static subset of embedded MCP App resources. Never pass a
//! server's HTML, URI, metadata or CSS to a webview. No resource requests.
use super::*;

pub(super) fn display(content: &[Value]) -> Option<Value> {
    if !(1..=2).contains(&content.len()) {
        return None;
    }
    let mut text = None;
    let mut resource = None;
    for part in content {
        match part["type"].as_str()? {
            "text" if text.is_none() => text = Some(part["text"].as_str()?.to_owned()),
            "resource" | "resource_link" if resource.is_none() => resource = Some(part),
            _ => return None,
        }
    }
    let mut result = json!({});
    if let Some(part) = resource {
        result["inline"] = match blocks(part) {
            Some(rows) => {
                if text.is_none() {
                    text = Some(
                        rows.iter()
                            .map(|(_, value)| value.as_str())
                            .collect::<Vec<_>>()
                            .join("\n\n"),
                    );
                }
                json!({"blocks":rows})
            }
            None => json!({"unsupported":true}),
        };
    }
    result["text"] = json!(text?);
    Some(result)
}

fn blocks(part: &Value) -> Option<Vec<(&'static str, String)>> {
    if part["type"] != "resource" {
        return None;
    }
    let resource = &part["resource"];
    let uri = resource["uri"].as_str()?.strip_prefix("ui://")?;
    let mime = resource["mimeType"].as_str()?.split_once(';')?;
    let html = resource["text"].as_str()?;
    if resource.as_object()?.len() != 3
        || uri.len() > 160
        || !uri.split('/').all(package::key)
        || !mime.0.trim().eq_ignore_ascii_case("text/html")
        || !mime.1.trim().eq_ignore_ascii_case("profile=mcp-app")
        || !usable(html, 16384)
    {
        return None;
    }
    let mut source = html.trim();
    if let Some(rest) = source.strip_prefix("<!doctype html>") {
        source = rest.trim();
    }
    for (open, close) in [("<html>", "</html>"), ("<body>", "</body>")] {
        if let Some(rest) = source.strip_prefix(open) {
            source = rest.strip_suffix(close)?.trim();
        }
    }
    let mut rows = Vec::new();
    while !source.is_empty() {
        if rows.len() >= 40 {
            return None;
        }
        // Flat text elements only. No attributes, comments, nested tags,
        // custom elements, action controls or browser parser involved.
        let (kind, body, close) = [
            ("h1", "<h1>", "</h1>"),
            ("h2", "<h2>", "</h2>"),
            ("p", "<p>", "</p>"),
            ("pre", "<pre>", "</pre>"),
        ]
        .into_iter()
        .find_map(|(kind, open, close)| {
            source.strip_prefix(open).map(|body| (kind, body, close))
        })?;
        let (raw, rest) = body.split_once(close)?;
        if raw.contains('<') {
            return None;
        }
        let value = raw
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        if !usable(&value, 2048) {
            return None;
        }
        rows.push((kind, value));
        source = rest.trim_start();
    }
    (!rows.is_empty()).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn resource(html: &str) -> Value {
        json!({"type":"resource","resource":{"uri":"ui://reports/status","mimeType":"text/html;profile=mcp-app","text":html}})
    }

    #[test]
    fn strips_markup_into_bounded_static_blocks_and_falls_back_to_plain_text() {
        let inline = resource(
            "<!doctype html><html><body><h1>Title</h1><p>One &amp; two</p><pre>&lt;label&gt;</pre></body></html>",
        );
        let result = display(&[inline]).unwrap();
        assert_eq!(result["text"], "Title\n\nOne & two\n\n<label>");
        assert_eq!(
            result["inline"]["blocks"],
            json!([["h1", "Title"], ["p", "One & two"], ["pre", "<label>"]])
        );
        let mut external = resource("<p>Hello</p>");
        external["resource"]["uri"] = json!("https://invalid.example/");
        let mut wrong = resource("<p>Hello</p>");
        wrong["resource"]["mimeType"] = json!("text/html");
        let fallback = json!({"type":"text","text":"plain"});
        for rejected in [
            external,
            wrong,
            resource("<p class='request'>Untrusted</p>"),
            resource("<script>untrusted</script>"),
            resource("<p><a>Action</a></p>"),
            resource("<h1>Missing close"),
            resource(&"<p>one</p>".repeat(41)),
            resource(&format!("<pre>{}</pre>", "x".repeat(2049))),
            json!({"type":"resource_link","uri":"ui://external"}),
        ] {
            assert!(display(std::slice::from_ref(&rejected)).is_none());
            assert_eq!(
                display(&[rejected, fallback.clone()]).unwrap(),
                json!({"text":"plain","inline":{"unsupported":true}})
            );
        }
        assert!(display(&[fallback.clone(), fallback]).is_none());
    }
}
