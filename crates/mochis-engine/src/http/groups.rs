//! Groups, as the app calls them: channels. What changes one comes as a command, with the group it is for.
use crate::store::Draft;
use crate::{Error, Host, Result};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/channels", get(list))
        .route("/v1/channels/read", post(read))
        .route("/v1/channels/delete", post(delete))
        .route("/v1/channels/commands", post(command))
}

async fn list(State(host): State<Host>) -> Result<Json<Vec<Value>>> {
    Ok(Json(host.group_list()?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Of {
    channel_id: String,
}

async fn read(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    Ok(Json(host.group_page(&of.channel_id)?))
}

async fn delete(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.remove_group(&of.channel_id).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Command {
    Save { draft: Draft },
    #[serde(rename_all = "camelCase")]
    Send { text: String, recipient_agent_id: Option<String>, #[serde(default)] attachment_draft_ids: Vec<String> },
    #[serde(rename_all = "camelCase")]
    Read { through_sequence: i64 },
    #[serde(rename_all = "camelCase")]
    Stop { task_id: Option<String> },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Addressed {
    channel_id: String,
    #[serde(flatten)]
    command: Command,
}

async fn command(State(host): State<Host>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let Ok(a) = serde_json::from_value::<Addressed>(body) else { return Err(Error::NotYet) };
    let id = &a.channel_id;
    match a.command {
        Command::Save { draft } => return Ok(Json(json!(host.save_group(id, &draft)?))),
        Command::Send { text, recipient_agent_id, attachment_draft_ids } => {
            // The group's files are in a folder of its own, which every bot in it can read.
            let folder = host.data().join("group-files").join(id.replace(['/', '\\', '.'], "_"));
            let text = host.attach(&text, &attachment_draft_ids, &folder, None)?;
            host.say_in_group(id, &text, recipient_agent_id.as_deref()).await?
        }
        Command::Read { through_sequence } => host.read_group(id, through_sequence)?,
        Command::Stop { task_id } => host.stop_in_group(id, task_id.as_deref()).await?,
    }
    Ok(Json(json!({})))
}
