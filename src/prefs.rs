//! Choices about this window: what is pinned and hidden, and how it looks. The engine keeps the rest.
use crate::rules::Rule;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// A named part of the sidebar, and the chats in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Section {
    pub name: String,
    pub chats: Vec<String>,
    /// Whether only its name shows.
    pub closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: Theme,
    /// Bots and groups, by id.
    pub pinned: Vec<String>,
    pub hidden: Vec<String>,
    pub sections: Vec<Section>,
    /// Chats marked as unread by hand.
    pub marked: Vec<String>,
    /// Files kept at the top of the Library, by path.
    pub starred: Vec<String>,
    /// Bots whose suggestions were hidden.
    pub unsuggested: Vec<String>,
    /// Chats that never show a notification.
    pub muted: Vec<String>,
    /// The voice of a call. Empty leaves it to Codex.
    pub voice: String,
    pub captions_off: bool,
    /// Whether the Mac takes dictation, even with Codex signed in.
    pub mac_dictates: bool,
    /// The user's standing answers.
    pub rules: Vec<Rule>,
    /// Whether the first bot has been made, so deleting every bot doesn't bring one back.
    pub started: bool,
    /// Whether the bots may use the apps on this Mac.
    pub computer_use: bool,
    /// Whether a phone may see this Mac's screen and use it.
    pub phone_screen: bool,
}

impl Prefs {
    /// Reads the saved choices. A missing or damaged file gives the usual ones.
    pub fn read(file: &Path) -> Self {
        std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?
        }
        let new = file.with_extension("new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, file)
    }
}

/// Adds the id, or takes it out if it is there.
pub fn toggle(list: &mut Vec<String>, id: &str) {
    match list.iter().position(|i| i == id) {
        Some(at) => _ = list.remove(at),
        None => list.push(id.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept() {
        let folder = std::env::temp_dir().join(format!("bots-prefs-{}", std::process::id()));
        let file = folder.join("window.json");
        assert_eq!(Prefs::read(&file), Prefs::default());
        let prefs = Prefs { theme: Theme::Dark, pinned: vec!["a".into()], ..Default::default() };
        prefs.write(&file).unwrap();
        assert_eq!(Prefs::read(&file), prefs);
        std::fs::write(&file, "{\"theme\": \"plaid\"}").unwrap();
        assert_eq!(Prefs::read(&file), Prefs::default());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
