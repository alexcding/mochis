use anyhow::{Context, Result};
use std::path::PathBuf;

/// How the app starts the engine. The names are those the app already uses for OpenBot's engine, so that it can
/// start either.
#[derive(Clone)]
pub struct Config {
    /// The engine's own files.
    pub data: PathBuf,
    /// One folder per bot, which it works in.
    pub bots: PathBuf,
    /// What the app signs in with.
    pub secret: String,
}

impl Config {
    pub fn read(args: impl Iterator<Item = String>, var: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let data = args.filter_map(|a| a.strip_prefix("--user-data-dir=").map(PathBuf::from)).last();
        let need = |key: &str| var(key).filter(|v| !v.is_empty()).with_context(|| format!("{key} isn't set"));
        Ok(Self {
            data: data.context("--user-data-dir isn't given")?.join("mochis"),
            bots: need("OPENBOT_LOCAL_SERVER_ROOT")?.into(),
            secret: need("OPENBOT_LOCAL_SERVER_SECRET")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_needs_its_folders_and_a_secret() {
        let read = |secret: &str| {
            let vars = [("OPENBOT_LOCAL_SERVER_ROOT", "/bots"), ("OPENBOT_LOCAL_SERVER_SECRET", secret)];
            Config::read(["--user-data-dir=/data".to_owned()].into_iter(), |k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()))
        };
        assert_eq!(read("s").unwrap().data, PathBuf::from("/data/mochis"));
        assert!(read("").is_err(), "an empty secret would let anyone in");
    }
}
