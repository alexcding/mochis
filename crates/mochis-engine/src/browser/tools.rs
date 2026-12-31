//! The bots' own hands on their browser: open a page, read it, and click or type in it. A page is read as its text
//! and a numbered list of what can be pressed or filled in, and the numbers are what a bot clicks and types into.
use super::{Browser, Conn};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;

/// Labels what can be used on the page with numbers, and gives back the page as text.
const LOOK: &str = r#"(() => {
  const seen = (el) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el);
    return r.width > 1 && r.height > 1 && s.visibility !== 'hidden' && s.display !== 'none' && r.bottom > 0 && r.top < innerHeight * 3; };
  const usable = 'a[href], button, input:not([type=hidden]), textarea, select, summary, [role=button], [role=link], [role=tab], [role=menuitem], [role=checkbox], [contenteditable=true], [onclick]';
  document.querySelectorAll('[data-mochis]').forEach((el) => el.removeAttribute('data-mochis'));
  const lines = []; let n = 0;
  for (const el of document.querySelectorAll(usable)) {
    if (!seen(el) || n >= 150) continue;
    n += 1; el.setAttribute('data-mochis', String(n));
    const kind = el.getAttribute('role') || el.tagName.toLowerCase() + (el.type && el.tagName === 'INPUT' ? ':' + el.type : '');
    // What is typed into a password, a one-time code or a card is never read: it would go to the model.
    const named = [el.name, el.id, el.placeholder, el.getAttribute('aria-label')].join(' ');
    const secret = el.type === 'password' || /password|one-time-code|cc-/.test(el.autocomplete || '')
      || /card|cc-?num|cvc|cvv|csc|security.?code|expir|\b(otp|pin|ssn)\b/i.test(named);
    const value = secret ? (el.value ? '(filled in)' : '') : el.value;
    const words = (el.innerText || value || el.getAttribute('aria-label') || el.placeholder || el.title || el.alt || '').trim().replace(/\s+/g, ' ').slice(0, 80);
    lines.push(`[${n}] ${kind} ${JSON.stringify(words)}`);
  }
  const text = (document.body ? document.body.innerText : '').replace(/\n{3,}/g, '\n\n').slice(0, 6000);
  return JSON.stringify({ title: document.title, url: location.href, text, controls: lines.join('\n') });
})()"#;

const TOOLS: &[(&str, &str, &str)] = &[
    ("browser_open", "Opens a web page in your own browser, and gives back what it says and what can be clicked or filled in on it.", r#"{"url": {"type": "string", "description": "The page's address"}}"#),
    ("browser_look", "Reads the page your browser shows now: its text, and its numbered controls.", "{}"),
    ("browser_click", "Clicks a numbered control from the last look at the page.", r#"{"ref": {"type": "integer", "description": "The control's number"}}"#),
    ("browser_type", "Types into a numbered field, in place of what it held. Set submit to press Enter after.", r#"{"ref": {"type": "integer"}, "text": {"type": "string"}, "submit": {"type": "boolean"}}"#),
    ("browser_press", "Presses a key on the page, such as Enter, Escape, Tab or ArrowDown.", r#"{"key": {"type": "string"}}"#),
    ("browser_scroll", "Scrolls the page down or up by a screen.", r#"{"direction": {"type": "string", "enum": ["down", "up"]}}"#),
    ("browser_back", "Goes back to the page before.", "{}"),
];

/// The tools that only read or move around pages, and press, type or send nothing.
pub const READING: [&str; 4] = ["browser_open", "browser_look", "browser_scroll", "browser_back"];

pub fn names() -> impl Iterator<Item = &'static str> {
    TOOLS.iter().map(|(name, _, _)| *name)
}

pub fn list() -> Vec<Value> {
    TOOLS
        .iter()
        .map(|(name, about, properties)| {
            let properties: Value = serde_json::from_str(properties).unwrap_or_default();
            let required: Vec<&String> = properties.as_object().map(|p| p.keys().filter(|k| *k != "submit").collect()).unwrap_or_default();
            let hints = json!({"readOnlyHint": READING.contains(name), "openWorldHint": true});
            json!({"name": name, "description": about, "inputSchema": {"type": "object", "properties": properties, "required": required}, "annotations": hints})
        })
        .collect()
}

/// The bot's tab: the one it used last, or a new one.
async fn tab(browser: &Browser, bot: &str) -> Result<String> {
    let own = browser.display().tabs.into_iter().rev().find(|t| t.owner_agent_id == bot);
    Ok(match own {
        Some(tab) => tab.id,
        None => browser.open("about:blank", Some(bot)).await?.id,
    })
}

async fn eval(conn: &Conn, session: &str, script: &str) -> Result<Value> {
    let said = conn.call(session, "Runtime.evaluate", json!({"expression": script, "returnByValue": true, "awaitPromise": true})).await?;
    if let Some(e) = said.get("exceptionDetails") {
        bail!("{}", e["exception"]["description"].as_str().or(e["text"].as_str()).unwrap_or("The page refused."))
    }
    Ok(said["result"]["value"].clone())
}

/// Waits a little for what an action set off, and for the page to load if it is loading.
async fn settle(conn: &Conn, session: &str) {
    tokio::time::sleep(Duration::from_millis(400)).await;
    for _ in 0..25 {
        if eval(conn, session, "document.readyState").await.is_ok_and(|s| s == "complete") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn look(conn: &Conn, session: &str) -> Result<String> {
    let seen: Value = serde_json::from_str(eval(conn, session, LOOK).await?.as_str().unwrap_or("{}"))?;
    Ok(format!(
        "{}\n{}\n\n{}\n\nControls:\n{}",
        seen["title"].as_str().unwrap_or_default(),
        seen["url"].as_str().unwrap_or_default(),
        seen["text"].as_str().unwrap_or_default(),
        seen["controls"].as_str().filter(|c| !c.is_empty()).unwrap_or("none")
    ))
}

/// The middle of a numbered control, scrolled into sight first.
async fn spot(conn: &Conn, session: &str, number: u64) -> Result<(f64, f64)> {
    let script = format!(
        "(() => {{ const el = document.querySelector('[data-mochis=\"{number}\"]'); if (!el) return null; el.scrollIntoView({{block: 'center'}}); \
         const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }})()"
    );
    let at = eval(conn, session, &script).await?;
    let (x, y) = (at[0].as_f64(), at[1].as_f64());
    x.zip(y).context("There is no such control now. Look at the page again.")
}

async fn click(conn: &Conn, session: &str, (x, y): (f64, f64)) -> Result<()> {
    for kind in ["mousePressed", "mouseReleased"] {
        conn.call(session, "Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1})).await?;
    }
    Ok(())
}

async fn press(conn: &Conn, session: &str, key: &str) -> Result<()> {
    for action in ["down", "up"] {
        let event = json!({"type": "key", "action": action, "key": key, "code": key, "text": "", "modifiers": 0});
        if let Some((method, params)) = super::input::command(&event, 1.0, 1.0) {
            conn.call(session, method, params).await?;
        }
    }
    Ok(())
}

/// Runs one of the browser tools for a bot, and says what the page shows after.
pub async fn run(browser: &Browser, bot: &str, name: &str, input: &Value) -> Result<String> {
    if name == "browser_open" {
        let url = input["url"].as_str().context("Give the page's address.")?;
        // A new tab opens on the page; the bot's own tab goes there. Either way it loads once.
        let (tab, new) = match browser.display().tabs.into_iter().rev().find(|t| t.owner_agent_id == bot) {
            Some(tab) => (tab.id, false),
            None => (browser.open(url, Some(bot)).await?.id, true),
        };
        let (conn, session) = browser.attach(&tab).await?;
        let done = async {
            if !new {
                conn.call(&session, "Page.navigate", json!({"url": super::checked(url)?})).await?;
            }
            settle(&conn, &session).await;
            look(&conn, &session).await
        }
        .await;
        Browser::detach(&conn, &session).await;
        return done;
    }
    let (conn, session) = browser.attach(&tab(browser, bot).await?).await?;
    let done = async {
        let number = || input["ref"].as_u64().context("Give the control's number.");
        match name {
            "browser_look" => {}
            "browser_click" => click(&conn, &session, spot(&conn, &session, number()?).await?).await?,
            "browser_type" => {
                click(&conn, &session, spot(&conn, &session, number()?).await?).await?;
                // What it held goes, so that the text is all there is.
                eval(&conn, &session, "document.execCommand('selectAll')").await.ok();
                conn.call(&session, "Input.insertText", json!({"text": input["text"].as_str().unwrap_or_default()})).await?;
                if input["submit"] == true {
                    press(&conn, &session, "Enter").await?
                }
            }
            "browser_press" => press(&conn, &session, input["key"].as_str().context("Name the key.")?).await?,
            "browser_scroll" => {
                let by = if input["direction"] == "up" { "-innerHeight * 0.8" } else { "innerHeight * 0.8" };
                eval(&conn, &session, &format!("scrollBy(0, {by})")).await?;
            }
            "browser_back" => {
                eval(&conn, &session, "history.back()").await?;
            }
            _ => bail!("There is no such tool."),
        }
        if name != "browser_look" {
            settle(&conn, &session).await;
        }
        look(&conn, &session).await
    }
    .await;
    Browser::detach(&conn, &session).await;
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_tool_says_what_it_needs() {
        let all = list();
        assert_eq!(all.len(), names().count());
        let typing = all.iter().find(|t| t["name"] == "browser_type").unwrap();
        assert_eq!(typing["inputSchema"]["required"], json!(["ref", "text"]));
    }

    #[tokio::test]
    #[ignore = "starts the Chrome on this Mac"]
    async fn a_bot_fills_in_a_form_and_reads_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let browser = Browser::new(dir.path(), |_| {});
        let page = "data:text/html,<input placeholder=Name><button onclick=\"document.body.append('Hello '+document.querySelector('[placeholder]').value)\">Greet</button>";
        let tab = browser.open("about:blank", Some("bot")).await.unwrap();
        let (conn, session) = browser.attach(&tab.id).await.unwrap();
        conn.call(&session, "Page.navigate", json!({"url": page})).await.unwrap();
        settle(&conn, &session).await;
        // Chrome won't load a data: page with a password in it, so it comes after.
        eval(&conn, &session, "document.body.insertAdjacentHTML('afterbegin', '<input type=password>'); document.querySelector('[type=password]').value = 'hunter2'").await.unwrap();
        eval(&conn, &session, "document.body.insertAdjacentHTML('beforeend', '<input name=cardnumber>'); document.querySelector('[name=cardnumber]').value = '4242 4242'").await.unwrap();
        Browser::detach(&conn, &session).await;
        let seen = run(&browser, "bot", "browser_look", &json!({})).await.unwrap();
        assert!(seen.contains("[1] input:password \"(filled in)\"") && !seen.contains("hunter2"), "a password stays out: {seen}");
        assert!(seen.contains("input:text \"(filled in)\"") && !seen.contains("4242"), "so does a card's number: {seen}");
        assert!(seen.contains("[2] input:text \"Name\"") && seen.contains("[3] button \"Greet\""), "{seen}");
        run(&browser, "bot", "browser_type", &json!({"ref": 2, "text": "Ada"})).await.unwrap();
        let after = run(&browser, "bot", "browser_click", &json!({"ref": 3})).await.unwrap();
        assert!(after.contains("Hello Ada"), "{after}");
        let other = run(&browser, "other", "browser_open", &json!({"url": "https://example.com"})).await.unwrap();
        assert!(other.contains("Example Domain"), "a bot with no tab gets a new one, on the page: {other}");
        browser.stop().await;
    }
}
