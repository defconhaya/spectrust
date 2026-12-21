//! Flags the front end and the MCP server share

use std::sync::atomic::AtomicBool;

/// Flags shared between the front end and the MCP server
#[derive(Default)]
pub struct Control {
    /// The front end must not run frames while this is set
    pub paused: AtomicBool,
}
