//! Signing in to an app on the web, as MCP's authorization asks: the app names who signs its users in, Mochis
//! registers itself there, and the user signs in on that site's own page. The code that comes back is traded for a
//! token, which the engine keeps and renews; the bots never see it.
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub access: String,
    pub refresh: Option<String>,
    /// Seconds since 1970.
    pub expires_at: Option<i64>,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub token_endpoint: String,
    pub resource: String,
}

impl Token {
    pub fn stale(&self) -> bool {
        self.expires_at.is_some_and(|at| at - 60 < chrono::Utc::now().timestamp())
    }
}

/// A sign-in that waits for the user.
#[derive(Clone, Debug)]
pub struct Pending {
    pub url: String,
    pub state: String,
    verifier: String,
    client_id: String,
    client_secret: Option<String>,
    token_endpoint: String,
    redirect: String,
}

fn random(bytes: usize) -> String {
    let mut all = vec![0u8; bytes];
    rand::rng().fill(&mut all[..]);
    URL_SAFE_NO_PAD.encode(all)
}

async fn json_at(http: &reqwest::Client, url: &str) -> Option<Value> {
    let response = http.get(url).header("Accept", "application/json").send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// The well-known places for a document about `at`: with its path after the name, then without.
fn well_known(at: &Url, name: &str) -> Vec<String> {
    let origin = at.origin().ascii_serialization();
    let path = at.path().trim_end_matches('/');
    let mut all = vec![];
    if !path.is_empty() {
        all.push(format!("{origin}/.well-known/{name}{path}"));
    }
    all.push(format!("{origin}/.well-known/{name}"));
    all
}

/// Whether the app wants a sign-in, and if so the page to sign in on.
pub async fn begin(http: &reqwest::Client, url: &str, redirect: &str) -> Result<Option<(String, Pending)>> {
    let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Mochis", "version": "1"}}});
    let probe = http.post(url).json(&hello).header("Accept", "application/json, text/event-stream").send().await.context("The app can't be reached")?;
    if probe.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    let named = probe.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).and_then(|h| {
        let at = h.find("resource_metadata=")? + "resource_metadata=".len();
        Some(h[at..].trim_start_matches('"').split(['"', ',']).next()?.to_owned())
    });
    let app = Url::parse(url)?;
    let mut places: Vec<String> = named.into_iter().collect();
    places.extend(well_known(&app, "oauth-protected-resource"));
    let mut resource = None;
    for place in places {
        if let Some(found) = json_at(http, &place).await {
            resource = Some(found);
            break;
        }
    }
    let server = resource.as_ref().and_then(|r| r["authorization_servers"][0].as_str()).map_or_else(|| app.origin().ascii_serialization(), str::to_owned);
    let server = Url::parse(&server)?;
    let mut meta = None;
    for place in well_known(&server, "oauth-authorization-server").into_iter().chain(well_known(&server, "openid-configuration")) {
        if let Some(found) = json_at(http, &place).await.filter(|m| m["authorization_endpoint"].is_string()) {
            meta = Some(found);
            break;
        }
    }
    let meta = meta.context("The app doesn't say where to sign in")?;
    let (authorize, token_endpoint) = (meta["authorization_endpoint"].as_str().unwrap_or_default(), meta["token_endpoint"].as_str().context("no token endpoint")?);
    let registration = meta["registration_endpoint"].as_str().context("The app doesn't let Mochis register itself")?;
    let asked = json!({
        "client_name": "Mochis", "redirect_uris": [redirect], "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"], "token_endpoint_auth_method": "none",
    });
    let client: Value = http.post(registration).json(&asked).send().await?.error_for_status().context("Mochis couldn't register with the app")?.json().await?;
    let client_id = client["client_id"].as_str().context("no client id")?.to_owned();
    let verifier = random(48);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random(24);
    let mut page = Url::parse(authorize)?;
    {
        let mut q = page.query_pairs_mut();
        q.append_pair("response_type", "code").append_pair("client_id", &client_id).append_pair("redirect_uri", redirect);
        q.append_pair("code_challenge", &challenge).append_pair("code_challenge_method", "S256").append_pair("state", &state).append_pair("resource", url);
        if let Some(scopes) = resource.as_ref().and_then(|r| r["scopes_supported"].as_array()).filter(|s| !s.is_empty()) {
            q.append_pair("scope", &scopes.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "));
        }
    }
    let pending = Pending {
        url: url.into(),
        state,
        verifier,
        client_id,
        client_secret: client["client_secret"].as_str().map(str::to_owned),
        token_endpoint: token_endpoint.into(),
        redirect: redirect.into(),
    };
    Ok(Some((page.into(), pending)))
}

async fn trade(http: &reqwest::Client, endpoint: &str, form: &[(&str, &str)], keep: &Token) -> Result<Token> {
    let answer = http.post(endpoint).form(form).header("Accept", "application/json").send().await?;
    if !answer.status().is_success() {
        bail!("The app refused the sign-in ({}).", answer.status())
    }
    let t: Value = answer.json().await?;
    Ok(Token {
        access: t["access_token"].as_str().context("no token")?.into(),
        refresh: t["refresh_token"].as_str().map(str::to_owned).or_else(|| keep.refresh.clone()),
        expires_at: t["expires_in"].as_i64().map(|s| chrono::Utc::now().timestamp() + s),
        ..keep.clone()
    })
}

/// Trades the code the sign-in page gave for a token.
pub async fn finish(http: &reqwest::Client, p: &Pending, code: &str) -> Result<Token> {
    let keep = Token { client_id: p.client_id.clone(), client_secret: p.client_secret.clone(), token_endpoint: p.token_endpoint.clone(), resource: p.url.clone(), ..Default::default() };
    let mut form = vec![("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &p.redirect), ("client_id", &p.client_id), ("code_verifier", &p.verifier), ("resource", &p.url)];
    if let Some(secret) = &p.client_secret {
        form.push(("client_secret", secret));
    }
    trade(http, &p.token_endpoint, &form, &keep).await
}

pub async fn renew(http: &reqwest::Client, t: &Token) -> Result<Token> {
    let refresh = t.refresh.as_deref().context("This sign-in can't be renewed")?;
    let mut form = vec![("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &t.client_id), ("resource", &t.resource)];
    if let Some(secret) = &t.client_secret {
        form.push(("client_secret", secret));
    }
    trade(http, &t.token_endpoint, &form, t).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_are_looked_for_with_the_path_first() {
        let at = Url::parse("https://mcp.example.com/v1/mcp/").unwrap();
        assert_eq!(well_known(&at, "oauth-protected-resource"), [
            "https://mcp.example.com/.well-known/oauth-protected-resource/v1/mcp",
            "https://mcp.example.com/.well-known/oauth-protected-resource"
        ]);
        assert_eq!(random(24).len(), 32);
        assert!(Token { expires_at: Some(0), ..Default::default() }.stale() && !Token::default().stale());
    }
}
