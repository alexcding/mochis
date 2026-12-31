//! A chat as the app shows it, made from the threads that `cascade-chat` keeps. Nothing here talks to anything.
use crate::model::Message;
use cascade_chat::contracts::orchestration::{
    OrchestrationLatestTurnState as TurnState, OrchestrationMessageRole as Role, OrchestrationThread as Thread,
    OrchestrationThreadActivity as Activity, OrchestrationThreadActivityTone as Tone,
};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Something a bot waits for the user to answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub request: String,
    pub kind: Kind,
    /// The run of the tool that asked, which has to be named in the answer.
    pub generation: Option<String>,
    /// What the app is told.
    pub shown: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Approval,
    Question,
}

fn field<'a>(a: &'a Activity, key: &str) -> Option<&'a str> {
    a.payload.get(key).and_then(Value::as_str)
}

/// Reads a request for the user, if this is one.
pub fn waiting(bot: &str, thread: &Thread, a: &Activity) -> Option<Waiting> {
    let request = field(a, "requestId")?.to_owned();
    let (kind, shown) = match a.kind.as_str() {
        "approval.requested" => {
            let (what, detail) = (field(a, "requestKind").unwrap_or("command"), field(a, "detail").unwrap_or(&a.summary));
            // Claude's comes with its tool's name in front, which the user's rules for commands know nothing of.
            // What was too long to show whole can't be checked against the user's rules: it goes without a
            // command, which no rule allows, and the user reads its start.
            let cut = a.payload.get("truncated") == Some(&json!(true));
            let command = if what == "command" && !cut { detail.strip_prefix("Bash: ").unwrap_or(detail) } else { "" };
            let reason = if what == "command" && !cut { "" } else { detail };
            let cwd = thread.worktree_path.as_deref().unwrap_or_default();
            let changes = if what == "file-change" && !cut { changed_path(detail) } else { String::new() };
            (Kind::Approval, json!({"requestId": request, "agentId": bot, "kind": what, "command": command, "reason": reason, "cwd": cwd, "grantRoot": changes}))
        }
        "user-input.requested" => (Kind::Question, json!({"requestId": request, "agentId": bot, "questions": a.payload["questions"]})),
        _ => return None,
    };
    Some(Waiting { request, kind, generation: field(a, "lifecycleGeneration").map(str::to_owned), shown })
}

/// The file an edit is for, which the user's rules for folders go by. Claude names its tool, then gives its input:
/// `Write: {"file_path": …}`.
fn changed_path(detail: &str) -> String {
    let input = detail.split_once(": ").map_or(detail, |(_, rest)| rest);
    let path = serde_json::from_str::<Value>(input).ok().and_then(|v| ["file_path", "notebook_path", "path"].iter().find_map(|k| v[k].as_str().map(str::to_owned)));
    path.or_else(|| input.trim().starts_with('/').then(|| input.trim().to_owned())).unwrap_or_default()
}

/// Whether this says that a request is over, whichever way it ended.
pub fn settles(a: &Activity) -> Option<&str> {
    let over = ["approval.resolved", "user-input.resolved", "provider.approval.respond.failed", "provider.user-input.respond.failed"];
    over.contains(&a.kind.as_str()).then(|| field(a, "requestId")).flatten()
}

/// What a thread still waits for. A request is over with its answer, and with the turn that made it.
pub fn all_waiting(bot: &str, thread: &Thread) -> Vec<Waiting> {
    let active = thread.session.as_ref().and_then(|s| s.active_turn_id.as_ref());
    let mut open: Vec<Waiting> = vec![];
    for a in &thread.activities {
        if let Some(over) = settles(a) {
            open.retain(|w| w.request != over)
        } else if active.is_some() && a.turn_id.as_ref().is_none_or(|t| Some(t) == active) {
            open.extend(waiting(bot, thread, a))
        }
    }
    open
}

/// Everything said in these threads, oldest first. `runs` names the routine that sent a message.
pub fn messages(threads: &[Thread], runs: &HashMap<String, String>) -> Vec<Message> {
    let mut all: Vec<Message> = vec![];
    for thread in threads {
        let from = all.len();
        all.extend(thread.messages.iter().filter(|m| m.role != Role::System && !m.text.is_empty()).map(|m| {
            let user = m.role == Role::User;
            let run = runs.get(m.id.as_str()).filter(|_| user);
            let (words, attachments) = if user { crate::attachments::split(&m.text) } else { (m.text.clone(), vec![]) };
            Message {
                id: m.id.to_string(),
                turn_id: m.turn_id.as_ref().map(ToString::to_string).unwrap_or_default(),
                author: if run.is_some() { "system" } else if user { "user" } else { "assistant" },
                text: run.cloned().unwrap_or(words),
                attachments,
                reactions: vec![],
                created_at: m.created_at.to_string(),
                status: if m.streaming { "streaming" } else { "completed" },
                item_type: if run.is_some() { "routine-run-event" } else if user { "userMessage" } else { "agentMessage" },
                question_prompt: None,
            }
        }));
        all.extend(thread.activities.iter().filter_map(|a| told(thread, a)));
        // Both kinds are in order by themselves, and a stable sort keeps what came at once as it was.
        all[from..].sort_by(|a, b| a.created_at.cmp(&b.created_at));
        stopped_early(thread, &mut all[from..]);
    }
    all
}

/// A question the bot asked, or what went wrong, as a message.
fn told(thread: &Thread, a: &Activity) -> Option<Message> {
    let mut message = Message {
        id: a.id.to_string(),
        turn_id: a.turn_id.as_ref().map(ToString::to_string).unwrap_or_default(),
        author: "assistant",
        text: String::new(),
        created_at: a.created_at.to_string(),
        status: "completed",
        item_type: "questionPrompt",
        question_prompt: None,
        attachments: vec![],
        reactions: vec![],
    };
    if a.kind == "user-input.requested" {
        let request = field(a, "requestId")?;
        let end = thread.activities.iter().find(|b| settles(b) == Some(request));
        message.question_prompt = Some(json!({"questions": a.payload["questions"], "resolution": end.map(|end| resolution(&a.payload["questions"], end))}));
    } else if a.tone == Tone::Error {
        message.author = "system";
        message.item_type = "error";
        message.text = field(a, "message").or(field(a, "detail")).unwrap_or(&a.summary).to_owned();
    } else {
        return None;
    }
    Some(message)
}

/// What the user answered, by the questions' ids. Claude names a question by its words, and gives several picks as
/// one text.
fn resolution(questions: &Value, end: &Activity) -> Value {
    let answers = &end.payload["answers"];
    let mut responses = serde_json::Map::new();
    for q in questions.as_array().into_iter().flatten() {
        let Some(id) = q["id"].as_str() else { continue };
        let given = answers.get(id).or_else(|| answers.get(q["question"].as_str()?));
        let picks: Vec<Value> = match given {
            Some(Value::Array(all)) => all.clone(),
            Some(Value::String(one)) if q["multiSelect"] == true => one.split(", ").map(Value::from).collect(),
            Some(one) if !one.is_null() => vec![one.clone()],
            _ => continue,
        };
        responses.insert(id.into(), json!({"answers": picks}));
    }
    json!({"status": if responses.is_empty() { "cancelled" } else { "answered" }, "responses": responses})
}

/// Marks the end of a turn that broke off, so that the app offers to try it again.
fn stopped_early(thread: &Thread, messages: &mut [Message]) {
    let Some(turn) = thread.latest_turn.as_ref().filter(|t| t.state == TurnState::Error) else { return };
    let last = messages.iter_mut().rev().find(|m| m.author == "assistant" && m.turn_id == turn.turn_id.as_str());
    if let Some(last) = last {
        last.status = "failed"
    }
}

/// The page of messages before one of them, or the newest page.
pub fn page(messages: &[Message], before: Option<&str>, limit: usize) -> (Vec<Message>, bool) {
    let end = before.map_or(messages.len(), |id| messages.iter().position(|m| m.id == id).unwrap_or(0));
    let start = end.saturating_sub(limit.max(1));
    (messages[start..end].to_vec(), start > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-01-01T00:00:0";

    fn thread(turn: Option<&str>, state: &str, messages: Value, activities: Value) -> Thread {
        serde_json::from_value(json!({
            "id": "t", "projectId": "p", "title": "", "modelSelection": {"provider": "claudeAgent", "model": "haiku"},
            "runtimeMode": "approval-required", "branch": null, "worktreePath": "/bots/a", "createdAt": AT.to_owned() + "0Z", "updatedAt": AT.to_owned() + "0Z",
            "latestTurn": {"turnId": "1", "state": state, "requestedAt": AT.to_owned() + "0Z", "startedAt": null, "completedAt": null, "assistantMessageId": null},
            "session": {"threadId": "t", "status": if turn.is_some() { "running" } else { "ready" }, "providerName": "claudeAgent",
                "runtimeMode": "approval-required", "activeTurnId": turn, "lastError": null, "updatedAt": AT.to_owned() + "0Z"},
            "messages": messages, "activities": activities, "proposedPlans": [], "checkpoints": [], "deletedAt": null
        }))
        .unwrap()
    }

    fn said(id: &str, role: &str, at: u8) -> Value {
        json!({"id": id, "role": role, "text": id, "turnId": "1", "streaming": false, "createdAt": format!("{AT}{at}Z"), "updatedAt": format!("{AT}{at}Z")})
    }

    fn happened(id: &str, kind: &str, tone: &str, at: u8, payload: Value) -> Value {
        json!({"id": id, "tone": tone, "kind": kind, "summary": id, "payload": payload, "turnId": "1", "createdAt": format!("{AT}{at}Z")})
    }

    #[test]
    fn a_question_and_its_answer_stand_where_they_were_asked() {
        let ask = json!({"requestId": "q", "questions": [{"id": "c", "header": "", "question": "Color?", "options": []}]});
        let t = thread(
            None,
            "completed",
            json!([said("hi", "user", 1), said("done", "assistant", 5)]),
            json!([happened("e1", "user-input.requested", "info", 2, ask), happened("e2", "user-input.resolved", "info", 3, json!({"requestId": "q", "answers": {"c": ["Red", "Blue"]}}))]),
        );
        let all = messages(std::slice::from_ref(&t), &HashMap::new());
        assert_eq!(all.iter().map(|m| &*m.id).collect::<Vec<_>>(), ["hi", "e1", "done"]);
        assert_eq!(all[1].question_prompt.as_ref().unwrap()["resolution"], json!({"status": "answered", "responses": {"c": {"answers": ["Red", "Blue"]}}}));
        assert!(all_waiting("a", &t).is_empty());
    }

    #[test]
    fn several_picks_are_kept_by_the_questions_id() {
        let questions = json!([{"id": "c", "question": "Color?", "multiSelect": true}, {"id": "d", "question": "Day?"}]);
        let end = serde_json::from_value(happened("e", "user-input.resolved", "info", 3, json!({"answers": {"Color?": "Red, Blue", "Day?": "May 1, 2027"}}))).unwrap();
        assert_eq!(resolution(&questions, &end)["responses"], json!({"c": {"answers": ["Red", "Blue"]}, "d": {"answers": ["May 1, 2027"]}}));
    }

    #[test]
    fn a_request_waits_until_it_is_answered_or_its_turn_is_over() {
        let ask = json!([happened("e1", "approval.requested", "approval", 2, json!({"requestId": "r", "requestKind": "command", "detail": "Bash: rm x", "lifecycleGeneration": "g"}))]);
        let open = all_waiting("a", &thread(Some("1"), "running", json!([]), ask.clone()));
        assert_eq!((open[0].kind, open[0].generation.as_deref()), (Kind::Approval, Some("g")));
        assert_eq!((&open[0].shown["command"], &open[0].shown["cwd"]), (&json!("rm x"), &json!("/bots/a")));
        assert!(all_waiting("a", &thread(None, "interrupted", json!([]), ask.clone())).is_empty());
        let long = json!([happened("e2", "approval.requested", "approval", 2, json!({"requestId": "s", "requestKind": "command", "detail": "Bash: git log xxx", "truncated": true}))]);
        let cut = &all_waiting("a", &thread(Some("1"), "running", json!([]), long))[0].shown;
        assert_eq!((&cut["command"], &cut["reason"]), (&json!(""), &json!("Bash: git log xxx")), "no rule can allow what wasn't seen whole");
        assert!(all_waiting("a", &thread(Some("2"), "running", json!([]), ask)).is_empty());
    }

    #[test]
    fn a_turn_that_broke_off_says_so_and_can_be_tried_again() {
        let broke = json!([happened("e1", "runtime.error", "error", 4, json!({"message": "No network"}))]);
        let all = messages(&[thread(None, "error", json!([said("hi", "user", 1), said("Well", "assistant", 2)]), broke)], &HashMap::new());
        assert_eq!((all[1].status, all[2].author, &*all[2].text), ("failed", "system", "No network"));
    }

    #[test]
    fn an_edit_says_which_file() {
        assert_eq!(changed_path(r#"Write: {"content":"hi","file_path":"/tmp/a.txt"}"#), "/tmp/a.txt");
        assert_eq!(changed_path(r#"NotebookEdit: {"notebook_path":"/n.ipynb"}"#), "/n.ipynb");
        assert_eq!(changed_path("/work/b.rs"), "/work/b.rs");
        assert_eq!(changed_path("Edit: not json"), "");
    }

    #[test]
    fn a_routines_message_shows_as_its_run() {
        let t = thread(None, "completed", json!([said("m", "user", 1), said("ok", "assistant", 2)]), json!([]));
        let all = messages(&[t], &HashMap::from([("m".to_owned(), "Tea".to_owned())]));
        assert_eq!((all[0].item_type, all[0].author, &*all[0].text), ("routine-run-event", "system", "Tea"));
    }

    #[test]
    fn pages_go_back_from_the_newest() {
        let t = thread(None, "completed", json!((1..=5).map(|n| said(&n.to_string(), "user", n)).collect::<Vec<_>>()), json!([]));
        let all = messages(&[t], &HashMap::new());
        let ids = |(page, more): (Vec<Message>, bool)| (page.into_iter().map(|m| m.id).collect::<String>(), more);
        assert_eq!(ids(page(&all, None, 2)), ("45".into(), true));
        assert_eq!(ids(page(&all, Some("4"), 2)), ("23".into(), true));
        assert_eq!(ids(page(&all, Some("2"), 2)), ("1".into(), false));
        assert_eq!(ids(page(&all, Some("gone"), 2)), (String::new(), false));
    }
}
