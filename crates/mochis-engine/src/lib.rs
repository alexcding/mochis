//! Mochis's own engine. It runs beside the app as one program and answers it over loopback HTTP and a WebSocket.
//!
//! - [`host`] does what is asked: makes bots, sends messages, stops turns.
//! - [`relay`] turns what the command-line tools say into the app's events.
//! - [`conversation`] turns a chat's threads into the page the app shows.
//! - [`instructions`] is what each bot is told about itself, its user and what it remembers.
//! - [`tools`] is the MCP server that gives the bots tools of their own.
//! - [`store`] keeps bots and memories. The chats themselves are in `cascade-chat`, which drives Claude Code and Codex.
//! - [`http`] is the API, with no rules of its own.
pub mod attachments;
pub mod config;
pub mod conversation;
pub mod error;
pub mod groups;
pub mod homes;
pub mod host;
pub mod http;
pub mod instructions;
pub mod model;
pub mod providers;
pub mod relay;
pub mod scheduler;
pub mod sides;
pub mod store;
pub mod tools;
pub mod transfer;
pub mod usage;

pub use config::Config;
pub use error::{Error, Result};
pub use host::Host;
pub mod schedule;
pub mod browser;
pub mod apps;
