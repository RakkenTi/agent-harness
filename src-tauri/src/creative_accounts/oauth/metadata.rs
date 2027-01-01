//! Discovery confirms the configured endpoints. Never follow a URL from JSON.
use super::{ACCEPT, Flow, Http, Provider, Result, json};
use serde::Deserialize;

pub(super) const ERROR: &str =
    "The provider’s OAuth configuration could not be verified. No sign-in was started.";

pub(in crate::creative_accounts) struct Site {
    pub resource: &'static str,
    pub protected: &'static str,
    pub issuer: &'static str,
    pub metadata: &'static str,
    pub authorize: &'static str,
    pub token: &'static str,
    pub revoke: &'static str,
    pub redirect: &'static str,
    pub require_issuer: bool,
    pub read: &'static str,
    pub create: &'static str,
}

pub(in crate::creative_accounts) fn site(provider: Provider) -> Site {
    match provider {
        Provider::Suno => Site {
            resource: "https://api.suno.com/mcp",
            protected: "https://api.suno.com/.well-known/oauth-protected-resource/mcp",
            issuer: "https://studio-api-prod.suno.com/api/v2/external/oauth",
            metadata: "https://studio-api-prod.suno.com/.well-known/oauth-authorization-server/api/v2/external/oauth",
            authorize: "https://studio-api-prod.suno.com/api/v2/external/oauth/authorize/",
            token: "https://studio-api-prod.suno.com/api/v2/external/oauth/token/",
            revoke: "https://studio-api-prod.suno.com/api/v2/external/oauth/revoke_token/",
            redirect: "http://127.0.0.1:49473/oauth/callback/suno",
            require_issuer: false,
            read: "api:v0 profile:read library:read",
            create: "api:v0 profile:read library:read credits:spend",
        },
        Provider::ElevenLabs => Site {
            resource: "https://api.elevenlabs.io/v1/mcp",
            protected: "https://api.elevenlabs.io/.well-known/oauth-protected-resource/v1/mcp",
            issuer: "https://api.us.elevenlabs.io",
            metadata: "https://api.us.elevenlabs.io/.well-known/oauth-authorization-server",
            authorize: "https://elevenlabs.io/app/oauth/authorize",
            token: "https://api.us.elevenlabs.io/v1/oauth/token",
            revoke: "https://api.us.elevenlabs.io/v1/oauth/revoke",
            redirect: "http://127.0.0.1:49473/oauth/callback/elevenlabs",
            require_issuer: true,
            read: "user_read",
            create: "user_read text_to_speech flows",
        },
        Provider::Meshy => Site {
            resource: "https://mcp.meshy.ai/mcp",
            protected: "https://mcp.meshy.ai/.well-known/oauth-protected-resource/mcp",
            issuer: "https://api.meshy.ai",
            metadata: "https://api.meshy.ai/.well-known/oauth-authorization-server",
            authorize: "https://www.meshy.ai/oauth/authorize",
            token: "https://api.meshy.ai/openapi/oauth/token",
            revoke: "https://api.meshy.ai/openapi/oauth/revoke",
            redirect: "http://127.0.0.1:49473/oauth/callback/meshy",
            require_issuer: true,
            // Meshy does not offer OAuth tool scopes. Avoid OIDC identity claims.
            read: "",
            create: "",
        },
    }
}

// Region is selected before authorization and remains part of the grant.
// All region-specific issuers must identify themselves on the callback.
pub(in crate::creative_accounts) fn regional(
    provider: Provider,
    region: crate::creative_accounts::Region,
) -> Site {
    use crate::creative_accounts::Region;
    let global = site(provider);
    if provider != Provider::ElevenLabs {
        return global;
    }
    macro_rules! isolated {
        ($zone:literal) => {
            Site {
                resource: concat!("https://api.", $zone, ".residency.elevenlabs.io/v1/mcp"),
                protected: concat!(
                    "https://api.",
                    $zone,
                    ".residency.elevenlabs.io/.well-known/oauth-protected-resource/v1/mcp"
                ),
                issuer: concat!("https://api.", $zone, ".residency.elevenlabs.io"),
                metadata: concat!(
                    "https://api.",
                    $zone,
                    ".residency.elevenlabs.io/.well-known/oauth-authorization-server"
                ),
                authorize: concat!(
                    "https://",
                    $zone,
                    ".residency.elevenlabs.io/app/oauth/authorize"
                ),
                token: concat!(
                    "https://api.",
                    $zone,
                    ".residency.elevenlabs.io/v1/oauth/token"
                ),
                revoke: concat!(
                    "https://api.",
                    $zone,
                    ".residency.elevenlabs.io/v1/oauth/revoke"
                ),
                ..global
            }
        };
    }
    match region {
        Region::Global => global,
        Region::Eu => isolated!("eu"),
        Region::In => isolated!("in"),
        Region::Sg => isolated!("sg"),
    }
}

impl Site {
    pub fn scopes(&self, create: bool) -> &'static str {
        if create { self.create } else { self.read }
    }
}

#[derive(Deserialize)]
struct Protected {
    resource: String,
    authorization_servers: Vec<String>,
    bearer_methods_supported: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

#[derive(Deserialize)]
struct Server {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    revocation_endpoint: String,
    response_types_supported: Vec<String>,
    grant_types_supported: Vec<String>,
    code_challenge_methods_supported: Vec<String>,
    token_endpoint_auth_methods_supported: Vec<String>,
    client_id_metadata_document_supported: bool,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
    revocation_endpoint_auth_methods_supported: Option<Vec<String>>,
    scopes_supported: Vec<String>,
}

fn supports(list: &[String], item: &str) -> bool {
    list.iter().any(|s| s == item)
}

pub(super) fn verify(
    http: &dyn Http,
    provider: Provider,
    create: bool,
    flow: &Flow<'_>,
) -> Result<Site> {
    let mut site = regional(provider, http.region());
    let scopes = site.scopes(create);
    flow.check()?;
    if http.resource(provider) != site.resource {
        return Err(ERROR);
    }
    let resource: Protected = json(
        http.request(site.protected, None, ACCEPT)
            .map_err(|_| ERROR)?,
        ERROR,
    )?;
    if resource.resource != site.resource
        || resource.authorization_servers != [site.issuer]
        || !supports(&resource.bearer_methods_supported, "header")
        || !scopes
            .split_ascii_whitespace()
            .all(|s| supports(&resource.scopes_supported, s))
    {
        return Err(ERROR);
    }
    flow.check()?;
    let server: Server = json(
        http.request(site.metadata, None, ACCEPT)
            .map_err(|_| ERROR)?,
        ERROR,
    )?;
    if server.issuer != site.issuer
        || server.authorization_endpoint != site.authorize
        || server.token_endpoint != site.token
        || server.revocation_endpoint != site.revoke
        || !server.client_id_metadata_document_supported
        || !supports(&server.response_types_supported, "code")
        || !supports(&server.grant_types_supported, "authorization_code")
        || !supports(&server.code_challenge_methods_supported, "S256")
        || !supports(&server.token_endpoint_auth_methods_supported, "none")
        || server
            .revocation_endpoint_auth_methods_supported
            .as_ref()
            .is_some_and(|m| !supports(m, "none"))
        || !scopes
            .split_ascii_whitespace()
            .all(|s| supports(&server.scopes_supported, s))
        || site.require_issuer && !server.authorization_response_iss_parameter_supported
    {
        return Err(ERROR);
    }
    // Also require iss if Suno starts advertising RFC 9207 in the future.
    site.require_issuer = server.authorization_response_iss_parameter_supported;
    flow.check()?;
    Ok(site)
}
