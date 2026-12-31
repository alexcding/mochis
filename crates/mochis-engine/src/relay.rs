//! Turns what happens in the threads into the app's events.
use crate::conversation::{Kind, settles, waiting};
use crate::host::Host;
use crate::{Result, model::now};
use cascade_chat::ChatEngineEvent;
use cascade_chat::contracts::orchestration::{
    OrchestrationEventBody as Body, OrchestrationMessageRole as Role, OrchestrationSessionStatus as Status, OrchestrationThreadActivity as Activity,
    OrchestrationThreadActivityTone as Tone,
};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

/// Runs until the chats end. One task takes the events in turn, so that the app gets them in order.
pub async fn run(host: Host, mut events: UnboundedReceiver<ChatEngineEvent>) {
    while let Some(event) = events.recv().await {
        let ChatEngineEvent::Thread { thread_id, events } = event else { continue };
        for event in &events {
            if let Body::ThreadActivityAppended(p) = &event.body
                && p.activity.kind == "account.rate-limits.updated"
            {
                host.note_usage(&p.activity.payload)
            }
        }
        if let Ok(Some((group, bot))) = host.store().group_of(thread_id.as_str()) {
            for event in events {
                if let Err(e) = in_group(&host, &group, &bot, thread_id.as_str(), event.body).await {
                    tracing::warn!("an event of {bot} in a group was lost: {e:#}", e = anyhow::Error::from(e))
                }
            }
            continue;
        }
        if let Ok(Some(bot)) = host.store().side_of(thread_id.as_str()) {
            for event in events {
                if let Err(e) = on_side(&host, &bot, thread_id.as_str(), event.body).await {
                    tracing::warn!("an event of {bot}'s thread was lost: {e:#}", e = anyhow::Error::from(e))
                }
            }
            continue;
        }
        // A subagent's thread, or one of a bot that is gone.
        let Ok(Some(bot)) = host.store().bot_of(thread_id.as_str()) else { continue };
        for event in events {
            if let Err(e) = pass_on(&host, &bot, thread_id.as_str(), event.body).await {
                tracing::warn!("an event of {bot} was lost: {e:#}", e = anyhow::Error::from(e))
            }
        }
    }
}

async fn pass_on(host: &Host, bot: &str, thread: &str, body: Body) -> Result<()> {
    match body {
        Body::ThreadMessageSent(m) if m.role == Role::Assistant && m.streaming => host.tell(json!({
            "type": "conversation-delta", "agentId": bot, "turnId": m.turn_id, "messageId": m.message_id, "delta": m.text,
            "createdAt": m.created_at, "itemType": "agentMessage"
        })),
        Body::ThreadMessageSent(_) | Body::ThreadReverted(_) => changed(host, bot),
        Body::ThreadSessionSet(p) => {
            let now = p.session.active_turn_id.map(|t| t.to_string());
            let before = host.set_turn(bot, now.clone());
            if before == now {
                return Ok(());
            }
            if let Some(turn) = before {
                host.turn_ended(bot).await?;
                host.tell(json!({"type": "turn-completed", "agentId": bot, "turnId": turn}))
            }
            if let Some(turn) = now {
                host.tell(json!({"type": "turn-started", "agentId": bot, "turnId": turn}))
            }
        }
        Body::ThreadActivityAppended(p) => activity(host, bot, thread, &p.activity).await?,
        _ => {}
    }
    Ok(())
}

async fn activity(host: &Host, bot: &str, thread: &str, a: &Activity) -> Result<()> {
    if let Some(request) = settles(a) {
        host.tell(json!({"type": "agent-input-resolved", "requestId": request}));
        changed(host, bot)
    } else if a.kind.ends_with(".requested") {
        let Some(thread) = host.thread(thread).await? else { return Ok(()) };
        let Some(w) = waiting(bot, &thread, a) else { return Ok(()) };
        match w.kind {
            Kind::Approval => host.tell(json!({"type": "approval", "approval": w.shown})),
            Kind::Question => {
                let mut event = w.shown;
                event["type"] = json!("prompt");
                host.tell(event);
                changed(host, bot)
            }
        }
    } else if a.tone == Tone::Error {
        changed(host, bot)
    } else if a.kind == "tool.started" {
        let detail = a.payload.get("title").and_then(|t| t.as_str()).unwrap_or(&a.summary);
        host.tell(json!({"type": "turn-progress", "agentId": bot, "turnId": a.turn_id, "detail": detail, "running": true, "at": now()}))
    }
    Ok(())
}

/// A side thread: its turns, and what it asks the user.
async fn on_side(host: &Host, bot: &str, thread: &str, body: Body) -> Result<()> {
    match body {
        Body::ThreadSessionSet(p) => {
            let now = p.session.active_turn_id.map(|t| t.to_string());
            let failed = p.session.status == Status::Error && now.is_none();
            let before = host.set_thread_turn(thread, bot, now.clone());
            if before != now || failed {
                host.side_turn(bot, thread, now.is_none()).await?
            }
        }
        // Only what it says in its own turns: not the chat it started from.
        Body::ThreadMessageSent(m) if !m.streaming && (m.turn_id.is_some() || m.role != Role::Assistant) => host.side_said(bot, thread).await?,
        Body::ThreadActivityAppended(p) if p.activity.kind.ends_with(".requested") => {
            if let Some(t) = host.thread(thread).await? {
                host.group_waiting(bot, &t, &p.activity).await
            }
        }
        Body::ThreadActivityAppended(p) if settles(&p.activity).is_some() => {
            host.tell(json!({"type": "agent-input-resolved", "requestId": settles(&p.activity)}))
        }
        _ => {}
    }
    Ok(())
}

/// A bot's part in a group: only its turns' ends, and what it asks the user, matter to the app.
async fn in_group(host: &Host, group: &str, bot: &str, thread: &str, body: Body) -> Result<()> {
    match body {
        Body::ThreadSessionSet(p) => {
            let now = p.session.active_turn_id.map(|t| t.to_string());
            let failed = p.session.status == Status::Error && now.is_none();
            let before = host.set_thread_turn(thread, bot, now.clone());
            if before.is_some() && before != now
                && let Some(t) = host.thread(thread).await?
            {
                host.group_turn_ended(group, bot, &t).await?
            } else if before.is_none() && failed {
                host.group_turn_failed(group, bot, p.session.last_error.as_deref().unwrap_or("The bot's tool didn't start.")).await?
            }
        }
        Body::ThreadActivityAppended(p) if p.activity.kind.ends_with(".requested") => {
            if let Some(t) = host.thread(thread).await? {
                host.group_waiting(bot, &t, &p.activity).await
            }
        }
        Body::ThreadActivityAppended(p) if settles(&p.activity).is_some() => {
            host.tell(json!({"type": "agent-input-resolved", "requestId": settles(&p.activity)}))
        }
        _ => {}
    }
    Ok(())
}

fn changed(host: &Host, bot: &str) {
    host.tell(json!({"type": "conversation-invalidated", "agentId": bot}))
}
