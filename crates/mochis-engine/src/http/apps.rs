//! The apps the bots use, their sign-ins, and the skills in each bot's folder.
use crate::apps::{SignIn, oauth};
use crate::{Error, Host, Result};
use axum::extract::{Query, State};
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/mcp-servers", get(list))
        .route("/v1/mcp-servers/save", post(save))
        .route("/v1/mcp-servers/delete", post(delete))
        .route("/v1/admin/mcp-servers/sign-in/start", post(start))
        .route("/v1/admin/mcp-servers/sign-in/status", post(status))
        .route("/v1/admin/mcp-servers/sign-in/cancel", post(cancel))
        .route("/v1/admin/skills/list", post(skills))
}

/// Where the sign-in page sends the user back to. It is the browser's, so it carries no token: the state it brings
/// says which sign-in it ends.
pub fn returns() -> Router<Host> {
    Router::new().route("/v1/apps/signed-in", get(signed_in))
}

fn failed(e: anyhow::Error) -> Error {
    e.downcast::<Error>().unwrap_or_else(Error::Internal)
}

async fn list(State(host): State<Host>) -> Result<Json<Vec<Value>>> {
    Ok(Json(host.gateway().apps.list()?))
}

/// The bots start their tools again, so that they see the apps as they are now.
async fn retell_all(host: &Host) -> Result<()> {
    for bot in host.bots()? {
        host.retell(&bot.id).await?
    }
    Ok(())
}

#[derive(Deserialize)]
struct Config {
    config: Value,
}

async fn save(State(host): State<Host>, Json(c): Json<Config>) -> Result<Json<Value>> {
    let saved = host.gateway().apps.save(c.config).await?;
    retell_all(&host).await?;
    Ok(Json(saved))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delete {
    mcp_server_id: String,
}

async fn delete(State(host): State<Host>, Json(d): Json<Delete>) -> Result<Json<Value>> {
    host.gateway().apps.remove(&d.mcp_server_id).await?;
    retell_all(&host).await?;
    Ok(Json(json!({})))
}

/// Starts a sign-in to an app on the web. Its page opens in the bots' browser, where the user signs in.
async fn start(State(host): State<Host>, Json(c): Json<Config>) -> Result<Json<Value>> {
    let url = c.config["url"].as_str().ok_or_else(|| Error::Invalid("Only an app on the web has a sign-in.".into()))?.to_owned();
    let apps = host.gateway().apps.clone();
    apps.sign_ins.lock().unwrap().insert(url.clone(), SignIn::default());
    let back = format!("{}/v1/apps/signed-in", host.gateway().url.trim_end_matches("/mcp"));
    let end = |result: Value| {
        if let Some(s) = apps.sign_ins.lock().unwrap().get_mut(&url) {
            s.result = Some(result)
        }
    };
    match oauth::begin(&apps.http, &url, &back).await {
        Ok(None) => end(json!({})),
        Ok(Some((page, pending))) => {
            let tab = host.browser().open(&page, None).await.map_err(failed)?;
            if let Some(s) = apps.sign_ins.lock().unwrap().get_mut(&url) {
                (s.pending, s.tab) = (Some(pending), Some(tab.id));
            }
        }
        Err(e) => end(json!({"error": format!("{e:#}")})),
    }
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Of {
    url: String,
}

async fn status(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    let all = host.gateway().apps.sign_ins.lock().unwrap();
    let s = all.get(&of.url).ok_or(Error::Gone("This sign-in"))?;
    Ok(Json(match (&s.result, &s.tab) {
        (Some(result), _) => json!({"result": result}),
        (None, Some(tab)) => json!({"tabId": tab}),
        (None, None) => json!({}),
    }))
}

async fn cancel(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    let gone = host.gateway().apps.sign_ins.lock().unwrap().remove(&of.url);
    if let Some(tab) = gone.and_then(|s| s.tab) {
        host.browser().close(&tab).await.ok();
    }
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Back {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn signed_in(State(host): State<Host>, Query(back): Query<Back>) -> Html<String> {
    let apps = host.gateway().apps.clone();
    let found = apps.sign_ins.lock().unwrap().iter().find(|(_, s)| s.pending.as_ref().is_some_and(|p| Some(&p.state) == back.state.as_ref())).map(|(url, s)| (url.clone(), s.clone()));
    let Some((url, s)) = found else { return Html(page("This sign-in has ended. Start it again in Mochis.")) };
    let result = match (back.code, back.error) {
        (Some(code), _) => match oauth::finish(&apps.http, s.pending.as_ref().unwrap(), &code).await {
            Ok(token) => apps.keep_sign_in(&url, &token).map(|()| json!({"ok": true})).unwrap_or_else(|e| json!({"error": e.to_string()})),
            Err(e) => json!({"error": format!("{e:#}")}),
        },
        (None, why) => json!({"error": why.unwrap_or_else(|| "The sign-in was refused.".into())}),
    };
    let ok = result["ok"] == true;
    if let Some(s) = apps.sign_ins.lock().unwrap().get_mut(&url) {
        (s.result, s.pending) = (Some(result), None);
    }
    if ok {
        apps.forget_url(&url).await;
        retell_all(&host).await.ok();
        host.tell(json!({"type": "error", "message": "You're signed in. Your bots can use the app now."}));
    }
    Html(page(if ok { "You're signed in. Your bots can use this app now." } else { "The sign-in didn't work. Try again in Mochis." }))
}

fn page(words: &str) -> String {
    format!("<!doctype html><meta charset=utf-8><title>Mochis</title><body style=\"font: 16px -apple-system, sans-serif; margin: 4em; color: #333\"><p>{words}</p>")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bot {
    agent_id: String,
}

/// The skills in a bot's folder, where Claude Code and Codex look for them.
async fn skills(State(host): State<Host>, Json(b): Json<Bot>) -> Result<Json<Vec<Value>>> {
    let bot = host.bot(&b.agent_id)?;
    Ok(Json(skills_in(Path::new(&bot.workspace_path))))
}

fn skills_in(folder: &Path) -> Vec<Value> {
    let mut all: Vec<Value> = vec![];
    for place in [".claude/skills", ".agents/skills"] {
        let Ok(entries) = std::fs::read_dir(folder.join(place)) else { continue };
        for entry in entries.flatten() {
            let slug = entry.file_name().to_string_lossy().into_owned();
            let Ok(text) = std::fs::read_to_string(entry.path().join("SKILL.md")) else { continue };
            if slug.starts_with('.') || all.iter().any(|s| s["slug"] == slug.as_str()) {
                continue;
            }
            let field = |key: &str| text.lines().take_while(|l| !l.is_empty()).find_map(|l| l.strip_prefix(key)?.strip_prefix(':').map(|v| v.trim().trim_matches('"').to_owned()));
            all.push(json!({"slug": slug, "name": field("name").unwrap_or_else(|| slug.clone()), "description": field("description").unwrap_or_default()}));
        }
    }
    all.sort_by(|a, b| a["slug"].as_str().cmp(&b["slug"].as_str()));
    all
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_skill_is_a_folder_with_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join(".claude/skills/pears");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: Pears\ndescription: \"Counts pears\"\n---\nCount.").unwrap();
        std::fs::create_dir_all(dir.path().join(".agents/skills/pears")).unwrap();
        std::fs::write(dir.path().join(".agents/skills/pears/SKILL.md"), "x").unwrap();
        std::fs::create_dir_all(dir.path().join(".claude/skills/empty")).unwrap();
        assert_eq!(super::skills_in(dir.path()), vec![serde_json::json!({"slug": "pears", "name": "Pears", "description": "Counts pears"})]);
    }
}
