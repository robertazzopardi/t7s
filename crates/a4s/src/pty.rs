//! Re-exports the shared in-app PTY from k9tui, plus a4s session ids.
pub use k9tui::pty::Pty;

pub type SessionId = u64;
