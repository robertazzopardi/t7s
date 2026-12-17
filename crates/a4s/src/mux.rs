//! Session domain: lifecycle, persistence, and status reactions.

use std::{
    collections::HashSet,
    env, io,
    path::{Path, PathBuf, absolute},
    time::{Instant, SystemTime},
};

use crossterm::terminal;
use k9tui::widgets::{status_line::FOOTER_HEIGHT, top_bar::TOPBAR_HEIGHT};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    agent::{AgentProfile, profile, resolve_command},
    manifest::{self, Entry},
    pty::{Pty, SessionId},
    session::Session,
    status::{Status, StatusTracker},
};

/// Update pushed from a background task into the app's event loop.
pub enum BackgroundEvent {
    /// Status reported by an agent hook (`a4s notify`).
    Hook { id: SessionId, status: Status },
    /// New output arrived on this session's PTY.
    Output(SessionId),
    /// Once a second: idle detection and exit polling.
    Tick,
}

/// Create vs restart: resume flag and IO error verb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachMode {
    Start,
    Restart,
}

impl AttachMode {
    const fn resume(self) -> bool {
        matches!(self, Self::Restart)
    }

    const fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Restart => "restart",
        }
    }
}

/// Owns running and restored sessions, focus, and manifest state.
pub struct SessionMux {
    pub sessions_by_id: Vec<Session>,
    /// Most recently focused first.
    pub recent: Vec<SessionId>,
    pub focused: Option<SessionId>,
    pub next_id: SessionId,
    /// Loaded entries with an unknown agent, re-saved untouched.
    pub orphans: Vec<Entry>,
    /// Repos whose manifest is already reflected in memory.
    pub loaded_repos: HashSet<PathBuf>,
    /// Where manifests are saved; `None` turns persistence off (tests).
    pub state_home: Option<PathBuf>,
    /// Error from the latest save, reported on exit if quitting with it.
    pub save_error: Option<String>,
}

impl SessionMux {
    #[must_use]
    pub fn new() -> Self {
        Self {
            sessions_by_id: Vec::new(),
            recent: Vec::new(),
            focused: None,
            next_id: 1,
            orphans: Vec::new(),
            loaded_repos: HashSet::new(),
            state_home: None,
            save_error: None,
        }
    }

    pub fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.sessions_by_id.iter_mut().find(|s| s.id == id)
    }

    #[must_use]
    pub fn session(&self, id: SessionId) -> Option<&Session> {
        self.sessions_by_id.iter().find(|s| s.id == id)
    }

    fn name_taken(&self, name: &str) -> bool {
        self.sessions_by_id.iter().any(|s| s.name == name)
            || self.orphans.iter().any(|o| o.name == name)
    }

    /// Next unused session name starting from `base` (`base`, `base-2`, ...).
    #[must_use]
    pub fn default_name(&self, base: &str) -> String {
        if !self.name_taken(base) {
            return base.to_string();
        }
        let max = self.sessions_by_id.len() + self.orphans.len() + 2;
        (2..=max)
            .map(|i| format!("{base}-{i}"))
            .find(|candidate| !self.name_taken(candidate))
            .unwrap_or_default()
    }

    /// Validate and spawn a new session. On success returns its id.
    ///
    /// # Errors
    /// Returns a status-line message when the name/dir is invalid or spawn fails.
    pub fn create_session(
        &mut self,
        name: &str,
        profile: &'static AgentProfile,
        dir: &Path,
        socket: Option<&Path>,
        bg_tx: UnboundedSender<BackgroundEvent>,
    ) -> Result<SessionId, String> {
        let name = name.trim();
        let dir = &resolve_dir(
            dir,
            env::var_os("HOME").map(PathBuf::from).as_deref(),
        );
        if name.is_empty() {
            return Err("name must not be empty".into());
        }
        if !dir.is_dir() {
            return Err(format!(
                "directory `{}` does not exist",
                dir.display()
            ));
        }
        if self.name_taken(name) {
            return Err(format!("name `{name}` is already in use"));
        }
        let repo = manifest::repo_root(dir);
        if let Some(r) = &repo {
            let _ = self.adopt_repo(r);
            // Adopt can load a row with this name from the repo manifest.
            if self.name_taken(name) {
                return Err(format!("name `{name}` is already in use"));
            }
        }
        let id = self.next_id;
        let pty =
            attach_pty(id, profile, dir, AttachMode::Start, socket, bg_tx)?;
        self.next_id += 1;
        self.sessions_by_id.push(Session {
            id,
            name: name.to_string(),
            agent: profile,
            dir: dir.clone(),
            pty: Some(pty),
            status: StatusTracker::new(Instant::now()),
            created: SystemTime::now(),
            repo,
        });
        self.persist();
        self.focus_session(id);
        Ok(id)
    }

    /// Updates recent/focused only; caller sets the UI view.
    pub fn focus_session(&mut self, id: SessionId) {
        self.focused = Some(id);
        self.recent.retain(|r| *r != id);
        self.recent.insert(0, id);
    }

    /// Focus the `n`th session, 1-based. Returns whether a session was focused.
    pub fn focus_nth(&mut self, n: usize) -> bool {
        n.checked_sub(1)
            .and_then(|i| self.sessions_by_id.get(i))
            .map(|s| s.id)
            .is_some_and(|id| {
                self.focus_session(id);
                true
            })
    }

    /// Kill the child by dropping its PTY. The row stays as `Exited`.
    pub fn kill_session(&mut self, id: SessionId) {
        if let Some(s) = self.session_mut(id)
            && !s.is_exited()
        {
            s.pty = None;
            s.mark_killed(SystemTime::now());
        }
    }

    pub fn forget_session(&mut self, id: SessionId) {
        self.sessions_by_id.retain(|s| s.id != id || !s.is_exited());
        let gone = !self.sessions_by_id.iter().any(|s| s.id == id);
        if gone {
            self.persist();
            self.recent.retain(|r| *r != id);
            if self.focused == Some(id) {
                self.focused = None;
            }
        }
    }

    /// Respawn an exited session. Keeps the id and resets status tracking.
    ///
    /// # Errors
    /// Returns a status-line message when the session is still live or spawn fails.
    pub fn restart_session(
        &mut self,
        id: SessionId,
        socket: Option<&Path>,
        bg_tx: UnboundedSender<BackgroundEvent>,
    ) -> Result<(), String> {
        let Some((agent, dir, exited)) = self
            .session_mut(id)
            .map(|s| (s.agent, s.dir.clone(), s.is_exited()))
        else {
            return Ok(());
        };
        if !exited {
            return Err("Only exited sessions can be restarted".into());
        }
        let pty =
            attach_pty(id, agent, &dir, AttachMode::Restart, socket, bg_tx)?;
        if let Some(s) = self.session_mut(id) {
            s.pty = Some(pty);
            s.status = StatusTracker::new(Instant::now());
        }
        Ok(())
    }

    /// Write bytes to a session's PTY.
    pub fn send(&mut self, id: SessionId, bytes: &[u8]) -> bool {
        self.session_mut(id).is_some_and(|s| {
            !s.is_exited()
                && s.pty.as_mut().is_some_and(|p| p.write(bytes).is_ok())
        })
    }

    fn update_status(
        &mut self,
        id: SessionId,
        agent_visible: bool,
        f: impl FnOnce(&mut Session),
    ) -> bool {
        let Some(s) = self.session_mut(id) else {
            return false;
        };
        let before = s.status.status();
        f(s);
        let now_blocked =
            before != Status::Blocked && s.status.status() == Status::Blocked;
        now_blocked && !agent_visible
    }

    /// Returns true if the app should ring the bell.
    pub fn on_output(&mut self, id: SessionId, agent_visible: bool) -> bool {
        self.update_status(id, agent_visible, |s| {
            if let Some(pty) = &s.pty {
                let now = Instant::now();
                if s.status.wants_screen() {
                    let text = pty.screen().screen().contents();
                    s.status.observe(&text, s.agent, now);
                } else {
                    s.status.observe_output(now);
                }
            }
        })
    }

    /// Returns true if the app should ring the bell.
    pub fn on_hook(
        &mut self,
        id: SessionId,
        status: Status,
        agent_visible: bool,
    ) -> bool {
        self.update_status(id, agent_visible, |s| s.status.hook(status))
    }

    /// Idle detection and exit polling. Returns true if any hidden session
    /// became blocked.
    pub fn on_tick(&mut self, agent_visible_id: Option<SessionId>) -> bool {
        let ids: Vec<_> = self.sessions_by_id.iter().map(|s| s.id).collect();
        let mut ring = false;
        for id in ids {
            let visible = agent_visible_id == Some(id);
            ring |= self.update_status(id, visible, |s| {
                s.status.tick(Instant::now());
                if !s.is_exited()
                    && let Some(code) = s.pty.as_mut().and_then(Pty::try_exit)
                {
                    s.status.exited(code, SystemTime::now());
                }
            });
        }
        ring
    }

    pub fn mark_all_killed(&mut self, now: SystemTime) {
        for s in &mut self.sessions_by_id {
            s.mark_killed(now);
        }
    }

    /// Save every session's manifest entry into `save_error` on failure.
    pub fn persist(&mut self) {
        let Some(home) = &self.state_home else {
            return;
        };
        let entries: Vec<Entry> = self
            .sessions_by_id
            .iter()
            .map(|s| Entry {
                name: s.name.clone(),
                agent: s.agent.name.to_string(),
                dir: s.dir.clone(),
                repo: s.repo.clone(),
                created: Some(s.created),
                ended: s.status.ended(),
                exit_code: s.status.exit_code(),
            })
            .chain(self.orphans.iter().cloned())
            .collect();
        self.save_error = manifest::save(&entries, home)
            .err()
            .map(|e| format!("could not save sessions: {e}"));
    }

    /// Turn saved entries into exited sessions; unknown agents become orphans.
    /// Returns the names of the orphaned ones.
    pub fn add_entries(&mut self, entries: Vec<Entry>) -> Vec<String> {
        let mut unknown = Vec::new();
        for e in entries {
            let Some(agent) = profile(&e.agent) else {
                unknown.push(e.name.clone());
                self.orphans.push(e);
                continue;
            };
            let now = SystemTime::now();
            let created = e.created.unwrap_or(now);
            let mut status = StatusTracker::new(Instant::now());
            status.exited(e.exit_code.unwrap_or(0), e.ended.unwrap_or(now));
            self.sessions_by_id.push(Session {
                id: self.next_id,
                name: e.name,
                agent,
                dir: e.dir,
                pty: None,
                status,
                created,
                repo: e.repo,
            });
            self.next_id += 1;
        }
        unknown
    }

    /// Load manifests. Returns `(warnings, unknown_agent_names)`.
    pub fn load(&mut self, home: &Path) -> (Vec<String>, Vec<String>) {
        let loaded = manifest::load(home);
        self.loaded_repos.extend(loaded.repos);
        let unknown = self.add_entries(loaded.entries);
        (loaded.warnings, unknown)
    }

    /// Before a repo's manifest is first written, pull in its existing
    /// entries so saving cannot drop them. Returns `(warnings, unknown)`.
    pub fn adopt_repo(&mut self, repo: &Path) -> (Vec<String>, Vec<String>) {
        let Some(home) = self.state_home.clone() else {
            return (Vec::new(), Vec::new());
        };
        if self.loaded_repos.contains(repo) {
            return (Vec::new(), Vec::new());
        }
        let mut warnings = Vec::new();
        if let Some(entries) = manifest::load_repo(repo, &home, &mut warnings) {
            let fresh = entries
                .into_iter()
                .filter(|e| {
                    !self.sessions_by_id.iter().any(|s| s.name == e.name)
                        && !self.orphans.iter().any(|o| o.name == e.name)
                })
                .collect();
            let unknown = self.add_entries(fresh);
            self.loaded_repos.insert(repo.to_path_buf());
            (warnings, unknown)
        } else {
            (warnings, Vec::new())
        }
    }
}

impl Default for SessionMux {
    fn default() -> Self {
        Self::new()
    }
}

fn spawn_pty(
    id: SessionId,
    cmd: &[String],
    dir: &Path,
    socket: Option<&Path>,
    bg_tx: UnboundedSender<BackgroundEvent>,
) -> io::Result<Pty> {
    let mut env = vec![("A4S_SESSION_ID".to_string(), id.to_string())];
    if let Some(sock) = socket {
        env.push(("A4S_SOCKET".into(), sock.display().to_string()));
    }
    let (rows, cols) = initial_size();
    Pty::spawn(cmd, dir, &env, rows, cols, move || {
        let _ = bg_tx.send(BackgroundEvent::Output(id));
    })
}

/// Resolve the launch command and spawn a PTY for `id`.
///
/// # Errors
/// Empty agent command, or the PTY failed to start (`failed to start/restart …`).
pub fn attach_pty(
    id: SessionId,
    agent: &AgentProfile,
    dir: &Path,
    mode: AttachMode,
    socket: Option<&Path>,
    bg_tx: UnboundedSender<BackgroundEvent>,
) -> Result<Pty, String> {
    let cmd = launch_command(agent, mode.resume())?;
    spawn_pty(id, &cmd, dir, socket, bg_tx)
        .map_err(|e| format!("failed to {} {}: {e}", mode.verb(), agent.name))
}

/// Expand a leading `~` to `home` and make `dir` absolute.
pub(crate) fn resolve_dir(dir: &Path, home: Option<&Path>) -> PathBuf {
    let dir = match (dir.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => dir.to_path_buf(),
    };
    absolute(&dir).unwrap_or(dir)
}

fn initial_size() -> (u16, u16) {
    terminal::size().map_or((24, 80), |(cols, rows)| {
        (
            rows.saturating_sub(TOPBAR_HEIGHT + FOOTER_HEIGHT + 2)
                .max(1),
            cols.saturating_sub(2).max(1),
        )
    })
}

fn launch_command(
    profile: &AgentProfile,
    resume: bool,
) -> Result<Vec<String>, String> {
    let cmd = resolve_command(
        profile.resume.filter(|_| resume).unwrap_or(profile.command),
    );
    if cmd.is_empty() {
        return Err("empty agent command".into());
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_name_avoids_existing_and_orphans() {
        let mut mux = SessionMux::new();
        assert_eq!(mux.default_name("claude"), "claude");
        mux.orphans.push(Entry {
            name: "claude".into(),
            agent: "nope".into(),
            dir: "/".into(),
            repo: None,
            created: None,
            ended: None,
            exit_code: None,
        });
        assert_eq!(mux.default_name("claude"), "claude-2");
        mux.add_entries(vec![Entry {
            name: "claude-2".into(),
            agent: "claude".into(),
            dir: "/".into(),
            repo: None,
            created: None,
            ended: None,
            exit_code: None,
        }]);
        assert_eq!(mux.default_name("claude"), "claude-3");
    }

    #[test]
    fn resolve_dir_expands_tilde_and_relative() {
        // Platform-native abs home: Unix `/home/me` becomes `D:\home\me\` via
        // absolute() on Windows, which breaks equality with the literal path.
        let home = env::temp_dir().join("a4s-resolve-home");
        let abs_home = absolute(&home).unwrap_or_else(|_| home.clone());
        assert_eq!(resolve_dir(Path::new("~"), Some(&home)), abs_home);
        assert_eq!(
            resolve_dir(Path::new("~/src"), Some(&home)),
            absolute(home.join("src")).unwrap_or_else(|_| home.join("src"))
        );
        let rel = resolve_dir(Path::new("src"), Some(&home));
        assert!(rel.is_absolute() && rel.ends_with("src"), "{rel:?}");
        let abs = env::temp_dir().join("a4s-resolve-abs");
        assert_eq!(
            resolve_dir(&abs, Some(&home)),
            absolute(&abs).unwrap_or_else(|_| abs.clone())
        );
    }
}
