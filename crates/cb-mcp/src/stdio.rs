//! One JSON message per line on the standard input and output.

use crate::server::McpServer;
use std::io::{self, BufRead, Write};

/// Serves until the input closes. Nothing else may write to `output`.
pub fn serve_stdio(
    server: &McpServer,
    input: impl BufRead,
    mut output: impl Write,
) -> io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = server.handle_text(&line) {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
}
