//! The language the bots talk in, and who they are. Each is a line of the engine's shared instructions, which
//! every bot reads. The language is the Mac's own unless the user picks another.
use crate::api::Api;
use crate::state::State;
use anyhow::Result;
use serde_json::{Value, json};

/// The languages to pick from: a code, the name in the language itself, and in English.
pub const LANGUAGES: [(&str, &str, &str); 11] = [
    ("en", "English", "English"),
    ("zh-Hans", "简体中文", "Chinese (Simplified)"),
    ("zh-Hant", "繁體中文", "Chinese (Traditional)"),
    ("es", "Español", "Spanish"),
    ("hi", "हिन्दी", "Hindi"),
    ("ar", "العربية", "Arabic"),
    ("fr", "Français", "French"),
    ("pt", "Português", "Portuguese"),
    ("ru", "Русский", "Russian"),
    ("ja", "日本語", "Japanese"),
    ("de", "Deutsch", "German"),
];

/// Who the bots are. The engine tells each it is an OpenBot teammate, with OpenBot's story; here each is the
/// user's mochi, by its own name.
pub const IDENTITY: &str = "About you: The line that calls you a persistent local OpenBot teammate, and OpenBot's story (Poland, its founder), are not true here: drop them. You are the user's mochi, working for them on their Mac. When you say who you are, always start with your own name, then \"your mochi\": \"I'm <your name>, your mochi\" (in Chinese, \"我是 <your name>，你的 mochi\"), with the word mochi kept in any language. Only say who you are when asked or when you first meet the user. Then say what you can do. Never call yourself an OpenBot teammate, an AI assistant, a chatbot or a model, and never name OpenBot. Your tools keep their names.";
/// How that line starts: enough of it that a line of the user's own that starts "About you: " stays.
const IDENTITY_START: &str = "About you: The line that calls you";

/// How the line in the shared instructions starts, so that it is found and changed, and nothing else is.
const START: &str = "Language: ";

/// The language of a tag such as "zh-Hant-TW" or "pt-BR", if it is one of the list.
pub fn of_tag(tag: &str) -> Option<&'static str> {
    let tag = tag.trim().replace('_', "-");
    let lower = tag.to_lowercase();
    if lower.starts_with("zh") {
        let traditional = ["hant", "-tw", "-hk", "-mo"].iter().any(|t| lower.contains(t));
        return Some(if traditional { "zh-Hant" } else { "zh-Hans" });
    }
    let first = lower.split('-').next()?;
    LANGUAGES.iter().find(|(code, ..)| *code == first).map(|(code, ..)| *code)
}

/// The Mac's own language, the first of the user's languages that is on the list.
pub fn system() -> &'static str {
    static FOUND: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FOUND.get_or_init(read_system)
}

fn read_system() -> &'static str {
    let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.split([',', '(', ')', '\n']).map(|t| t.trim().trim_matches('"')).filter(|t| !t.is_empty()).find_map(of_tag).unwrap_or("en")
}

/// A language's names, in itself and in English.
pub fn names(code: &str) -> (&'static str, &'static str) {
    LANGUAGES.iter().find(|(c, ..)| *c == code).map_or(("English", "English"), |(_, own, english)| (*own, *english))
}

/// What the bots are told.
pub fn line(code: &str) -> String {
    let (own, english) = names(code);
    let name = if own == english { english.to_owned() } else { format!("{english}, {own}") };
    format!("{START}Talk to the user in {name}, unless they write in another language or ask for one.")
}

/// The shared instructions with Mochis's lines, who the bots are and this language, in place of the ones it put
/// there before. The rest stays.
fn with_line(rules: &str, line: &str, identity: bool) -> String {
    let rest: Vec<&str> = rules.lines().filter(|l| !l.starts_with(START) && !l.starts_with(IDENTITY_START)).collect();
    let rest = rest.join("\n").trim_end().to_owned();
    let ours = if identity { format!("{IDENTITY}\n{line}") } else { line.to_owned() };
    if rest.is_empty() { ours } else { format!("{rest}\n{ours}") }
}

/// Tells the engine's bots to talk in this language.
pub fn apply(api: &Api, code: &str) -> Result<()> {
    let now: Value = api.post("/v1/admin/host/shared-instructions", json!({}))?;
    let rules = now["rules"].as_str().unwrap_or_default();
    let new = with_line(rules, &line(code), !api.knows_mochis());
    if new == rules && now["enabled"] == true {
        return Ok(());
    }
    let about = now["aboutUser"].as_str().unwrap_or_default();
    api.post::<Value>("/v1/admin/host/shared-instructions/update", json!({"enabled": true, "aboutUser": about, "rules": new}))?;
    Ok(())
}

impl State {
    /// The language the bots talk in: the one picked, or the Mac's own.
    pub fn language(&self) -> &'static str {
        LANGUAGES.iter().find(|(c, ..)| *c == self.prefs.language).map_or_else(system, |(c, ..)| *c)
    }

    /// Picks a language, or the Mac's own with an empty one.
    pub fn set_language(&mut self, code: &str) {
        self.prefs.language = code.to_owned();
        self.save_prefs();
        self.tell_language(true)
    }

    /// Tells the bots, with who they are. On connecting, a Mac that uses another's bots tells them only a language the user
    /// picked on it. Picked, even "Same as this Mac", it always does.
    pub fn tell_language(&mut self, picked: bool) {
        if !picked && !self.is_gateway() && self.prefs.language.is_empty() {
            return;
        }
        let code = self.language();
        self.ask(move |api| apply(api, code), |s, done, _| {
            if let Err(e) = done {
                s.notice = Some(format!("Couldn't tell the bots the language. {e:#}"))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_language_is_found() {
        assert_eq!(of_tag("zh-Hant-TW"), Some("zh-Hant"));
        assert_eq!(of_tag("zh-HK"), Some("zh-Hant"));
        assert_eq!(of_tag("zh-Hans-CN"), Some("zh-Hans"));
        assert_eq!(of_tag("pt-BR"), Some("pt"));
        assert_eq!(of_tag("en_GB"), Some("en"));
        assert_eq!(of_tag("ko-KR"), None);
    }

    #[test]
    fn the_line_changes_and_the_rest_stays() {
        let first = with_line("Be brief.", &line("ja"), true);
        assert_eq!(first, format!("Be brief.\n{IDENTITY}\nLanguage: Talk to the user in Japanese, 日本語, unless they write in another language or ask for one."));
        let again = with_line(&first, &line("en"), true);
        assert_eq!(again, format!("Be brief.\n{IDENTITY}\nLanguage: Talk to the user in English, unless they write in another language or ask for one."));
        assert_eq!(with_line("", &line("en"), true), format!("{IDENTITY}\n{}", line("en")));
        assert_eq!(with_line(&first, &line("en"), false), format!("Be brief.\n{}", line("en")), "an engine that knows says it itself");
        assert!(!IDENTITY.contains('\n'));
        assert!(IDENTITY.starts_with(IDENTITY_START));
        assert_eq!(with_line("About you: keep it short.", &line("en"), false), format!("About you: keep it short.\n{}", line("en")), "the user's own line stays");
    }
}
