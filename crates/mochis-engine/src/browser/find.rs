//! Which Chrome to run. After Alma's `iabchrome/find.go` (MIT, yetone).
use std::path::{Path, PathBuf};

/// A browser named by the user comes first.
pub const PATH_SETTING: &str = "MOCHIS_BROWSER_PATH";

const MAC_APPS: [&str; 5] = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
];

const ON_PATH: [&str; 5] = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "chrome"];

fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The Chrome to run, or None when there is none.
pub fn browser(setting: Option<&str>, home: Option<&Path>, path: Option<&str>) -> Option<PathBuf> {
    if let Some(named) = setting.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(named)).filter(|p| runnable(p));
    }
    let in_home = home.into_iter().flat_map(|h| MAC_APPS.iter().map(move |app| h.join(app.trim_start_matches('/'))));
    let apps = MAC_APPS.iter().map(PathBuf::from).chain(in_home);
    let dirs: Vec<PathBuf> = path.map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    let on_path = ON_PATH.iter().flat_map(|name| dirs.iter().map(move |d| d.join(name)));
    apps.chain(on_path).find(|p| runnable(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_named_one_comes_first_and_must_run() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("chromium");
        std::fs::write(&fake, "#!/bin/sh\n").unwrap();
        assert_eq!(browser(fake.to_str(), None, None), None, "not runnable");
        std::process::Command::new("chmod").arg("+x").arg(&fake).status().unwrap();
        assert_eq!(browser(fake.to_str(), None, None), Some(fake.clone()));
        let found = browser(None, Some(Path::new("/nowhere")), dir.path().to_str());
        assert!(found.is_some(), "an installed Chrome or the one on PATH");
    }
}
