//! The bots' browser: the Chrome on this Mac, without a window, with a profile of its own in the engine's folder, so
//! that a site a bot signed in to stays signed in and the user's own Chrome is left alone. It starts with the first
//! page that is opened and stops when the last one closes. After Alma's `iabchrome` (MIT, yetone).
mod cdp;
mod find;
pub mod input;
pub mod tools;

pub use cdp::{Conn, Event};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::json;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Each page's size, as a laptop's.
pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 800;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
    pub loading: bool,
    /// The bot it was opened for. A page it opens itself is the same bot's.
    pub owner_agent_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub tabs: Vec<Tab>,
    pub active_tab_id: String,
}

struct Live {
    conn: Conn,
    child: tokio::process::Child,
}

impl Live {
    /// Its helpers are in its process group, and go with it.
    fn end(&mut self) {
        if let Some(pid) = self.child.id() {
            // SAFETY: a signal to the process group it was started in, which is its own.
            unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
        }
        self.child.start_kill().ok();
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.end()
    }
}

type Tell = Arc<dyn Fn(&Display) + Send + Sync>;

#[derive(Clone)]
pub struct Browser(Arc<Inner>);

struct Inner {
    profile: PathBuf,
    live: Mutex<Option<Live>>,
    shown: std::sync::Mutex<Display>,
    tell: Tell,
}

impl Browser {
    /// `tell` hears each change of the tabs.
    pub fn new(data: &Path, tell: impl Fn(&Display) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Inner { profile: data.join("browser-profile"), live: Mutex::default(), shown: Default::default(), tell: Arc::new(tell) }))
    }

    pub fn display(&self) -> Display {
        self.0.shown.lock().unwrap().clone()
    }

    fn change(&self, how: impl FnOnce(&mut Display)) {
        let now = {
            let mut shown = self.0.shown.lock().unwrap();
            let before = shown.clone();
            how(&mut shown);
            if !shown.tabs.iter().any(|t| t.id == shown.active_tab_id) {
                shown.active_tab_id = shown.tabs.last().map(|t| t.id.clone()).unwrap_or_default();
            }
            (*shown != before).then(|| shown.clone())
        };
        if let Some(now) = now {
            (self.0.tell)(&now)
        }
    }

    /// The running browser, started if it isn't.
    pub async fn conn(&self) -> Result<Conn> {
        let mut live = self.0.live.lock().await;
        if let Some(l) = live.as_ref()
            && l.conn.alive().await
        {
            return Ok(l.conn.clone());
        }
        let started = self.start().await?;
        let conn = started.conn.clone();
        *live = Some(started);
        Ok(conn)
    }

    async fn start(&self) -> Result<Live> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let path = std::env::var("PATH").ok();
        let setting = std::env::var(find::PATH_SETTING).ok();
        let Some(chrome) = find::browser(setting.as_deref(), home.as_deref(), path.as_deref()) else {
            bail!("There's no Chrome on this Mac for the bots to browse with. Install Google Chrome, or name another in {}.", find::PATH_SETTING)
        };
        std::fs::create_dir_all(&self.0.profile)?;
        let (child, from, to) = spawn(&chrome, &self.0.profile)?;
        let conn = Conn::new(from, to);
        self.follow(conn.listen());
        conn.call("", "Target.setDiscoverTargets", json!({"discover": true})).await.context("Chrome didn't start")?;
        // Pages that were left from before: the profile opens none, but a crash can leave some.
        self.change(|d| d.tabs.clear());
        tracing::info!("the bots' browser started: {}", chrome.display());
        Ok(Live { conn, child })
    }

    /// Keeps the tabs as the browser says they are.
    fn follow(&self, mut events: tokio::sync::broadcast::Receiver<Event>) {
        let browser = self.clone();
        tokio::spawn(async move {
            loop {
                let event = match events.recv().await {
                    Ok(e) => e,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                let info = &event.params["targetInfo"];
                match event.method.as_str() {
                    "Target.targetCreated" | "Target.targetInfoChanged" if info["type"] == "page" => {
                        let id = info["targetId"].as_str().unwrap_or_default().to_owned();
                        let opener = info["openerId"].as_str().unwrap_or_default().to_owned();
                        let (title, url) = (info["title"].as_str().unwrap_or_default().to_owned(), info["url"].as_str().unwrap_or_default().to_owned());
                        browser.change(|d| {
                            let owner = d.tabs.iter().find(|t| t.id == opener).map(|t| t.owner_agent_id.clone()).unwrap_or_default();
                            match d.tabs.iter_mut().find(|t| t.id == id) {
                                Some(tab) => (tab.title, tab.url) = (title, url),
                                // Pages are added by `open`, which knows whose they are, or else are opened by one.
                                None if !opener.is_empty() => d.tabs.push(Tab { id, title, url, loading: false, owner_agent_id: owner }),
                                None => {}
                            }
                        });
                    }
                    "Target.targetDestroyed" => {
                        let id = event.params["targetId"].as_str().unwrap_or_default().to_owned();
                        browser.change(|d| d.tabs.retain(|t| t.id != id));
                    }
                    _ => {}
                }
            }
            // The browser is gone, and so are its pages.
            browser.change(|d| d.tabs.clear());
        });
    }

    /// Opens a page for a bot, and shows it.
    pub async fn open(&self, url: &str, owner: Option<&str>) -> Result<Tab> {
        let url = checked(url)?;
        let conn = self.conn().await?;
        let made = conn.call("", "Target.createTarget", json!({"url": url})).await?;
        let id = made["targetId"].as_str().context("no page")?.to_owned();
        let tab = Tab { id: id.clone(), title: url.clone(), url, loading: true, owner_agent_id: owner.unwrap_or_default().into() };
        self.change(|d| {
            d.tabs.retain(|t| t.id != id);
            d.tabs.push(tab.clone());
            d.active_tab_id = id.clone();
        });
        Ok(tab)
    }

    fn known(&self, tab: &str) -> Result<()> {
        if self.0.shown.lock().unwrap().tabs.iter().any(|t| t.id == tab) { Ok(()) } else { Err(crate::Error::Gone("This tab").into()) }
    }

    pub fn activate(&self, tab: &str) -> Result<()> {
        self.known(tab)?;
        self.change(|d| d.active_tab_id = tab.into());
        Ok(())
    }

    pub async fn close(&self, tab: &str) -> Result<()> {
        self.known(tab)?;
        self.conn().await?.call("", "Target.closeTarget", json!({"targetId": tab})).await?;
        self.change(|d| d.tabs.retain(|t| t.id != tab));
        if self.0.shown.lock().unwrap().tabs.is_empty() {
            self.stop().await
        }
        Ok(())
    }

    /// A session on a page, to drive it. Detach it when done.
    pub async fn attach(&self, tab: &str) -> Result<(Conn, String)> {
        self.known(tab)?;
        let conn = self.conn().await?;
        let attached = conn.call("", "Target.attachToTarget", json!({"targetId": tab, "flatten": true})).await?;
        let session = attached["sessionId"].as_str().context("no session")?.to_owned();
        Ok((conn, session))
    }

    pub async fn detach(conn: &Conn, session: &str) {
        conn.call("", "Target.detachFromTarget", json!({"sessionId": session})).await.ok();
    }

    /// Goes back or forward in a tab's history, or loads it again.
    pub async fn go(&self, tab: &str, how: &str) -> Result<()> {
        let (conn, session) = self.attach(tab).await?;
        let done = async {
            if how == "reload" {
                conn.call(&session, "Page.reload", json!({})).await?;
                return Ok(());
            }
            let history = conn.call(&session, "Page.getNavigationHistory", json!({})).await?;
            let at = history["currentIndex"].as_i64().unwrap_or(0) + if how == "back" { -1 } else { 1 };
            if let Some(entry) = history["entries"].as_array().and_then(|all| all.get(usize::try_from(at).ok()?)) {
                conn.call(&session, "Page.navigateToHistoryEntry", json!({"entryId": entry["id"]})).await?;
            }
            anyhow::Ok(())
        }
        .await;
        Self::detach(&conn, &session).await;
        done
    }

    pub async fn stop(&self) {
        if let Some(mut live) = self.0.live.lock().await.take() {
            live.end();
            live.child.wait().await.ok();
        }
        self.change(|d| d.tabs.clear());
    }
}

/// Only pages on the web, or a blank one.
pub(crate) fn checked(url: &str) -> Result<String> {
    let url = url.trim();
    // Another kind of address, such as `javascript:`, and not a host with its port.
    let scheme = url.split_once(':').filter(|(before, after)| !before.contains('/') && !after.starts_with(|c: char| c.is_ascii_digit()));
    if scheme.is_some() && !url.contains("://") && url != "about:blank" {
        return Err(crate::Error::Invalid("Only web pages can be opened.".into()).into());
    }
    let url = if url.contains("://") || url == "about:blank" { url.to_owned() } else { format!("https://{url}") };
    if !(url.starts_with("https://") || url.starts_with("http://") || url == "about:blank") {
        return Err(crate::Error::Invalid("Only web pages can be opened.".into()).into());
    }
    Ok(url)
}

fn pipe() -> Result<(RawFd, RawFd)> {
    let mut ends = [0; 2];
    // SAFETY: two descriptors are written into `ends`.
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    for end in ends {
        // SAFETY: a descriptor that was just made. The browser gets copies of its own ends at 3 and 4.
        unsafe { libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok((ends[0], ends[1]))
}

/// Starts Chrome with its DevTools pipes on descriptors 3, which it reads, and 4, which it writes, in a process
/// group of its own so that its helpers go with it.
fn spawn(chrome: &Path, profile: &Path) -> Result<(tokio::process::Child, tokio::net::unix::pipe::Receiver, tokio::net::unix::pipe::Sender)> {
    let (its_in, our_out) = pipe()?;
    let (our_in, its_out) = pipe()?;
    let mut command = tokio::process::Command::new(chrome);
    command
        .args([
            "--headless=new", "--remote-debugging-pipe", &format!("--user-data-dir={}", profile.display()),
            "--no-first-run", "--no-default-browser-check", "--disable-default-apps", "--disable-extensions",
            "--disable-background-networking", "--disable-component-update", "--disable-sync", "--disable-breakpad",
            "--disable-features=Translate,MediaRouter,OptimizationHints", "--metrics-recording-only",
            // Its own passwords, and none from the user's Keychain, which would ask.
            "--password-store=basic", "--use-mock-keychain", "--mute-audio", "--hide-scrollbars", "--force-color-profile=srgb",
            &format!("--window-size={WIDTH},{HEIGHT}"), "about:blank",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    // SAFETY: only calls that are safe between fork and exec.
    unsafe {
        command.pre_exec(move || {
            for (from, to) in [(its_in, 3), (its_out, 4)] {
                if from == to {
                    libc::fcntl(to, libc::F_SETFD, 0);
                } else if libc::dup2(from, to) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            libc::setpgid(0, 0);
            Ok(())
        });
    }
    let child = command.spawn();
    // SAFETY: each descriptor is owned here once, and closed when dropped.
    let (its_in, its_out, our_out, our_in) = unsafe { (OwnedFd::from_raw_fd(its_in), OwnedFd::from_raw_fd(its_out), OwnedFd::from_raw_fd(our_out), OwnedFd::from_raw_fd(our_in)) };
    drop((its_in, its_out));
    let child = child.with_context(|| format!("{} didn't start", chrome.display()))?;
    Ok((child, tokio::net::unix::pipe::Receiver::from_owned_fd(our_in)?, tokio::net::unix::pipe::Sender::from_owned_fd(our_out)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_pages_open() {
        assert_eq!(checked("example.com").unwrap(), "https://example.com");
        assert_eq!(checked(" http://a.b/c ").unwrap(), "http://a.b/c");
        assert_eq!(checked("localhost:8080/x").unwrap(), "https://localhost:8080/x");
        assert!(checked("file:///etc/passwd").is_err() && checked("javascript:alert(1)").is_err() && checked("chrome://settings").is_err());
    }

    /// Needs Chrome on this Mac.
    #[tokio::test]
    #[ignore = "starts the Chrome on this Mac"]
    async fn a_page_opens_and_closes() {
        let dir = tempfile::tempdir().unwrap();
        let heard = Arc::new(std::sync::Mutex::new(vec![]));
        let seen = heard.clone();
        let browser = Browser::new(dir.path(), move |d| seen.lock().unwrap().push(d.clone()));
        let tab = browser.open("about:blank", Some("bot")).await.unwrap();
        assert_eq!(browser.display().tabs[0].owner_agent_id, "bot");
        let (conn, session) = browser.attach(&tab.id).await.unwrap();
        let said = conn.call(&session, "Runtime.evaluate", json!({"expression": "1 + 1", "returnByValue": true})).await.unwrap();
        assert_eq!(said["result"]["value"], 2);
        Browser::detach(&conn, &session).await;
        browser.close(&tab.id).await.unwrap();
        assert!(browser.display().tabs.is_empty() && !heard.lock().unwrap().is_empty());
    }
}
