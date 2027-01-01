use super::*;
use crate::creative_accounts::{
    Provider,
    oauth::{CANCELLED, TIMEOUT, metadata::site},
};
use std::sync::atomic::AtomicBool;

fn get(query: &str) -> String {
    format!("GET /oauth/callback/suno?{query} HTTP/1.1\r\nHost: {HOST}\r\n\r\n")
}

#[test]
fn only_exact_callback_requests_with_one_matching_state_are_accepted() {
    let site = site(Provider::Suno);
    let valid = get("state=sample&code=abc%2Fdef");
    assert_eq!(
        parse(&valid, &site, "sample").unwrap().unwrap().as_str(),
        "abc/def"
    );
    for invalid in [
        get("state=other&code=abc"),
        get("code=abc"),
        get("state=sample&code=one&code=two"),
        get("state=sample&state=other&code=abc"),
        get("state=sample&cod%65=abc&code=abc"),
        get("state=sample&code=abc%ZZ"),
        get("state=sample&code=abc#extra"),
        valid.replace("GET ", "POST "),
        valid.replace(HOST, "localhost:49473"),
        valid.replace(HOST, "127.0.0.1:49474"),
        valid.replace(HOST, "example.invalid"),
        valid.replace(HOST, &format!("{HOST}\r\nHost: {HOST}")),
        valid.replace(HOST, &format!("{HOST}\r\nTransfer-Encoding: chunked")),
        valid.replace("Host:", " Location:"),
        valid.replace("/suno?", "/meshy?"),
        valid.replace("/suno?", "/../callback/suno?"),
        valid.replace("/suno?", "/%73uno?"),
        valid.replace("GET /", "GET http://127.0.0.1:49473/"),
        format!("{valid}next"),
    ] {
        assert!(parse(&invalid, &site, "sample").is_none());
    }
}
#[test]
fn issuer_and_state_bound_errors_stop_the_exchange_without_echoing_secrets() {
    let suno = site(Provider::Suno);
    for invalid in [
        "iss=https://api.meshy.ai&code=abc",
        "resource=https://example.invalid/&code=abc",
        "client_id=other&code=abc",
        "redirect_uri=http://localhost:49473/&code=abc",
        "code=abc&error=anything",
        "code=abc&access_token=anything",
        "code=abc%0a",
        "code=",
    ] {
        assert_eq!(
            parse(&get(&format!("state=sample&{invalid}")), &suno, "sample")
                .unwrap()
                .err(),
            Some(BAD)
        );
    }
    let denied = get("state=sample&error=access_denied&error_description=private");
    assert_eq!(parse(&denied, &suno, "sample").unwrap().err(), Some(DENIED));
    let eleven = site(Provider::ElevenLabs);
    let missing = get("state=sample&code=ok").replace("/suno?", "/elevenlabs?");
    assert_eq!(parse(&missing, &eleven, "sample").unwrap().err(), Some(BAD));
    let matched = missing.replace("code=ok", "code=ok&iss=https%3A%2F%2Fapi.us.elevenlabs.io");
    assert!(parse(&matched, &eleven, "sample").unwrap().is_ok());
}

#[test]
fn idle_loopback_obeys_cancellation_and_timeout() {
    let site = site(Provider::Meshy);
    for (flag, error) in [(true, CANCELLED), (false, TIMEOUT)] {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let flow = Flow {
            cancel: &AtomicBool::new(flag),
            deadline: Instant::now() + Duration::from_millis(20),
        };
        assert_eq!(receive(&socket, &site, "state", &flow).err(), Some(error));
    }
}
