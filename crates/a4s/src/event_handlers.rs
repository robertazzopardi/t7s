use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, MouseEvent, MouseEventKind,
};
use k9tui::{
    event::is_ctrl_c,
    keymap::plain,
    theme,
    widgets::{
        modal::{ConfirmDialog, DialogAction},
        navigation::TableNavigationHandler,
    },
};

use crate::{
    app::{App, View},
    chords::{self, AppAction, DigitPolicy, Route},
    defaults::QUIT,
    keys::{encode, encode_paste},
    new_session::NewSessionModal,
    pty::{Pty, SessionId},
    status::Status,
};

/// What a pending confirm dialog will act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Kill(SessionId),
    Forget(SessionId),
    Quit,
}

impl App {
    pub fn on_key_event(&mut self, key: KeyEvent) {
        if self.confirm_dialog.is_some() {
            self.on_key_confirm(key);
        } else if self.new_modal.is_some() {
            self.on_key_new_modal(key);
        } else {
            match self.view {
                View::Sessions => self.on_key_sessions(key),
                View::Agent => self.on_key_agent(key),
            }
        }
    }

    /// Bracketed paste from the terminal, forwarded to the focused agent.
    pub fn on_paste(&mut self, text: &str) {
        if self.view != View::Agent
            || self.new_modal.is_some()
            || self.confirm_dialog.is_some()
        {
            return;
        }
        self.send_focused(|p| {
            encode_paste(text, p.screen().screen().bracketed_paste())
        });
    }

    /// Wheel scrolls the focused agent's scrollback by 3 lines.
    #[allow(clippy::wildcard_enum_match_arm)]
    pub fn on_mouse(&mut self, m: MouseEvent) {
        if self.view != View::Agent {
            return;
        }
        match m.kind {
            MouseEventKind::ScrollUp => {
                self.scroll_focused(|n| n.saturating_add(3));
            }
            MouseEventKind::ScrollDown => {
                self.scroll_focused(|n| n.saturating_sub(3));
            }
            _ => {}
        }
    }

    fn scroll_focused(&mut self, f: impl FnOnce(usize) -> usize) {
        let Some(id) = self.mux.focused else {
            return;
        };
        if let Some(p) = self.session_mut(id).and_then(|s| s.pty.as_ref()) {
            let mut parser = p.screen();
            let now = parser.screen().scrollback();
            parser.screen_mut().set_scrollback(f(now));
        }
    }

    /// Encode with the focused PTY's modes and write it; any input snaps
    /// the view back to the live screen.
    fn send_focused(&mut self, encode_with: impl FnOnce(&Pty) -> Vec<u8>) {
        let Some(id) = self.mux.focused else {
            return;
        };
        self.scroll_focused(|_| 0);
        let bytes = self
            .session_mut(id)
            .and_then(|s| s.pty.as_ref())
            .map(encode_with);
        if let Some(bytes) = bytes {
            self.send_to_session(id, &bytes);
        }
    }

    fn on_key_agent(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Press {
            self.scroll_focused(|_| 0);
            // Agent is typing=true, so `[`/`]` are defined on the sessions map.
            match self.config.keymap.action("sessions", plain(key)) {
                "prev-sibling" => {
                    self.focus_sibling(false);
                    return;
                }
                "next-sibling" => {
                    self.focus_sibling(true);
                    return;
                }
                _ => {}
            }
        }
        let exited = self
            .mux
            .focused
            .and_then(|id| self.session_mut(id))
            .is_none_or(|s| s.is_exited());
        match chords::route(key, exited, self.keys_enhanced) {
            Route::Agent(k) => self.send_focused(|p| {
                encode(
                    k,
                    p.kitty_keys(),
                    p.screen().screen().application_cursor(),
                )
            }),
            Route::App(action) => self.run_action(action),
            Route::Ignore => {}
        }
    }

    fn run_action(&mut self, action: AppAction) {
        match action {
            AppAction::Quit => self.request_quit(),
            AppAction::Focus(n) => self.focus_nth(n),
            AppAction::Sessions => {
                self.view = View::Sessions;
                self.refresh_table();
            }
        }
    }

    fn open_new_modal(&mut self) {
        self.new_modal =
            Some(NewSessionModal::new(&self.launch_dir.display().to_string()));
    }

    /// Quit, asking first when agents are still busy.
    fn request_quit(&mut self) {
        let busy = self
            .mux
            .sessions_by_id
            .iter()
            .filter(|s| {
                matches!(s.status.status(), Status::Working | Status::Blocked)
            })
            .count();
        if busy == 0 {
            self.quit();
            return;
        }
        self.pending = Some(Pending::Quit);
        self.confirm_dialog = Some(ConfirmDialog::new(
            " Quit ",
            format!("{busy} agents are still running. Quit and stop them?"),
            theme::modal_danger_border(),
            1,
        ));
    }

    fn on_key_sessions(&mut self, key: KeyEvent) {
        if is_ctrl_c(key) || (key.code, key.modifiers) == QUIT {
            self.request_quit();
            return;
        }
        // Plain or Ctrl, as the top bar advertises `Ctrl+N`.
        if let Some(n) = chords::digit_focus(key, DigitPolicy::Sessions) {
            self.focus_nth(n);
            return;
        }
        if plain(key) == KeyCode::Esc
            && TableNavigationHandler::clear_column_selection(
                &mut self.sessions.view,
            )
        {
            return;
        }
        let screen = "sessions";
        let selected = self.selected_session().map(|(id, ..)| id);
        match self.config.keymap.action(screen, plain(key)) {
            "quit" => self.request_quit(),
            "fullscreen" => self.fullscreen = !self.fullscreen,
            "new" => self.open_new_modal(),
            "open" => {
                if let Some(id) = selected {
                    self.focus_session(id);
                }
            }
            "kill" => self.prompt_kill(),
            "forget" => self.prompt_forget(),
            "restart" => {
                if let Some(id) = selected {
                    self.restart_session(id);
                }
            }
            "prev-sibling" => self.focus_sibling(false),
            "next-sibling" => self.focus_sibling(true),
            _ => {
                if let Some(nav) = self.config.keymap.nav(screen, plain(key)) {
                    TableNavigationHandler::navigate_table(
                        &self.sessions.model,
                        &mut self.sessions.view,
                        nav,
                    );
                }
            }
        }
    }

    fn selected_session(&self) -> Option<(SessionId, String, bool)> {
        let s = self.mux.sessions_by_id.get(self.selected_index()?)?;
        Some((s.id, s.name.clone(), s.is_exited()))
    }

    fn prompt_kill(&mut self) {
        let Some(i) = self.selected_index() else {
            return;
        };
        let Some(s) = self.mux.sessions_by_id.get(i) else {
            return;
        };
        if s.is_exited() {
            self.status_line
                .set_message(format!("{} has already exited", s.name));
            return;
        }
        self.pending = Some(Pending::Kill(s.id));
        self.confirm_dialog = Some(ConfirmDialog::new(
            " Kill session ",
            format!(
                "Kill {} ({})?\nThe directory is not touched.",
                s.name, s.agent.name
            ),
            theme::modal_danger_border(),
            1, // default to No
        ));
    }

    fn prompt_forget(&mut self) {
        let Some((id, name, exited)) = self.selected_session() else {
            return;
        };
        if !exited {
            self.status_line
                .set_message(format!("Kill {name} before forgetting it"));
            return;
        }
        self.pending = Some(Pending::Forget(id));
        self.confirm_dialog = Some(ConfirmDialog::new(
            " Forget session ",
            format!("Forget session {name}?\nFiles are not touched."),
            theme::modal_danger_border(),
            1,
        ));
    }

    #[allow(clippy::wildcard_enum_match_arm)]
    fn on_key_confirm(&mut self, key: KeyEvent) {
        let Some(dialog) = self.confirm_dialog.as_mut() else {
            return;
        };
        match dialog.handle_key_events(key) {
            DialogAction::None => {}
            action => {
                self.confirm_dialog = None;
                let pending = self.pending.take();
                match (action, pending) {
                    (DialogAction::Submit, Some(Pending::Kill(id))) => {
                        self.kill_session(id);
                    }
                    (DialogAction::Submit, Some(Pending::Forget(id))) => {
                        self.forget_session(id);
                    }
                    (DialogAction::Submit, Some(Pending::Quit)) => self.quit(),
                    _ => {}
                }
            }
        }
    }

    fn on_key_new_modal(&mut self, key: KeyEvent) {
        let Some(modal) = self.new_modal.as_mut() else {
            return;
        };
        match modal.handle_key_events(key) {
            DialogAction::None => {}
            DialogAction::Cancel => self.new_modal = None,
            DialogAction::Submit => {
                let (name, agent, dir) = modal.submission();
                let Some(agent) = agent else {
                    return;
                };
                // The form stays open on failure so the input can be fixed.
                if self.create_session(&name, agent, &dir) {
                    self.new_modal = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {

    #![allow(clippy::indexing_slicing)]

    use core::{fmt::Write as _, time::Duration};
    use std::{
        env::temp_dir,
        path::{Path, PathBuf},
        thread::sleep,
        time::{Instant, SystemTime},
    };

    use crossterm::event::{KeyCode, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend, buffer::Cell};

    use super::*;
    use crate::{
        agent::AgentProfile,
        app::BackgroundEvent,
        defaults::{IDLE_AFTER, KILLED_CODE},
        session::Session,
        status::{Status, StatusTracker},
    };

    // Test profiles avoid mutating SHELL (tests run in parallel).
    static SH: AgentProfile = AgentProfile {
        name: "test-sh",
        command: &["/bin/sh"],
        resume: None,
        blocked: &["Proceed?"],
        working: &[],
    };
    static EXIT3: AgentProfile = AgentProfile {
        name: "test-exit3",
        command: &["/bin/sh", "-c", "exit 3"],
        resume: None,
        blocked: &[],
        working: &[],
    };
    static NO_SUCH: AgentProfile = AgentProfile {
        name: "test-missing",
        command: &["a4s-no-such-cmd"],
        resume: None,
        blocked: &[],
        working: &[],
    };

    fn press(app: &mut App, code: KeyCode) {
        app.on_key_event(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn tmp() -> PathBuf {
        temp_dir()
    }

    fn wait_exited(app: &mut App, id: SessionId) {
        for _ in 0..100 {
            app.on_tick();
            if app.session_mut(id).is_some_and(|s| s.is_exited()) {
                return;
            }
            sleep(Duration::from_millis(50));
        }
        panic!("session did not exit");
    }

    #[test]
    fn q_quits_sessions_view() {
        let mut app = App::new();
        app.running = true;
        press(&mut app, KeyCode::Char('q'));
        assert!(!app.running);
    }

    #[test]
    fn create_with_missing_binary_shows_error_and_adds_nothing() {
        let mut app = App::new();
        assert!(!app.create_session("x", &NO_SUCH, &tmp()));
        assert_eq!(app.mux.sessions_by_id.len(), 0);
        assert_eq!(app.view, View::Sessions);
        assert_eq!(
            app.status_line.message(),
            "failed to start test-missing: `a4s-no-such-cmd` not found on PATH"
        );
    }

    #[test]
    fn new_modal_opens_and_cancels() {
        let mut app = App::new();
        press(&mut app, KeyCode::Char('c'));
        assert!(app.new_modal.is_some());
        press(&mut app, KeyCode::Esc);
        assert!(app.new_modal.is_none());
    }

    #[test]
    fn bracket_keys_cycle_sessions() {
        let mut app = App::new();
        let created = SystemTime::UNIX_EPOCH;
        for (i, name) in ["one", "two", "three"].into_iter().enumerate() {
            app.mux.sessions_by_id.push(Session {
                id: i as u64 + 1,
                name: name.into(),
                agent: &SH,
                dir: tmp(),
                pty: None,
                status: StatusTracker::new(Instant::now()),
                created,
                repo: None,
            });
        }
        app.refresh_table();
        app.sessions.view.state.select(Some(0));
        app.view = View::Sessions;
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.mux.focused, Some(2));
        assert_eq!(app.view, View::Agent);
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.mux.focused, Some(3));
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.mux.focused, Some(1));
        press(&mut app, KeyCode::Char('['));
        assert_eq!(app.mux.focused, Some(3));
    }

    #[test]
    fn sessions_table_renders() {
        let created = SystemTime::UNIX_EPOCH;
        let now = created + Duration::from_secs(125);
        let mut app = App::new();
        app.build_info = String::new();
        for (i, (name, dir)) in
            [("alpha", "/work/alpha"), ("beta", "/work/beta")]
                .into_iter()
                .enumerate()
        {
            app.mux.sessions_by_id.push(Session {
                id: i as u64 + 1,
                name: name.into(),
                agent: &SH,
                dir: dir.into(),
                pty: None,
                status: StatusTracker::new(Instant::now()),
                created,
                repo: None,
            });
        }
        app.mux.sessions_by_id[1]
            .status
            .exited(2, created + Duration::from_secs(60));
        app.refresh_table_at(now);
        let mut terminal = Terminal::new(TestBackend::new(100, 14)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let cells = terminal.backend().buffer().content();
        let mut text = String::new();
        for row in cells.chunks(100) {
            let line: String = row.iter().map(Cell::symbol).collect();
            writeln!(text, "{}", line.trim_end()).unwrap();
        }
        insta::assert_snapshot!(text);
    }

    // PTY spawn needs `/bin/sh`; Windows smoke has none.
    #[cfg(unix)]
    mod posix_pty {
        use super::*;

        fn ctrl(app: &mut App, c: char) {
            app.on_key_event(KeyEvent::new(
                KeyCode::Char(c),
                KeyModifiers::CONTROL,
            ));
        }

        fn type_str(app: &mut App, text: &str) {
            for c in text.chars() {
                press(app, KeyCode::Char(c));
            }
        }

        fn wait_screen(app: &mut App, id: SessionId, needle: &str) {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let text = app
                    .session_mut(id)
                    .and_then(|s| {
                        s.pty.as_ref().map(|p| p.screen().screen().contents())
                    })
                    .unwrap_or_default();
                if text.contains(needle) {
                    return;
                }
                assert!(Instant::now() < deadline, "no {needle:?} in {text:?}");
                sleep(Duration::from_millis(10));
            }
        }

        #[test]
        fn create_adds_session_and_focuses_it() {
            let mut app = App::new();
            assert!(app.create_session("one", &SH, &tmp()));
            assert_eq!(app.mux.sessions_by_id.len(), 1);
            assert_eq!(app.sessions.model.items.len(), 1);
            assert_eq!(app.view, View::Agent);
            let id = app.mux.sessions_by_id[0].id;
            assert_eq!(app.mux.focused, Some(id));
            assert_eq!(app.mux.recent, vec![id]);
            assert!(app.mux.sessions_by_id[0].pty.is_some());
        }

        #[test]
        fn success_clears_earlier_error() {
            let mut app = App::new();
            assert!(!app.create_session("", &SH, &tmp()));
            assert_eq!(app.status_line.message(), "name must not be empty");
            assert!(app.create_session("ok", &SH, &tmp()));
            assert_eq!(app.status_line.message(), "");
        }

        #[test]
        fn duplicate_name_rejected() {
            let mut app = App::new();
            assert!(app.create_session("one", &SH, &tmp()));
            assert!(!app.create_session("one", &SH, &tmp()));
            assert_eq!(app.mux.sessions_by_id.len(), 1);
            assert!(app.status_line.message().contains("already in use"));
            assert!(!app.create_session("  ", &SH, &tmp()));
            assert!(!app.create_session("two", &SH, &tmp().join("a4s-nope")));
            assert_eq!(app.mux.sessions_by_id.len(), 1);
        }

        #[test]
        fn relative_dir_is_stored_absolute() {
            let mut app = App::new();
            assert!(app.create_session("one", &SH, Path::new(".")));
            assert!(app.mux.sessions_by_id[0].dir.is_absolute());
        }

        #[test]
        fn kill_requires_confirm() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            app.view = View::Sessions;
            press(&mut app, KeyCode::Char('K'));
            assert!(app.confirm_dialog.is_some());
            assert!(
                !app.mux.sessions_by_id[0].is_exited(),
                "not before confirm"
            );
            press(&mut app, KeyCode::Left); // select Yes
            press(&mut app, KeyCode::Enter);
            assert!(app.confirm_dialog.is_none());
            assert_eq!(
                app.mux.sessions_by_id[0].status.exit_code(),
                Some(KILLED_CODE)
            );
            assert!(app.mux.sessions_by_id[0].pty.is_none());
            assert!(app.sessions.model.items[0].state.starts_with('✗'));
        }

        #[test]
        fn kill_cancelled_keeps_session_running() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            app.view = View::Sessions;
            press(&mut app, KeyCode::Char('K'));
            press(&mut app, KeyCode::Enter); // default is No
            assert!(!app.mux.sessions_by_id[0].is_exited());
        }

        #[test]
        fn forget_only_when_exited() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            app.view = View::Sessions;
            press(&mut app, KeyCode::Char('F'));
            assert!(app.confirm_dialog.is_none());
            assert!(app.status_line.message().contains("Kill one"));
            let id = app.mux.sessions_by_id[0].id;
            app.kill_session(id);
            press(&mut app, KeyCode::Char('F'));
            assert!(app.confirm_dialog.is_some());
            press(&mut app, KeyCode::Left);
            press(&mut app, KeyCode::Enter);
            assert_eq!(app.mux.sessions_by_id.len(), 0);
            assert_eq!(app.sessions.model.items.len(), 0);
            assert_eq!(app.mux.recent.len(), 0);
        }

        #[test]
        fn restart_only_when_exited_and_resets_status() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            let id = app.mux.sessions_by_id[0].id;
            app.restart_session(id);
            assert!(app.status_line.message().contains("exited"));
            app.kill_session(id);
            app.restart_session(id);
            let s = &app.mux.sessions_by_id[0];
            assert!(s.pty.is_some());
            assert_eq!(s.status.status(), Status::Idle);
            assert_eq!(s.id, id);
        }

        #[test]
        fn keys_to_exited_session_are_dropped() {
            let mut app = App::new();
            assert!(app.create_session("one", &EXIT3, &tmp()));
            let id = app.mux.sessions_by_id[0].id;
            wait_exited(&mut app, id);
            assert_eq!(app.mux.sessions_by_id[0].status.exit_code(), Some(3));
            assert!(
                app.mux.sessions_by_id[0].pty.is_some(),
                "last screen kept"
            );
            assert!(!app.send_to_session(id, b"hello\n"));
            app.kill_session(id);
            assert!(!app.send_to_session(id, b"hello\n"), "no pty");
            assert!(!app.send_to_session(9999, b"x"), "unknown id");
        }

        #[test]
        fn agent_view_leaves_when_pty_exits() {
            let mut app = App::new();
            assert!(app.create_session("gone", &EXIT3, &tmp()));
            assert_eq!(app.view, View::Agent);
            let id = app.mux.sessions_by_id[0].id;
            wait_exited(&mut app, id);
            assert_eq!(app.view, View::Sessions, "auto-leave on PTY exit");
            assert_eq!(
                app.mux.sessions_by_id.len(),
                1,
                "row stays restartable"
            );
            assert!(app.mux.sessions_by_id[0].is_exited());
            assert_eq!(app.status_line.message(), "gone exited (3)");
        }

        #[test]
        fn reopening_exited_session_stays_in_agent() {
            let mut app = App::new();
            assert!(app.create_session("gone", &EXIT3, &tmp()));
            let id = app.mux.sessions_by_id[0].id;
            wait_exited(&mut app, id);
            app.focus_session(id);
            assert_eq!(app.view, View::Agent);
            app.on_tick();
            assert_eq!(
                app.view,
                View::Agent,
                "already-exited stays inspectable"
            );
        }

        #[test]
        fn bell_only_for_background_session_turning_blocked() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            let id = app.mux.sessions_by_id[0].id;
            app.on_hook(id, Status::Blocked);
            assert_eq!(app.bells, 0, "focused session is on screen");
            app.on_hook(id, Status::Working);
            app.view = View::Sessions;
            app.on_hook(id, Status::Blocked);
            assert_eq!(app.bells, 1);
            app.on_hook(id, Status::Blocked);
            assert_eq!(app.bells, 1, "only on the transition");
        }

        #[test]
        fn output_event_runs_observe() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            let id = app.mux.sessions_by_id[0].id;
            app.view = View::Sessions;
            app.session_mut(id)
                .unwrap()
                .pty
                .as_mut()
                .unwrap()
                .write(b"echo Proceed?\n")
                .unwrap();
            for _ in 0..100 {
                app.on_output(id);
                if app.mux.sessions_by_id[0].status.status() == Status::Blocked
                {
                    break;
                }
                sleep(Duration::from_millis(50));
            }
            assert_eq!(
                app.mux.sessions_by_id[0].status.status(),
                Status::Blocked
            );
            assert!(app.bells >= 1);
        }

        #[test]
        fn typed_keys_reach_focused_agent() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            let id = app.mux.sessions_by_id[0].id;
            type_str(&mut app, "echo $((20+22))");
            press(&mut app, KeyCode::Enter);
            // Prompt shape varies (`\n42` vs `\n$ 42`); the result is enough.
            wait_screen(&mut app, id, "42");
        }

        #[test]
        fn ctrl_c_reaches_agent_not_quit() {
            let mut app = App::new();
            app.running = true;
            app.create_session("one", &SH, &tmp());
            ctrl(&mut app, 'c');
            assert!(app.running);
            assert_eq!(app.view, View::Agent);
            assert!(app.confirm_dialog.is_none());
        }

        #[test]
        fn ctrl_number_switches_focus() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            app.create_session("two", &SH, &tmp());
            let (a, b) =
                (app.mux.sessions_by_id[0].id, app.mux.sessions_by_id[1].id);
            assert_eq!(app.mux.focused, Some(b));
            ctrl(&mut app, '1');
            assert_eq!(app.mux.focused, Some(a));
            assert_eq!(app.mux.recent, vec![a, b]);
            ctrl(&mut app, '9'); // no such session
            assert_eq!(app.mux.focused, Some(a));
        }

        #[test]
        fn back_chord_leaves_agent_view_and_digit_reenters() {
            let mut app = App::new();
            assert!(app.create_session("one", &SH, &tmp()));
            let id = app.mux.sessions_by_id[0].id;
            // Windows runners can spawn a shell that exits before the first key.
            wait_screen(&mut app, id, "$");
            assert!(
                !app.mux.sessions_by_id[0].is_exited(),
                "shell must still be alive for Esc passthrough"
            );
            press(&mut app, KeyCode::Esc);
            assert_eq!(app.view, View::Agent, "Esc goes to a running agent");
            ctrl(&mut app, ']');
            assert_eq!(app.view, View::Sessions);
            press(&mut app, KeyCode::Char('1'));
            assert_eq!(app.view, View::Agent);
            app.view = View::Sessions;
            ctrl(&mut app, '1');
            assert_eq!(app.view, View::Agent, "Ctrl+N works in sessions view");
        }

        #[test]
        fn paste_is_forwarded() {
            let mut app = App::new();
            app.create_session("one", &SH, &tmp());
            let id = app.mux.sessions_by_id[0].id;
            app.on_paste("echo $((20+24))\n");
            wait_screen(&mut app, id, "44");
        }

        #[test]
        fn quit_with_working_agent_asks_first() {
            let mut app = App::new();
            app.running = true;
            app.create_session("one", &SH, &tmp());
            ctrl(&mut app, 'q');
            assert!(!app.running, "idle agents quit without asking");
            // quit() marked "one" killed, so the busy check needs a fresh session.
            app.running = true;
            app.create_session("two", &SH, &tmp());
            let id = app.mux.sessions_by_id.last().unwrap().id;
            app.on_hook(id, Status::Working);
            ctrl(&mut app, 'q');
            assert!(app.running);
            assert!(app.confirm_dialog.is_some());
            press(&mut app, KeyCode::Enter); // default No
            assert!(app.running);
            ctrl(&mut app, 'q');
            press(&mut app, KeyCode::Left);
            press(&mut app, KeyCode::Enter);
            assert!(!app.running);
        }

        #[test]
        fn output_is_processed_before_tick_in_one_drain() {
            static WORKER: AgentProfile = AgentProfile {
                name: "test-worker",
                command: &["/bin/sh"],
                resume: None,
                blocked: &[],
                working: &["WORK"],
            };
            let mut app = App::new();
            app.create_session("one", &WORKER, &tmp());
            let id = app.mux.sessions_by_id[0].id;
            let old = Instant::now().checked_sub(IDLE_AFTER * 2).unwrap();
            let mut tracker = StatusTracker::new(old);
            tracker.observe("WORK", &WORKER, old);
            assert_eq!(tracker.status(), Status::Working);
            app.mux.sessions_by_id[0].status = tracker;
            app.bg_tx.send(BackgroundEvent::Tick).unwrap();
            app.bg_tx.send(BackgroundEvent::Output(id)).unwrap();
            app.drain_background_events();
            assert_eq!(
                app.mux.sessions_by_id[0].status.status(),
                Status::Working
            );
        }
    }
}
