use super::*;

#[test]
fn credentials_are_accepted_only_for_the_exact_selected_service() {
    for (provider, region) in [
        (Provider::Suno, Region::Global),
        (Provider::ElevenLabs, Region::Global),
        (Provider::ElevenLabs, Region::Eu),
        (Provider::ElevenLabs, Region::In),
        (Provider::ElevenLabs, Region::Sg),
        (Provider::Meshy, Region::Global),
    ] {
        let site = oauth::metadata::regional(provider, region);
        let headers = [("Authorization", "Bearer sample")];
        let post = Some((JSON, "{}"));
        assert!(route(provider, region, site.resource, post, &headers).is_ok());
        assert!(route(provider, region, site.resource, post, &[]).is_err());
        for bad in [
            "http://127.0.0.1",
            site.authorize,
            site.revoke,
            site.metadata,
            site.protected,
            site.token,
            &format!("{}?changed", site.resource),
            &format!("{}/", site.resource),
        ] {
            assert!(route(provider, region, bad, post, &headers).is_err());
        }
        if region != Region::Global {
            assert!(route(provider, region, provider.resource(), post, &headers).is_err());
            assert!(route(provider, Region::Global, site.resource, post, &headers).is_err());
        }
        assert!(route(provider, region, site.metadata, None, &headers).is_err());
        assert!(route(provider, region, site.metadata, None, &[("Accept", JSON)]).is_ok());
        for name in [
            "Cookie",
            "Origin",
            "Proxy-Authorization",
            "Host",
            "Content-Length",
            "Authorization",
        ] {
            assert!(
                route(
                    provider,
                    region,
                    site.resource,
                    post,
                    &[headers[0], (name, "other")]
                )
                .is_err()
            );
        }
        for value in ["Bearer one\ntwo", "Bearer ", "Basic fake"] {
            assert!(
                route(
                    provider,
                    region,
                    site.resource,
                    post,
                    &[("Authorization", value)]
                )
                .is_err()
            );
        }
    }
}

#[test]
fn launch_routes_and_response_bounds_fail_closed() {
    for target in [
        "file:///sample",
        "http://127.0.0.1:49473",
        "https://suno.com",
        "https://studio-api-prod.suno.com/api/v2/external/oauth/authorize/?client_id=wrong",
    ] {
        assert!(!auth_target(Provider::Suno, Region::Global, target));
    }
    for invalid in [
        "",
        "nil",
        "00000000-0000-0000-0000-000000000000",
        "https://suno.com/song/123",
        "../../",
    ] {
        assert_eq!(preview(invalid).unwrap_err(), DENIED);
    }
    let until = Instant::now() + Duration::from_secs(1);
    assert_eq!(read_limited("ok".as_bytes(), 2, until).unwrap(), "ok");
    assert_eq!(
        read_limited("over".as_bytes(), 3, until).unwrap_err(),
        INVALID
    );
    assert_eq!(read_limited(&[255u8][..], 3, until).unwrap_err(), INVALID);
    assert_eq!(
        read_limited("late".as_bytes(), 9, Instant::now()).unwrap_err(),
        FAILED
    );
    let mut headers = HeaderMap::new();
    headers.append("mcp-session-id", HeaderValue::from_static("first"));
    headers.append("mcp-session-id", HeaderValue::from_static("second"));
    assert!(header(&headers, "mcp-session-id", 1024).is_err());
}
