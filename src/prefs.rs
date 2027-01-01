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
    /// The language the bots talk in. Empty is the Mac's own.
    pub language: String,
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
    /// Whether the user's other Macs may see this Mac's screen and use it, when this is their gateway.
    #[serde(default)]
    pub mac_screen: bool,
    /// How many minutes another Mac stays connected to this screen after it closes, so it opens again quickly.
    /// Never less than 3, which is what 0, unset, means.
    #[serde(default)]
    pub mac_screen_linger: u64,
    /// The Mochis id of every bot, by its id in the engine. It stays the same wherever the bot is copied,
    /// which gives it a new id there.
    pub origins: Vec<(String, String)>,
    /// This Mac's own sidebar, kept aside while it shows a gateway's, which comes back when it disconnects.
    pub own_layout: Option<Layout>,
}

/// How the sidebar is arranged: the same on every Mac, as the gateway keeps it. Which sections are folded,
/// what is muted and how the window looks stay with each Mac.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub pinned: Vec<String>,
    pub hidden: Vec<String>,
    /// Each section's name and chats.
    pub sections: Vec<(String, Vec<String>)>,
    pub marked: Vec<String>,
    pub starred: Vec<String>,
    pub unsuggested: Vec<String>,
    pub origins: Vec<(String, String)>,
}

impl Layout {
    pub fn of(prefs: &Prefs) -> Self {
        Self {
            pinned: prefs.pinned.clone(),
            hidden: prefs.hidden.clone(),
            sections: prefs.sections.iter().map(|s| (s.name.clone(), s.chats.clone())).collect(),
            marked: prefs.marked.clone(),
            starred: prefs.starred.clone(),
            unsuggested: prefs.unsuggested.clone(),
            origins: prefs.origins.clone(),
        }
    }

    /// Into this Mac's choices. A section keeps being folded here if one of that name was.
    pub fn put(self, prefs: &mut Prefs) {
        let closed = |name: &str| prefs.sections.iter().any(|s| s.name == name && s.closed);
        let sections = self.sections.into_iter().map(|(name, chats)| Section { closed: closed(&name), name, chats }).collect();
        prefs.sections = sections;
        (prefs.pinned, prefs.hidden, prefs.marked) = (self.pinned, self.hidden, self.marked);
        (prefs.starred, prefs.unsuggested, prefs.origins) = (self.starred, self.unsuggested, self.origins);
        prefs.now();
    }

    /// What `mine` changed since `base`, made to `theirs` as well, so that a change made on two Macs at once
    /// keeps both. What one took away goes, what one added comes, and the rest stays in their order.
    pub fn merge(base: &Self, mine: &Self, theirs: &Self) -> Self {
        let sections = |l: &Self| l.sections.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        let chats = |l: &Self, name: &str| l.sections.iter().find(|(n, _)| n == name).map(|(_, c)| c.clone()).unwrap_or_default();
        let names = merged(&sections(base), &sections(mine), &sections(theirs));
        Self {
            pinned: merged(&base.pinned, &mine.pinned, &theirs.pinned),
            hidden: merged(&base.hidden, &mine.hidden, &theirs.hidden),
            sections: names.into_iter().map(|n| {
                let all = merged(&chats(base, &n), &chats(mine, &n), &chats(theirs, &n));
                (n, all)
            }).collect(),
            marked: merged(&base.marked, &mine.marked, &theirs.marked),
            starred: merged(&base.starred, &mine.starred, &theirs.starred),
            unsuggested: merged(&base.unsuggested, &mine.unsuggested, &theirs.unsuggested),
            origins: {
                // A bot has one Mochis id. One that the other Mac gave a bot meanwhile gives way to the one here.
                let all = merged(&base.origins, &mine.origins, &theirs.origins);
                let given = |id: &str, origin: &str| mine.origins.iter().any(|(of, o)| of == id && o != origin) && !mine.origins.iter().any(|(of, o)| of == id && o == origin);
                all.iter().filter(|(id, origin)| !given(id, origin)).cloned().collect()
            },
        }
    }

    /// What to call this arrangement, to tell whether it changed.
    pub fn digest(&self) -> String {
        use sha2::Digest;
        crate::phone::hex(&sha2::Sha256::digest(serde_json::to_vec(self).unwrap_or_default())[..12])
    }
}

/// `theirs`, without what `mine` took away from `base` and with what it added.
fn merged<T: Clone + PartialEq>(base: &[T], mine: &[T], theirs: &[T]) -> Vec<T> {
    let mut all: Vec<T> = theirs.iter().filter(|x| !(base.contains(x) && !mine.contains(x))).cloned().collect();
    for x in mine {
        if !base.contains(x) && !all.contains(x) {
            all.push(x.clone())
        }
    }
    all
}

impl Prefs {
    /// Reads the saved choices. A missing or damaged file gives the usual ones.
    pub fn read(file: &Path) -> Self {
        let mut prefs: Self = std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        prefs.now();
        prefs
    }

    /// Its paths as they are now, though they were kept from before a folder moved, here or on the gateway.
    pub fn now(&mut self) {
        use crate::relocate::now;
        for path in &mut self.starred {
            *path = now(path)
        }
        for rule in &mut self.rules {
            rule.words = now(&rule.words);
            rule.only_in = rule.only_in.as_deref().map(now);
        }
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

/// A new Mochis id.
pub fn origin() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The Mochis id of a bot.
pub fn origin_of<'a>(origins: &'a [(String, String)], id: &str) -> Option<&'a str> {
    origins.iter().find(|(of, _)| of == id).map(|(_, origin)| origin.as_str())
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
    fn the_layout_goes_over_and_folding_stays() {
        let section = |name: &str, closed| Section { name: name.into(), chats: vec!["a".into()], closed };
        let there = Prefs { pinned: vec!["b".into()], sections: vec![section("Work", false), section("Home", false)], starred: vec!["x.md".into()], ..Default::default() };
        let mut here = Prefs { theme: Theme::Dark, muted: vec!["c".into()], sections: vec![section("Home", true)], ..Default::default() };
        let layout = Layout::of(&there);
        layout.clone().put(&mut here);
        assert_eq!(Layout::of(&here), layout);
        assert_eq!(here.sections.iter().map(|s| (s.name.as_str(), s.closed)).collect::<Vec<_>>(), [("Work", false), ("Home", true)]);
        assert_eq!((here.theme, here.muted.clone()), (Theme::Dark, vec!["c".to_owned()]), "this Mac's own choices stay");
        assert_eq!(layout.digest(), Layout::of(&there).digest());
        assert_ne!(layout.digest(), Layout::default().digest());
    }

    #[test]
    fn changes_on_two_macs_at_once_both_stay() {
        let of = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let base = Layout { pinned: of(&["a", "b"]), sections: vec![("Work".into(), of(&["c"]))], ..Default::default() };
        // Here b is unpinned and d marked; there a section is added and c moved into it.
        let mine = Layout { pinned: of(&["a"]), marked: of(&["d"]), ..base.clone() };
        let theirs = Layout { pinned: of(&["a", "b", "e"]), sections: vec![("Work".into(), of(&[])), ("Home".into(), of(&["c"]))], ..base.clone() };
        let both = Layout::merge(&base, &mine, &theirs);
        assert_eq!(both.pinned, of(&["a", "e"]));
        assert_eq!(both.marked, of(&["d"]));
        assert_eq!(both.sections, [("Work".to_owned(), of(&[])), ("Home".to_owned(), of(&["c"]))]);
        assert_eq!(Layout::merge(&base, &mine, &base), mine, "with nothing changed there, it is as here");
        let given = Layout { origins: vec![("n".into(), "made-up".into())], ..base.clone() };
        let moved = Layout { origins: vec![("n".into(), "real".into())], ..base.clone() };
        assert_eq!(Layout::merge(&base, &moved, &given).origins, [("n".to_owned(), "real".to_owned())], "one Mochis id for a bot");
    }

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
