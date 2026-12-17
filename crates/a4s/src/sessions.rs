//! Session lifecycle wrappers on `App` (table refresh + status line + view).

use std::{
    io::{Write, stdout},
    path::Path,
    time::SystemTime,
};

use k9tui::widgets::table::TableDataState;

use crate::{
    agent::AgentProfile,
    app::{AgentMode, App, View},
    pty::SessionId,
    session::Session,
    status::Status,
};

impl App {
    pub(crate) fn session_mut(
        &mut self,
        id: SessionId,
    ) -> Option<&mut Session> {
        self.mux.session_mut(id)
    }

    /// Index into `sessions_by_id` of the selected table row.
    pub(crate) fn selected_index(&self) -> Option<usize> {
        self.sessions
            .view
            .state
            .selected()
            .filter(|i| *i < self.mux.sessions_by_id.len())
    }

    pub(crate) fn refresh_table(&mut self) {
        self.refresh_table_at(SystemTime::now());
    }

    /// Rebuild table rows, keeping the selection in range.
    pub(crate) fn refresh_table_at(&mut self, now: SystemTime) {
        let rows: Vec<_> = self
            .mux
            .sessions_by_id
            .iter()
            .enumerate()
            .map(|(i, s)| s.row(i + 1, now))
            .collect();
        let selected = self.sessions.view.state.selected();
        let last = rows.len().checked_sub(1);
        // Swap only the model so scroll offset and selection survive.
        self.sessions.model = TableDataState::new(rows).model;
        self.sessions
            .view
            .state
            .select(last.map(|l| selected.unwrap_or(0).min(l)));
    }

    /// Validate, spawn and focus a new session. On failure the reason goes
    /// to the status line, nothing is added, and `false` is returned.
    pub fn create_session(
        &mut self,
        name: &str,
        profile: &'static AgentProfile,
        dir: &Path,
    ) -> bool {
        let socket = self.socket_path().map(Path::to_path_buf);
        match self.mux.create_session(
            name,
            profile,
            dir,
            socket.as_deref(),
            self.bg_tx.clone(),
        ) {
            Ok(id) => {
                self.status_line.clear();
                self.refresh_table();
                self.sessions
                    .view
                    .state
                    .select(self.mux.sessions_by_id.len().checked_sub(1));
                self.focus_session(id);
                true
            }
            Err(e) => {
                self.status_line.set_message(e);
                false
            }
        }
    }

    fn mode_for(&self, id: SessionId) -> AgentMode {
        if self.mux.session(id).is_some_and(Session::is_exited) {
            AgentMode::Normal
        } else {
            AgentMode::Insert
        }
    }

    pub(crate) fn focus_session(&mut self, id: SessionId) {
        self.mux.focus_session(id);
        self.view = View::Agent;
        self.agent_mode = self.mode_for(id);
    }

    /// Focus the `n`th session, 1-based. No-op for 0 or out of range.
    pub(crate) fn focus_nth(&mut self, n: usize) {
        if self.mux.focus_nth(n) {
            self.view = View::Agent;
            self.agent_mode = self
                .mux
                .focused
                .map_or(AgentMode::Insert, |id| self.mode_for(id));
        }
    }

    /// Focus the previous or next session in list order, wrapping.
    pub(crate) fn focus_sibling(&mut self, next: bool) {
        let n = self.mux.sessions_by_id.len();
        if n == 0 {
            return;
        }
        let keep_normal =
            self.view == View::Agent && self.agent_mode == AgentMode::Normal;
        let cur = match self.view {
            View::Agent => self.mux.focused.and_then(|id| {
                self.mux.sessions_by_id.iter().position(|s| s.id == id)
            }),
            View::Sessions => self.selected_index(),
        }
        .unwrap_or(0);
        let i = if next {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        };
        let Some(id) = self.mux.sessions_by_id.get(i).map(|s| s.id) else {
            return;
        };
        self.focus_session(id);
        if keep_normal {
            self.agent_mode = AgentMode::Normal;
        }
    }

    /// Return from Agent view to Sessions, keeping the focused session selected.
    pub(crate) fn leave_agent(&mut self) {
        let focused = self.mux.focused;
        self.view = View::Sessions;
        self.agent_mode = AgentMode::Insert;
        self.refresh_table();
        if let Some(pos) = focused.and_then(|id| {
            self.mux.sessions_by_id.iter().position(|s| s.id == id)
        }) {
            self.sessions.view.state.select(Some(pos));
        }
    }

    /// Kill the child by dropping its PTY. The row stays as `Exited` with
    /// the sentinel code `KILLED_CODE` until deleted or restarted.
    pub(crate) fn kill_session(&mut self, id: SessionId) {
        self.mux.kill_session(id);
        self.refresh_table();
    }

    /// Kill if still live and remove the session record.
    pub(crate) fn delete_session(&mut self, id: SessionId) {
        self.mux.kill_session(id);
        self.mux.forget_session(id);
        self.refresh_table();
        if self.view == View::Agent && self.mux.focused.is_none() {
            self.leave_agent();
        }
    }

    /// Respawn an exited session in its directory, resuming when the
    /// profile supports it. Keeps the id and resets status tracking.
    pub fn restart_session(&mut self, id: SessionId) {
        let socket = self.socket_path().map(Path::to_path_buf);
        let res =
            self.mux
                .restart_session(id, socket.as_deref(), self.bg_tx.clone());
        self.refresh_table();
        match res {
            Ok(()) => self.focus_session(id),
            Err(e) => self.status_line.set_message(e),
        }
    }

    /// Write bytes to a session's PTY. Returns `false` (writing nothing)
    /// when the session is missing, has no PTY, or has exited.
    pub fn send_to_session(&mut self, id: SessionId, bytes: &[u8]) -> bool {
        self.mux.send(id, bytes)
    }

    fn agent_visible(&self, id: SessionId) -> bool {
        self.view == View::Agent && self.mux.focused == Some(id)
    }

    pub(crate) fn on_output(&mut self, id: SessionId) {
        if self.mux.on_output(id, self.agent_visible(id)) {
            self.ring_bell();
        }
    }

    pub(crate) fn on_hook(&mut self, id: SessionId, status: Status) {
        if self.mux.on_hook(id, status, self.agent_visible(id)) {
            self.ring_bell();
        }
    }

    /// Idle detection and exit polling. Leaves Agent when the focused child
    /// exits this tick; already-exited sessions stay inspectable.
    pub(crate) fn on_tick(&mut self) {
        let leave_if_exits = matches!(
            (self.view, self.mux.focused),
            (View::Agent, Some(id))
                if self.mux.session(id).is_some_and(|s| !s.is_exited())
        );
        let visible = (self.view == View::Agent)
            .then_some(())
            .and(self.mux.focused);
        if self.mux.on_tick(visible) {
            self.ring_bell();
        }
        if leave_if_exits {
            self.leave_agent_if_exited();
        }
    }

    fn leave_agent_if_exited(&mut self) {
        let Some(id) = self.mux.focused else {
            return;
        };
        let Some(s) = self.mux.session(id) else {
            return;
        };
        let Status::Exited { code, .. } = s.status.status() else {
            return;
        };
        let msg = format!("{} exited ({code})", s.name);
        self.leave_agent();
        self.status_line.set_message(msg);
    }

    fn ring_bell(&mut self) {
        self.bells += 1;
        // Tests count bells instead of writing to the real terminal.
        if !cfg!(test) {
            let mut out = stdout();
            let _ = out.write_all(b"\x07");
            let _ = out.flush();
        }
    }
}
