//! Files sent with a message. The app uploads each one first, as a draft; when the message goes, the file moves
//! into a folder the bot can read, and the message says where it is, on a line of its own that the chat shows as
//! the file instead.
use crate::model::new_id;
use crate::{Error, Host, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// How a message names a file that came with it.
const MARK: (&str, &str) = ("[Attached file: ", "]");
/// The biggest file the engine takes.
pub const LARGEST: usize = 200 << 20;

fn drafts(data: &Path) -> PathBuf {
    data.join("attachment-drafts")
}

/// A file name that stays a name: no folders, nothing hidden.
fn plain(name: &str) -> String {
    let name: String = name.rsplit(['/', '\\']).next().unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() { "file".into() } else { name.chars().take(120).collect() }
}

/// A place for `name` in `folder` that nothing has taken yet.
fn free(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..).map(|n| folder.join(format!("{stem} {n}{ext}"))).find(|p| !p.exists()).unwrap()
}

/// The words with the lines that name files taken out, and the files they named.
pub fn split(text: &str) -> (String, Vec<Value>) {
    let mut files = vec![];
    let mut kept: Vec<&str> = text.lines().collect();
    while let Some(line) = kept.last() {
        if let Some(path) = line.strip_prefix(MARK.0).and_then(|l| l.strip_suffix(MARK.1)) {
            let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            files.insert(0, json!({"id": path, "name": name}));
            kept.pop();
        } else if line.trim().is_empty() && !files.is_empty() {
            kept.pop();
        } else {
            break;
        }
    }
    if files.is_empty() { (text.to_owned(), files) } else { (kept.join("\n"), files) }
}

impl Host {
    /// Keeps a file until the message it goes with is sent.
    pub fn upload(&self, name: &str, mime: &str, bytes: &[u8]) -> Result<Value> {
        if bytes.len() > LARGEST {
            return Err(Error::Invalid("That file is too big to send.".into()));
        }
        let (id, name) = (new_id(), plain(name));
        let folder = drafts(self.data()).join(&id);
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join(&name), bytes)?;
        Ok(json!({"id": id, "name": name, "mimeType": mime, "sizeBytes": bytes.len()}))
    }

    /// Moves the drafts into `folder`, and gives back the words with a line for each file. `shown` says how the
    /// message names the folder: as a path in the bot's own folder, or in full.
    pub fn attach(&self, text: &str, ids: &[String], folder: &Path, within: Option<&Path>) -> Result<String> {
        if ids.is_empty() {
            return Ok(text.to_owned());
        }
        std::fs::create_dir_all(folder)?;
        let mut lines = vec![];
        for id in ids {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(Error::Gone("That file"));
            }
            let draft = drafts(self.data()).join(id);
            let file = std::fs::read_dir(&draft).map_err(|_| Error::Gone("That file"))?.flatten().next().ok_or(Error::Gone("That file"))?;
            let to = free(folder, &file.file_name().to_string_lossy());
            if std::fs::rename(file.path(), &to).is_err() {
                std::fs::copy(file.path(), &to)?;
            }
            std::fs::remove_dir_all(&draft).ok();
            let named = within.and_then(|w| to.strip_prefix(w).ok()).unwrap_or(&to);
            lines.push(format!("{}{}{}", MARK.0, named.display(), MARK.1));
        }
        Ok(format!("{}\n\n{}", text.trim_end(), lines.join("\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_a_name() {
        assert_eq!(plain("../../etc/passwd"), "passwd");
        assert_eq!(plain(".hidden"), "hidden");
        assert_eq!(plain(""), "file");
    }

    #[test]
    fn the_chat_shows_files_apart_from_the_words() {
        let (words, files) = split("Read this.\n\n[Attached file: Attachments/spice.txt]\n[Attached file: Attachments/b.png]");
        assert_eq!(words, "Read this.");
        assert_eq!(files, vec![json!({"id": "Attachments/spice.txt", "name": "spice.txt"}), json!({"id": "Attachments/b.png", "name": "b.png"})]);
        assert_eq!(split("Just words.").0, "Just words.");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "").unwrap();
        assert_eq!(free(dir.path(), "a.txt"), dir.path().join("a 2.txt"));
    }
}
