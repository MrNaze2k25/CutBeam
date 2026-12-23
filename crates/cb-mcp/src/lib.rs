//! Lets AI agents work on the open project through the Model Context Protocol.
//!
//! Agents use the same commands as the interface, so everything they do can be
//! undone. Moving or firing the laser is refused unless the user allows it.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod http;
pub mod server;
pub mod stdio;
mod tools;
pub mod workspace;

pub use http::{HttpServer, new_token};
pub use server::{JournalEntry, McpServer, Permissions};
pub use stdio::serve_stdio;
pub use workspace::{JobSettings, SharedWorkspace, StartError, Workspace};
