//! Starts each routine when its time comes. A run missed while the Mac slept or Mochis was closed happens once, as
//! soon as the engine is back, and the routine goes on from there.
use crate::host::Host;
use chrono::Utc;
use std::time::Duration;
use tokio::sync::Notify;

/// The longest it sleeps at a time, so that a change of the clock or a Mac that woke up is noticed.
const NAP: Duration = Duration::from_secs(30);

pub async fn run(host: Host, changed: std::sync::Arc<Notify>) {
    loop {
        let now = Utc::now();
        match host.store().due(now) {
            Ok(due) => {
                for routine in due {
                    if let Err(e) = host.store().ran(&routine, now) {
                        tracing::error!("routine {} can't move on: {e}", routine.id);
                        continue;
                    }
                    if let Err(e) = host.start_routine(&routine).await {
                        tracing::warn!("routine {} didn't start: {e}", routine.id)
                    }
                    // Its owner's list shows when it runs next: a bot's, or a group's.
                    let owner = routine.group.as_deref().unwrap_or(&routine.bot);
                    host.tell(serde_json::json!({"type": "routines-changed", "agentId": owner}));
                }
            }
            Err(e) => tracing::error!("can't read the routines: {e}"),
        }
        let next = host.store().next_due().ok().flatten().map(|t| (t - Utc::now()).to_std().unwrap_or_default());
        tokio::select! {
            () = tokio::time::sleep(next.map_or(NAP, |n| n.min(NAP))) => {}
            () = changed.notified() => {}
        }
    }
}
