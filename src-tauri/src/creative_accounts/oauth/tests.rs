//! Offline provider doubles. The browser test sends a synthetic callback to an
//! ephemeral loopback listener and never opens a browser or a provider session.
use super::*;
use crate::creative_accounts::Region;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpStream,
    sync::Mutex,
};

fn ok(body: Value) -> Reply {
    Reply {
        status: 200,
        body: body.to_string(),
        content_type: "application/json; charset=utf-8".into(),
        session: None,
    }
}
fn fields(query: &str) -> HashMap<String, String> {
    form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect()
}

struct Fixture<'a> {
    region: Region,
    site: Site,
    protected: Value,
    server: Value,
    reply: Value,
    commands: Mutex<Vec<(String, HashMap<String, String>)>>,
    cancel_on_exchange: Option<&'a AtomicBool>,
}
impl Fixture<'_> {
    fn new(provider: Provider) -> Self {
        Self::regional(provider, Region::Global)
    }
    fn regional(provider: Provider, region: Region) -> Self {
        let site = metadata::regional(provider, region);
        let scopes = site.create.split_ascii_whitespace().collect::<Vec<_>>();
        Self {
            region,
            protected: json!({
                "resource":site.resource, "authorization_servers":[site.issuer],
                "bearer_methods_supported":["header"],"scopes_supported":scopes,
            }),
            server: json!({
                "issuer":site.issuer, "authorization_endpoint":site.authorize,
                "token_endpoint":site.token, "revocation_endpoint":site.revoke,
                "code_challenge_methods_supported":["S256"],"grant_types_supported":["authorization_code"],
                "token_endpoint_auth_methods_supported":["none"], "response_types_supported":["code"],
                "client_id_metadata_document_supported":true,
                "authorization_response_iss_parameter_supported":site.require_issuer,
                "scopes_supported":scopes
            }),
            reply: json!({"access_token":"example.plus+/~=", "token_type":"Bearer", "expires_in":300}),
            site,
            commands: Mutex::default(),
            cancel_on_exchange: None,
        }
    }
}
impl Http for Fixture<'_> {
    fn region(&self) -> Region {
        self.region
    }
    fn request(
        &self,
        url: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> Result<Reply> {
        assert_eq!(headers, ACCEPT);
        if let Some((mime, payload)) = body {
            assert_eq!(mime, FORM);
            self.commands
                .lock()
                .unwrap()
                .push((url.to_owned(), fields(payload)));
            if url == self.site.token {
                if let Some(cancel) = self.cancel_on_exchange {
                    cancel.store(true, Ordering::Release);
                }
                return Ok(ok(self.reply.clone()));
            }
            assert_eq!(url, self.site.revoke);
            return Ok(ok(json!({})));
        }
        if url == self.site.protected {
            return Ok(ok(self.protected.clone()));
        }
        assert_eq!(url, self.site.metadata);
        Ok(ok(self.server.clone()))
    }
}

fn sign_in(
    http: &Fixture<'_>,
    provider: Provider,
    create: bool,
    cancel: &AtomicBool,
) -> Result<Grant> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = listener.local_addr().unwrap();
    let stream = Mutex::new(None);
    let proof = Mutex::new(String::new());
    let response = attempt(
        http,
        provider,
        create,
        cancel,
        &|target| {
            assert!(crate::creative_accounts::transport::auth_target(
                provider,
                http.region(),
                target
            ));
            let site = &http.site;
            let (endpoint, query) = target.split_once('?').unwrap();
            assert_eq!(endpoint, site.authorize);
            let q = fields(query);
            assert_eq!(q["client_id"], CLIENT_ID);
            assert_eq!(q["redirect_uri"], site.redirect);
            assert_eq!(q["resource"], http.resource(provider));
            assert_eq!(q["response_type"], "code");
            assert_eq!(q["code_challenge_method"], "S256");
            assert_eq!(q["state"].len(), 64);
            assert!(!q.contains_key("code_verifier") && !q.contains_key("client_secret"));
            assert_eq!(
                q.get("scope").map(String::as_str).unwrap_or(""),
                site.scopes(create)
            );
            assert_eq!(q.contains_key("scope"), provider != Provider::Meshy);
            *proof.lock().unwrap() = q["code_challenge"].clone();
            let mut socket = TcpStream::connect(origin).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let path = Url::parse(site.redirect).unwrap().path().to_owned();
            let mut params = vec![("state", q["state"].as_str()), ("code", "code+/%=")];
            if site.require_issuer {
                params.push(("iss", site.issuer));
            }
            write!(
                socket,
                "GET {path}?{} HTTP/1.1\r\nHost: 127.0.0.1:49473\r\n\r\n",
                form(&params).as_str()
            )
            .unwrap();
            *stream.lock().unwrap() = Some(socket);
            Ok(())
        },
        || Ok(listener),
    );
    let mut browser = String::new();
    stream
        .into_inner()
        .unwrap()
        .unwrap()
        .read_to_string(&mut browser)
        .unwrap();
    assert!(browser.starts_with("HTTP/1.1 200"));
    assert!(
        browser.contains("Cache-Control: no-store")
            && browser.contains("Referrer-Policy: no-referrer")
    );
    assert!(!browser.contains("code+") && !browser.contains("state="));
    let commands = http.commands.lock().unwrap();
    let (endpoint, q) = &commands[0];
    assert_eq!(endpoint, http.site.token);
    assert_eq!(q.len(), 6);
    assert_eq!(q["grant_type"], "authorization_code");
    assert_eq!(q["client_id"], CLIENT_ID);
    assert_eq!(q["resource"], http.resource(provider));
    assert_eq!(q["redirect_uri"], http.site.redirect);
    assert_eq!(q["code"], "code+/%=");
    assert_eq!(challenge(&q["code_verifier"]), proof.into_inner().unwrap());
    response
}

#[test]
fn pkce_matches_rfc_7636_appendix_b() {
    // Public test vector from https://www.rfc-editor.org/rfc/rfc7636#appendix-B
    assert_eq!(
        challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let verifier = nonce();
    assert_ne!(nonce().as_str(), verifier.as_str());
    assert_eq!(verifier.len(), 64);
    assert!(
        verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    );
}

#[test]
fn hosted_client_declaration_matches_the_three_public_redirects() {
    let document: Value =
        serde_json::from_str(include_str!("../../../../oauth/client.json")).unwrap();
    assert_eq!(document["client_id"], CLIENT_ID);
    assert_eq!(document["token_endpoint_auth_method"], "none");
    assert_eq!(document["grant_types"], json!(["authorization_code"]));
    assert_eq!(document["response_types"], json!(["code"]));
    assert!(document.get("client_secret").is_none());
    let redirect_uris = document["redirect_uris"].as_array().unwrap();
    assert_eq!(redirect_uris.len(), 3);
    for provider in [Provider::Suno, Provider::ElevenLabs, Provider::Meshy] {
        assert!(redirect_uris.contains(&json!(metadata::site(provider).redirect)));
    }
}

#[test]
#[ignore = "Public discovery over HTTPS only. Does not open a browser or sign in."]
fn validate_public_metadata_without_an_account() {
    use crate::creative_accounts::transport::Https;
    for (provider, region) in [
        (Provider::Suno, Region::Global),
        (Provider::Meshy, Region::Global),
        (Provider::ElevenLabs, Region::Global),
        (Provider::ElevenLabs, Region::Eu),
        (Provider::ElevenLabs, Region::In),
        (Provider::ElevenLabs, Region::Sg),
    ] {
        let http = Https(provider, region);
        let flow = Flow {
            cancel: &AtomicBool::new(false),
            deadline: Instant::now() + Duration::from_secs(40),
        };
        let site = metadata::verify(&http, provider, true, &flow)
            .unwrap_or_else(|_| panic!("Metadata verification failed for {provider:?} {region:?}"));
        assert_eq!(site.resource, http.resource(provider));
        println!("Verified {provider:?} {region:?}");
    }
}

#[test]
fn isolated_workspaces_never_fall_back_to_the_global_service() {
    let provider = Provider::ElevenLabs;
    let global = Fixture::new(provider);
    for region in [Region::Eu, Region::In, Region::Sg] {
        let http = Fixture::regional(provider, region);
        let grant = sign_in(&http, provider, true, &AtomicBool::new(false)).unwrap();
        assert!(grant.can_create());
        assert_ne!(grant.resource, provider.resource());
        assert_eq!(grant.resource, http.site.resource);
        assert!(revoke(&global, provider, &grant).is_err());
        assert!(global.commands.lock().unwrap().is_empty());
        revoke(&http, provider, &grant).unwrap();
        let mut wrong = Fixture::regional(provider, region);
        wrong.protected["resource"] = json!(provider.resource());
        let flow = Flow {
            cancel: &AtomicBool::new(false),
            deadline: Instant::now() + Duration::from_secs(5),
        };
        assert!(metadata::verify(&wrong, provider, false, &flow).is_err());
        assert!(wrong.commands.lock().unwrap().is_empty());
    }
}

#[test]
fn browser_code_flow_binds_all_three_resources_and_revocation_to_the_right_provider() {
    let mut callbacks = std::collections::HashSet::new();
    for provider in [Provider::Suno, Provider::ElevenLabs, Provider::Meshy] {
        assert!(callbacks.insert(metadata::site(provider).redirect));
        for create in [false, true] {
            let http = Fixture::new(provider);
            let grant = sign_in(&http, provider, create, &AtomicBool::new(false)).unwrap();
            assert_eq!(grant.token(), "example.plus+/~=");
            assert_eq!(grant.can_create(), create);
            assert!(!grant.expired());
            let other = if provider == Provider::Suno {
                Provider::Meshy
            } else {
                Provider::Suno
            };
            assert!(revoke(&http, other, &grant).is_err());
            revoke(&http, provider, &grant).unwrap();
            let commands = http.commands.lock().unwrap();
            assert_eq!(commands.len(), 2);
            let (url, q) = &commands[1];
            assert_eq!(url, http.site.revoke);
            assert_eq!(q["token"], grant.token());
            assert_eq!(q["client_id"], CLIENT_ID);
            assert_eq!(q["token_type_hint"], "access_token");
        }
    }
}

#[test]
fn rejects_unexpected_origins_downgrades_and_unavailable_scopes_before_the_browser() {
    let cancel = AtomicBool::new(false);
    for key in [
        "issuer",
        "authorization_endpoint",
        "token_endpoint",
        "revocation_endpoint",
        "code_challenge_methods_supported",
        "grant_types_supported",
        "response_types_supported",
        "client_id_metadata_document_supported",
        "authorization_response_iss_parameter_supported",
        "token_endpoint_auth_methods_supported",
        "scopes_supported",
        "revocation_endpoint_auth_methods_supported",
        "resource",
        "authorization_servers",
        "bearer_methods_supported",
    ] {
        let mut http = Fixture::new(Provider::ElevenLabs);
        let doc = if http.protected.get(key).is_some() && key != "scopes_supported" {
            &mut http.protected
        } else {
            &mut http.server
        };
        doc[key] = if doc[key].is_boolean() {
            json!(false)
        } else if doc[key].is_string() {
            json!("https://example.invalid/")
        } else {
            json!(["unsupported"])
        };
        assert_eq!(
            authorize(&http, Provider::ElevenLabs, true, &cancel, &|_| panic!(
                "browser opened"
            ))
            .err(),
            Some(metadata::ERROR)
        );
        assert!(http.commands.lock().unwrap().is_empty());
    }
}

#[test]
fn cancellation_stops_before_launch_or_revokes_a_grant_received_during_cancellation() {
    let cancel = AtomicBool::new(true);
    let mut http = Fixture::new(Provider::Suno);
    assert_eq!(
        authorize(&http, Provider::Suno, false, &cancel, &|_| panic!(
            "browser opened"
        ))
        .err(),
        Some(CANCELLED)
    );
    cancel.store(false, Ordering::Release);
    http.cancel_on_exchange = Some(&cancel);
    http.reply["access_token"] = json!("issued");
    assert_eq!(
        sign_in(&http, Provider::Suno, false, &cancel).err(),
        Some(CANCELLED)
    );
    let commands = http.commands.lock().unwrap();
    assert_eq!(commands[1].0, http.site.revoke);
    assert_eq!(commands[1].1["token"], "issued");
}

#[test]
fn browser_failure_and_refusal_never_exchange_a_code() {
    let http = Fixture::new(Provider::Suno);
    let cancel = AtomicBool::new(false);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = listener.local_addr().unwrap();
    let failed = attempt(
        &http,
        Provider::Suno,
        false,
        &cancel,
        &|_| Err("private browser error"),
        || Ok(listener),
    );
    assert!(
        failed
            .err()
            .is_some_and(|message| !message.contains("private"))
    );
    let new_listener = TcpListener::bind(origin).unwrap();
    let browser = Mutex::new(None);
    let denied = attempt(
        &http,
        Provider::Suno,
        false,
        &cancel,
        &|url| {
            let values = fields(url.split_once('?').unwrap().1);
            let mut socket = TcpStream::connect(origin).unwrap();
            write!(socket, "GET /oauth/callback/suno?state={}&error=access_denied HTTP/1.1\r\nHost: 127.0.0.1:49473\r\n\r\n", values["state"]).unwrap();
            *browser.lock().unwrap() = Some(socket);
            Ok(())
        },
        || Ok(new_listener),
    );
    assert!(denied.is_err());
    let mut socket = browser.into_inner().unwrap().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut body = String::new();
    socket.read_to_string(&mut body).unwrap();
    assert!(body.starts_with("HTTP/1.1 400") && !body.contains("access_denied"));
    assert!(http.commands.lock().unwrap().is_empty());
}

#[test]
fn response_scopes_can_reduce_but_never_expand_creation_authority() {
    let decode = |scope: Value, create| {
        token::decode(
            Provider::Suno,
            &metadata::site(Provider::Suno),
            create,
            ok(json!({
                "access_token":"sample", "token_type":"bearer", "scope":scope
            })),
            Instant::now(),
        )
    };
    let read = metadata::site(Provider::Suno).read;
    let full = metadata::site(Provider::Suno).create;
    assert!(!decode(json!(read), true).unwrap().can_create());
    assert!(decode(json!(full), true).unwrap().can_create());
    assert!(decode(json!(full), false).is_err());
    for invalid in [
        json!(null),
        json!("profile:read"),
        json!(""),
        json!(format!("{full} offline_access")),
    ] {
        assert!(decode(invalid, true).is_err());
    }
    let expired = simulated_grant("sample", true, true);
    assert!(!expired.can_create());
    assert!(expired.remaining().is_zero());
}

#[test]
fn local_lifetime_respects_the_exchange_start_server_expiry_and_session_cap() {
    let decode = |body| {
        let now = Instant::now();
        let grant = token::decode(
            Provider::Meshy,
            &metadata::site(Provider::Meshy),
            false,
            ok(body),
            now,
        )
        .unwrap();
        grant.expires.duration_since(now)
    };
    let mut value = json!({"access_token":"sample","token_type":"Bearer"});
    assert_eq!(decode(value.clone()), Duration::from_secs(895));
    value["expires_in"] = json!(120);
    assert_eq!(decode(value.clone()), Duration::from_secs(115));
    value["expires_in"] = json!(86400);
    assert_eq!(decode(value), Duration::from_secs(3600));
}

#[test]
fn bearer_must_be_a_safe_unexpired_header_value_and_no_token_is_reflected() {
    let decode = |r| {
        token::decode(
            Provider::Meshy,
            &metadata::site(Provider::Meshy),
            false,
            r,
            Instant::now(),
        )
    };
    let fresh = json!({"access_token":"test", "token_type":"Bearer", "expires_in":"120"});
    assert!(!decode(ok(fresh.clone())).unwrap().expired());
    for (k, bad) in [
        ("expires_in", json!(null)),
        ("expires_in", json!(0)),
        ("expires_in", json!(4)),
        ("token_type", json!("Basic")),
        ("access_token", json!("sample\r\ninjected")),
        ("access_token", json!("abc=def")),
        ("scope", json!("openid profile")),
        ("error", json!("secret")),
    ] {
        let mut body = fresh.clone();
        body[k] = bad;
        let error = decode(ok(body)).err().unwrap();
        assert!(!error.contains("secret") && !error.contains("sample"));
    }
    let mut redirect = ok(fresh.clone());
    redirect.status = 302;
    assert!(decode(redirect).is_err());
    let mut html = ok(fresh);
    html.content_type = "text/html".into();
    assert!(decode(html).is_err());
}
