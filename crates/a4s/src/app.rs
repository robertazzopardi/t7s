use core::time::Duration;
use std::{
    env,
    io::stdout,
    panic::{set_hook, take_hook},
    path::{Path, PathBuf},
    thread,
    time::SystemTime,
};

use crossterm::{
    event::{
        DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind,
        KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags, read,
    },
    execute,
    terminal::supports_keyboard_enhancement,
};
use k9tui::{
    TuiApp,
    config::{AppSpec, Config, defaults},
    error::{Result, err},
    event::poll_input,
    widgets::{
        modal::ConfirmDialog, status_line::StatusLine, table::TableDataState,
    },
};
use ratatui::DefaultTerminal;
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::interval,
};

#[cfg(unix)]
use crate::hooks::HookSocket;
pub use crate::mux::BackgroundEvent;
use crate::{
    event_handlers::Pending, keymap::SPEC, manifest, mux::SessionMux,
    new_session::NewSessionModal, session::SessionRow,
};

pub const APP_NAME: &str = r"           _____
_____     /  |  |  ______
\__  \   /   |  |_/  ___/
 / __ \_/    ^   /\___ \
(____  /\____   |/____  >
     \/      |__|     \/
";

pub const PKG_NAME: &str = env!("CARGO_PKG_NAME");
pub const PKG_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Sessions,
    Agent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentMode {
    #[default]
    Insert,
    Normal,
}

pub struct App {
    pub(crate) running: bool,
    pub(crate) config: Config,
    pub(crate) view: View,
    pub(crate) agent_mode: AgentMode,
    pub(crate) sessions: TableDataState<SessionRow>,
    pub(crate) status_line: StatusLine,
    pub(crate) confirm_dialog: Option<ConfirmDialog>,
    pub(crate) build_info: String,
    pub(crate) mux: SessionMux,
    pub(crate) new_modal: Option<NewSessionModal>,
    pub(crate) pending: Option<Pending>,
    /// Default directory for new sessions.
    pub(crate) launch_dir: PathBuf,
    /// BELs sent for newly blocked background sessions.
    pub(crate) bells: u32,
    pub(crate) bg_tx: UnboundedSender<BackgroundEvent>,
    pub(crate) bg_rx: UnboundedReceiver<BackgroundEvent>,
    /// Keeps the hook socket alive (and removes it on drop).
    #[cfg(unix)]
    pub(crate) hook_socket: Option<HookSocket>,
    /// Hide the top bar so main content uses the full height.
    pub(crate) fullscreen: bool,
}

impl App {
    #[must_use]
    pub fn new() -> Self {
        let (bg_tx, bg_rx) = unbounded_channel();
        Self {
            running: false,
            config: defaults(&SPEC),
            view: View::default(),
            agent_mode: AgentMode::default(),
            sessions: TableDataState::new(Vec::new()),
            status_line: StatusLine::new(),
            confirm_dialog: None,
            build_info: format!("Name: {PKG_NAME}\nVersion: {PKG_VERSION}"),
            mux: SessionMux::new(),
            new_modal: None,
            pending: None,
            launch_dir: env::current_dir().unwrap_or_default(),
            bells: 0,
            bg_tx,
            bg_rx,
            #[cfg(unix)]
            hook_socket: None,
            fullscreen: false,
        }
    }

    /// Path of the hook socket, to pass to agents as `A4S_SOCKET`.
    #[must_use]
    pub fn socket_path(&self) -> Option<&Path> {
        #[cfg(unix)]
        {
            self.hook_socket.as_ref().map(HookSocket::path)
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    pub(crate) fn quit(&mut self) {
        // Live PTYs drop after this, so record them as killed before saving.
        self.mux.mark_all_killed(SystemTime::now());
        self.persist();
        self.running = false;
    }

    /// Save every session's manifest entry; errors go to the status line.
    pub(crate) fn persist(&mut self) {
        self.mux.persist();
        if let Some(e) = &self.mux.save_error {
            self.status_line.set_message(e.clone());
        }
    }

    fn report_load(&mut self, mut notes: Vec<String>, unknown: &[String]) {
        if !unknown.is_empty() {
            notes.push(format!(
                "unknown agent for: {} (kept in manifest)",
                unknown.join(", ")
            ));
        }
        if !notes.is_empty() {
            self.status_line.set_message(notes.join("; "));
        }
    }

    pub(crate) fn load_sessions(&mut self, home: &Path) {
        let (warnings, unknown) = self.mux.load(home);
        self.report_load(warnings, &unknown);
        self.refresh_table();
    }

    /// Run the application's main loop.
    ///
    /// # Errors
    /// If drawing or reading terminal events fails, or the final save of
    /// the sessions failed (printed once the terminal is restored).
    pub fn run(&mut self, mut terminal: DefaultTerminal) -> Result<()> {
        self.running = true;

        while self.running {
            self.drain_background_events();
            terminal.draw(|frame| self.render(frame))?;
            self.poll_terminal_event()?;
        }
        self.mux.save_error.take().map_or(Ok(()), |e| Err(err(e)))
    }

    pub(crate) fn drain_background_events(&mut self) {
        let mut changed = false;
        let mut output = Vec::new();
        let mut tick = false;
        while let Ok(event) = self.bg_rx.try_recv() {
            changed = true;
            match event {
                BackgroundEvent::Hook { id, status } => {
                    self.on_hook(id, status);
                }
                BackgroundEvent::Output(id) => {
                    if !output.contains(&id) {
                        output.push(id);
                    }
                }
                BackgroundEvent::Tick => tick = true,
            }
        }
        // Once per session per drain, not once per output chunk.
        for id in output {
            self.on_output(id);
        }
        // Outputs first so the tick sees fresh `last_output`.
        if tick {
            self.on_tick();
        }
        // The table is only drawn in the sessions view; entering it refreshes.
        if changed && self.view == View::Sessions {
            self.refresh_table();
        }
    }

    fn poll_terminal_event(&mut self) -> Result<()> {
        let bg_rx = &self.bg_rx;
        if !poll_input(Duration::from_millis(100), || !bg_rx.is_empty())? {
            return Ok(());
        }
        match read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                self.on_key_event(key);
            }
            Event::Mouse(m) => self.on_mouse(m),
            Event::Paste(text) => self.on_paste(&text),
            // Resizes are picked up by the next frame.
            Event::Key(_)
            | Event::FocusGained
            | Event::FocusLost
            | Event::Resize(_, _) => {}
        }
        Ok(())
    }
}

impl TuiApp for App {
    const SPEC: AppSpec = SPEC;
    type Args = ();

    fn build(config: Config, (): ()) -> Result<Self> {
        let mut app = Self::new();
        app.config = config;
        let home = manifest::state_home();
        app.load_sessions(&home);
        app.mux.state_home = Some(home);
        Ok(app)
    }

    fn start(&mut self, terminal: DefaultTerminal) -> Result<()> {
        #[cfg(unix)]
        {
            // Hooks are best effort: run without them if binding fails.
            self.hook_socket = HookSocket::bind(self.bg_tx.clone()).ok();
        }
        let tx = self.bg_tx.clone();
        tokio::spawn(async move {
            let mut every = interval(Duration::from_secs(1));
            while tx.send(BackgroundEvent::Tick).is_ok() {
                every.tick().await;
            }
        });
        let _guard = InputModes::enter();
        self.run(terminal)
    }
}

/// Keyboard enhancement (for child PTYs like `Shift+Enter`) and mouse capture,
/// undone on drop and on panic.
struct InputModes {
    enhanced: bool,
}

impl InputModes {
    fn enter() -> Self {
        let enhanced = supports_keyboard_enhancement().unwrap_or(false);
        if enhanced {
            let _ = execute!(
                stdout(),
                PushKeyboardEnhancementFlags(
                    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                )
            );
        }
        let _ = execute!(stdout(), EnableMouseCapture);
        let main = thread::current().id();
        let prev_hook = take_hook();
        set_hook(Box::new(move |info| {
            // Pty reader threads catch their own parser panics; restoring the
            // terminal there would wreck a TUI that keeps running.
            if thread::current().id() != main {
                return;
            }
            restore(enhanced);
            prev_hook(info);
        }));
        Self { enhanced }
    }
}

impl Drop for InputModes {
    fn drop(&mut self) {
        restore(self.enhanced);
    }
}

fn restore(enhanced: bool) {
    let _ = execute!(stdout(), DisableMouseCapture);
    if enhanced {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, process::Command, slice};

    use super::*;
    use crate::{
        agent::{AgentProfile, profile},
        defaults::KILLED_CODE,
        manifest::Entry,
    };

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn restored_session_keeps_created_and_ended() {
        let home = tempfile::tempdir().unwrap();
        let saved = Entry {
            name: "a".into(),
            agent: "claude".into(),
            dir: "/".into(),
            repo: None,
            created: Some(at(1_000_000)),
            ended: Some(at(1_000_500)),
            exit_code: Some(127),
        };
        manifest::save(slice::from_ref(&saved), home.path()).unwrap();

        let mut app = App::new();
        app.load_sessions(home.path());
        let s = app.mux.sessions_by_id.first().unwrap();
        assert_eq!(s.created, at(1_000_000));
        assert_eq!(s.status.ended(), Some(at(1_000_500)));
        assert_eq!(s.status.exit_code(), Some(127));

        app.mux.state_home = Some(home.path().into());
        app.persist();
        assert_eq!(manifest::load(home.path()).entries, vec![saved]);
    }

    #[test]
    fn persist_then_load_keeps_sessions_and_orphans() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let entry = |name: &str, agent: &str| Entry {
            name: name.into(),
            agent: agent.into(),
            dir: dir.path().into(),
            repo: None,
            created: Some(at(1_000_000)),
            ended: Some(at(1_000_500)),
            exit_code: Some(0),
        };
        let saved = [entry("a", "claude"), entry("b", "nope")];
        manifest::save(&saved, home.path()).unwrap();

        let mut app = App::new();
        app.load_sessions(home.path());
        assert_eq!(app.mux.sessions_by_id.len(), 1);
        assert!(
            app.mux
                .sessions_by_id
                .iter()
                .all(|s| s.is_exited() && s.pty.is_none())
        );
        assert_eq!(app.mux.orphans, vec![entry("b", "nope")]);

        app.mux.state_home = Some(home.path().into());
        app.persist();
        let mut got = manifest::load(home.path()).entries;
        got.sort_by(|x, y| x.name.cmp(&y.name));
        assert_eq!(got, saved);
    }

    // Needs a long-lived POSIX child; Windows smoke has no reliable `/bin/sh sleep`.
    #[cfg(unix)]
    #[test]
    fn quit_saves_live_session_as_killed() {
        static SLEEP: AgentProfile = AgentProfile {
            name: "test-sleep",
            command: &["/bin/sh", "-c", "sleep 30"],
            resume: None,
            blocked: &[],
            working: &[],
        };
        let home = tempfile::tempdir().unwrap();
        let mut app = App::new();
        app.mux.state_home = Some(home.path().into());
        assert!(app.create_session("live", &SLEEP, home.path()));
        app.quit();
        let entries = manifest::load(home.path()).entries;
        let [entry] = entries.as_slice() else {
            panic!("expected one saved entry, got {entries:?}");
        };
        assert!(entry.ended.is_some());
        assert_eq!(entry.exit_code, Some(KILLED_CODE));
    }

    #[test]
    fn new_session_cannot_reuse_orphan_name() {
        let mut app = App::new();
        app.mux.orphans.push(Entry {
            name: "ghost".into(),
            agent: "nope".into(),
            dir: "/".into(),
            repo: None,
            created: None,
            ended: None,
            exit_code: None,
        });
        let agent = profile("claude").unwrap();
        assert!(!app.create_session("ghost", agent, Path::new("/")));
        assert!(app.mux.sessions_by_id.is_empty());
    }

    #[test]
    fn bad_global_does_not_drop_repo_entries() {
        let (home, repo) =
            (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ok = Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(repo.path())
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let r = manifest::repo_root(repo.path()).unwrap();
        let entry = |name: &str| Entry {
            name: name.into(),
            agent: "claude".into(),
            dir: r.clone(),
            repo: Some(r.clone()),
            created: None,
            ended: None,
            exit_code: None,
        };
        manifest::save(&[entry("A")], home.path()).unwrap();
        let global = manifest::manifest_path(None, home.path());
        fs::write(&global, "bad = [").unwrap();

        let mut app = App::new();
        app.load_sessions(home.path());
        assert!(app.mux.sessions_by_id.is_empty());
        app.mux.state_home = Some(home.path().into());
        let (warnings, unknown) = app.mux.adopt_repo(&r);
        app.report_load(warnings, &unknown);
        let _ = app.mux.add_entries(vec![entry("B")]);
        app.persist();
        let mut names: Vec<_> = manifest::load(home.path())
            .entries
            .into_iter()
            .map(|e| e.name)
            .collect();
        names.sort();
        assert_eq!(names, ["A", "B"]);
    }

    #[test]
    fn create_rejects_name_claimed_by_adopted_repo_entry() {
        let (home, repo) =
            (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .arg(repo.path())
                .status()
                .unwrap()
                .success()
        );
        let r = manifest::repo_root(repo.path()).unwrap();
        manifest::save(
            &[Entry {
                name: "taken".into(),
                agent: "claude".into(),
                dir: r.clone(),
                repo: Some(r.clone()),
                created: None,
                ended: None,
                exit_code: None,
            }],
            home.path(),
        )
        .unwrap();

        let mut app = App::new();
        app.mux.state_home = Some(home.path().into());
        let agent = profile("claude").unwrap();
        assert!(
            !app.create_session("taken", agent, &r),
            "must not spawn a second session with an adopted name"
        );
        let [s] = app.mux.sessions_by_id.as_slice() else {
            panic!("expected one adopted session");
        };
        assert_eq!(s.name, "taken");
        assert!(s.pty.is_none());
    }
}
