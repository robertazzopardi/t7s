use core::mem::take;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use k9tui::{
    bg::spawn_keyed,
    error::Result,
    event::is_ctrl_c,
    keymap::{Nav, plain},
    pty::keys::{encode, encode_paste},
    theme,
    widgets::{
        modal::{ConfirmDialog, DialogAction},
        navigation::TableNavigationHandler,
    },
};
use ratatui::{Terminal, backend::Backend, style::Style};

use crate::{
    app::App,
    app_state::{AppState, ResourceKind},
    command::{Command, resolve, suggest},
};

impl App {
    pub fn on_key_event<B: Backend>(
        &mut self,
        key: KeyEvent,
        _terminal: &mut Terminal<B>,
    ) -> Result<()> {
        // The remove dialog reads its own keys.
        if is_ctrl_c(key) && self.confirm_dialog.is_none() {
            self.quit();
            return Ok(());
        }
        match &self.state {
            AppState::ConnectError(_) => {
                self.on_key_connect_error(key);
                Ok(())
            }
            AppState::Connecting => Ok(()),
            AppState::List => {
                self.on_key_list(key);
                Ok(())
            }
            AppState::Logs { .. } => {
                self.on_key_logs(key);
                Ok(())
            }
            AppState::Info(_) => {
                self.on_key_info(key);
                Ok(())
            }
            AppState::Describe { .. } => {
                self.on_key_describe(key);
                Ok(())
            }
            AppState::Processes { .. } => {
                self.on_key_processes(key);
                Ok(())
            }
            AppState::Exec { .. } => {
                self.on_key_exec(key);
                Ok(())
            }
        }
    }

    fn on_key_exec(&mut self, key: KeyEvent) {
        match self.config.keymap.action("exec", plain(key)) {
            "back" | "quit" => {
                self.close_exec();
                return;
            }
            "fullscreen" => {
                self.fullscreen = !self.fullscreen;
                return;
            }
            _ => {}
        }
        // Esc/back leave; never forward Esc to the shell.
        if plain(key) == KeyCode::Esc {
            self.close_exec();
            return;
        }
        let AppState::Exec { pty, .. } = &mut self.state else {
            return;
        };
        let bytes = encode(
            key,
            pty.kitty_keys(),
            pty.screen().screen().application_cursor(),
        );
        let _ = pty.write(&bytes);
    }

    pub(crate) fn handle_paste(&mut self, text: &str) {
        let AppState::Exec { pty, .. } = &mut self.state else {
            return;
        };
        let bracketed = pty.screen().screen().bracketed_paste();
        let _ = pty.write(&encode_paste(text, bracketed));
    }

    fn on_key_info(&mut self, key: KeyEvent) {
        if matches!(
            self.config.keymap.action("info", plain(key)),
            "health" | "quit" | "back"
        ) {
            self.state = AppState::List;
        }
    }

    fn on_key_processes(&mut self, key: KeyEvent) {
        if plain(key) == KeyCode::Esc
            && TableNavigationHandler::clear_column_selection(
                &mut self.processes.view,
            )
        {
            return;
        }
        match self.config.keymap.action("processes", plain(key)) {
            "quit" | "back" => self.close_processes(),
            "fullscreen" => self.fullscreen = !self.fullscreen,
            "output" => self.open_process_output(),
            "width" => self.toggle_column_width_mode(),
            _ => {
                if let Some(nav) =
                    self.config.keymap.nav("processes", plain(key))
                {
                    self.navigate_processes(nav);
                }
            }
        }
    }

    fn navigate_processes(&mut self, nav: Nav) {
        TableNavigationHandler::navigate_table(
            &self.processes.model,
            &mut self.processes.view,
            nav,
        );
    }

    #[allow(clippy::wildcard_enum_match_arm)]
    fn on_key_describe_search(&mut self, key: KeyEvent) {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                self.describe_filter.clear();
                self.describe_search_open = false;
            }
            (_, KeyCode::Enter) => self.describe_search_open = false,
            (_, KeyCode::Backspace) => {
                self.describe_filter.pop();
            }
            (_, KeyCode::Char(c)) => {
                self.describe_filter.push(c);
            }
            _ => {}
        }
        self.describe_scroll = 0;
    }

    fn on_key_describe(&mut self, key: KeyEvent) {
        if self.describe_search_open {
            self.on_key_describe_search(key);
            return;
        }
        let max_start = self
            .describe_view_len
            .saturating_sub(self.describe_viewport_height);
        match self.config.keymap.action("describe", plain(key)) {
            "quit" | "back" if !self.describe_filter.is_empty() => {
                self.describe_filter.clear();
                self.describe_scroll = 0;
            }
            "quit" | "back" => self.close_describe(),
            "fullscreen" => self.fullscreen = !self.fullscreen,
            "search" => self.describe_search_open = true,
            _ => match self.config.keymap.nav("describe", plain(key)) {
                Some(Nav::Up) => {
                    self.describe_scroll =
                        self.describe_scroll.saturating_sub(1);
                }
                Some(Nav::Down) => {
                    self.describe_scroll =
                        (self.describe_scroll + 1).min(max_start);
                }
                Some(Nav::PageUp) => {
                    self.describe_scroll =
                        self.describe_scroll.saturating_sub(10);
                }
                Some(Nav::PageDown) => {
                    self.describe_scroll =
                        (self.describe_scroll + 10).min(max_start);
                }
                Some(Nav::Top) => self.describe_scroll = 0,
                Some(Nav::Bottom) => self.describe_scroll = max_start,
                Some(
                    Nav::Left
                    | Nav::Right
                    | Nav::FirstColumn
                    | Nav::LastColumn
                    | Nav::ClearColumn,
                )
                | None => {}
            },
        }
    }

    fn on_key_connect_error(&mut self, key: KeyEvent) {
        match self.config.keymap.action("connect-error", plain(key)) {
            "retry" => self.connect(),
            "quit" => self.quit(),
            _ => {}
        }
    }

    #[allow(clippy::wildcard_enum_match_arm)]
    fn on_key_logs(&mut self, key: KeyEvent) {
        if self.log_search_open {
            match key.code {
                KeyCode::Esc => {
                    self.log_filter.clear();
                    self.log_search_open = false;
                }
                KeyCode::Enter => self.log_search_open = false,
                KeyCode::Backspace => {
                    self.log_filter.pop();
                }
                KeyCode::Char(c) => self.log_filter.push(c),
                _ => {}
            }
            self.log_scroll = 0;
            self.log_follow = false;
            return;
        }

        let max_start =
            self.log_view_len.saturating_sub(self.log_viewport_height);
        let keymap = &self.config.keymap;
        let action = keymap.action("logs", plain(key));
        let nav = keymap.nav("logs", plain(key));
        match (key.modifiers, key.code, nav) {
            (KeyModifiers::CONTROL, KeyCode::Char('u'), _)
            | (_, _, Some(Nav::PageUp)) => {
                self.log_follow = false;
                self.log_scroll = self.log_scroll.saturating_sub(10);
            }
            (KeyModifiers::CONTROL, KeyCode::Char('d'), _)
            | (_, _, Some(Nav::PageDown)) => {
                self.log_scroll = (self.log_scroll + 10).min(max_start);
                self.log_follow = self.log_scroll >= max_start;
            }
            _ if matches!(action, "quit" | "back") => {
                if self.log_filter.is_empty() {
                    self.close_logs();
                } else {
                    self.log_filter.clear();
                }
            }
            _ if action == "fullscreen" => {
                self.fullscreen = !self.fullscreen;
            }
            _ if action == "search" => self.log_search_open = true,
            (KeyModifiers::CONTROL, KeyCode::Char('z'), _) => {
                self.log_level = self.log_level.next();
            }
            _ if action == "dedup" => {
                self.log_dedup = self.log_dedup.next();
            }
            _ if action == "history" => self.load_full_logs(),
            _ if action == "previous" => self.toggle_previous_logs(),
            (_, _, Some(Nav::Up)) => {
                self.log_follow = false;
                self.log_scroll = self.log_scroll.saturating_sub(1);
            }
            (_, _, Some(Nav::Down)) => {
                self.log_scroll = (self.log_scroll + 1).min(max_start);
                self.log_follow = self.log_scroll >= max_start;
            }
            (_, _, Some(Nav::Top)) => {
                self.log_follow = false;
                self.log_scroll = 0;
            }
            (_, _, Some(Nav::Bottom)) => self.log_follow = true,
            _ => {}
        }
    }

    #[allow(clippy::wildcard_enum_match_arm)]
    fn on_key_list_search(&mut self, key: KeyEvent) {
        if self.command_mode {
            self.on_key_command(key);
            return;
        }
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                self.list_filter.clear();
                self.list_search_open = false;
                self.reapply_list_filter();
            }
            (_, KeyCode::Enter) => self.list_search_open = false,
            (_, KeyCode::Backspace) => {
                self.list_filter.pop();
                self.reapply_list_filter();
            }
            (_, KeyCode::Char(c)) => {
                self.list_filter.push(c);
                self.reapply_list_filter();
            }
            _ => {}
        }
    }

    /// `:` command bar editing: Enter runs, Esc cancels, Tab completes.
    #[allow(clippy::wildcard_enum_match_arm)]
    fn on_key_command(&mut self, key: KeyEvent) {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => self.close_command_bar(),
            (_, KeyCode::Enter) => {
                let text = take(&mut self.command_text);
                self.close_command_bar();
                self.run_command(&text);
            }
            (_, KeyCode::Tab) => {
                if let Some(s) = suggest(&self.command_text) {
                    self.command_text = s.to_string();
                }
            }
            (_, KeyCode::Backspace) => {
                self.command_text.pop();
            }
            (m, KeyCode::Char(c))
                if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.command_text.push(c);
            }
            _ => {}
        }
    }

    fn close_command_bar(&mut self) {
        self.command_mode = false;
        self.list_search_open = false;
        self.command_text.clear();
    }

    fn run_command(&mut self, text: &str) {
        match resolve(text) {
            Command::Empty => {}
            Command::View(kind) => self.switch_view(kind),
            Command::Quit => self.quit(),
            Command::Unknown => {
                self.set_status(format!("Unknown command: {}", text.trim()));
            }
        }
    }

    /// Search-bar editing, `q` (clear filter, else quit), Ctrl-C and `/`.
    /// Returns true when the key was consumed. Terminal-free so it is testable.
    fn on_key_list_filter_or_quit(&mut self, key: KeyEvent) -> bool {
        if self.list_search_open {
            self.on_key_list_search(key);
            return true;
        }
        match self.config.keymap.action(self.list_screen(), plain(key)) {
            "quit" if self.list_filter.is_empty() => self.quit(),
            "quit" => {
                self.list_filter.clear();
                self.reapply_list_filter();
            }
            "search" => self.list_search_open = true,
            "command" => {
                self.list_search_open = true;
                self.command_mode = true;
                self.command_text.clear();
            }
            _ => return false,
        }
        true
    }

    /// The `config.toml` screen for the current list view.
    const fn list_screen(&self) -> &'static str {
        match self.view {
            ResourceKind::Containers => "list",
            ResourceKind::Images
            | ResourceKind::Volumes
            | ResourceKind::Networks => "resources",
        }
    }

    fn on_key_list(&mut self, key: KeyEvent) {
        if let Some(dialog) = self.confirm_dialog.as_mut() {
            match dialog.handle_key_events(key) {
                DialogAction::Submit => {
                    self.confirm_dialog = None;
                    if let Some((kind, id)) = self.pending_remove.take() {
                        self.remove_resource(kind, &id);
                    }
                }
                DialogAction::Cancel => {
                    self.confirm_dialog = None;
                    self.pending_remove = None;
                }
                DialogAction::None => {}
            }
            return;
        }

        if self.on_key_list_filter_or_quit(key) {
            return;
        }

        if plain(key) == KeyCode::Esc && self.clear_list_column_selection() {
            return;
        }

        let screen = self.list_screen();
        let on_containers = self.view == ResourceKind::Containers;
        match self.config.keymap.action(screen, plain(key)) {
            "width" => self.toggle_column_width_mode(),
            "fullscreen" => self.fullscreen = !self.fullscreen,
            "containers" => self.switch_view(ResourceKind::Containers),
            "images" => self.switch_view(ResourceKind::Images),
            "volumes" => self.switch_view(ResourceKind::Volumes),
            "networks" => self.switch_view(ResourceKind::Networks),
            "prev-sibling" => self.switch_view(self.view.sibling(false)),
            "next-sibling" => self.switch_view(self.view.sibling(true)),
            "running" if on_containers => {
                self.running_only = !self.running_only;
                self.reapply_list_filter();
            }
            "start-stop" if on_containers => {
                if let Some(row) = self.selected_container().cloned() {
                    if row.is_running() {
                        self.stop_container(&row.id);
                    } else {
                        self.start_container(&row.id);
                    }
                }
            }
            "restart" if on_containers => {
                if let Some(row) = self.selected_container().cloned() {
                    self.restart_container(&row.id);
                }
            }
            "processes" if on_containers => {
                if let Some(row) = self.selected_container().cloned() {
                    self.open_processes(&row.id, &row.name);
                }
            }
            "logs" if on_containers => {
                if let Some(row) = self.selected_container().cloned() {
                    self.open_logs(&row.id, &row.name);
                }
            }
            "describe" => self.describe_selected(),
            "exec" if on_containers => {
                if let Some(row) = self.selected_container().cloned() {
                    self.exec_shell(&row.id, &row.name);
                }
            }
            "health" => self.open_daemon_health(),
            "remove" => self.prompt_remove_selected(),
            _ => {
                if let Some(nav) = self.config.keymap.nav(screen, plain(key)) {
                    self.navigate(nav);
                }
            }
        }
    }

    /// Switch the active list view. Selection state per resource kind is
    /// preserved on its own `TableDataState`, so no reset is needed here.
    const fn switch_view(&mut self, kind: ResourceKind) {
        self.view = kind;
    }

    const fn clear_list_column_selection(&mut self) -> bool {
        let view = match self.view {
            ResourceKind::Containers => &mut self.containers.view,
            ResourceKind::Images => &mut self.images.view,
            ResourceKind::Volumes => &mut self.volumes.view,
            ResourceKind::Networks => &mut self.networks.view,
        };
        TableNavigationHandler::clear_column_selection(view)
    }

    fn navigate(&mut self, nav: Nav) {
        match self.view {
            ResourceKind::Containers => TableNavigationHandler::navigate_table(
                &self.containers.model,
                &mut self.containers.view,
                nav,
            ),
            ResourceKind::Images => TableNavigationHandler::navigate_table(
                &self.images.model,
                &mut self.images.view,
                nav,
            ),
            ResourceKind::Volumes => TableNavigationHandler::navigate_table(
                &self.volumes.model,
                &mut self.volumes.view,
                nav,
            ),
            ResourceKind::Networks => TableNavigationHandler::navigate_table(
                &self.networks.model,
                &mut self.networks.view,
                nav,
            ),
        }
    }

    /// `d`/`Enter`: describe whatever is selected in the active view.
    fn describe_selected(&mut self) {
        let Some((id, name)) = self.selected_target() else {
            return;
        };
        self.open_describe(self.view, &id, &name);
    }

    /// (docker id-or-name, display label) of the selection in the active view.
    fn selected_target(&self) -> Option<(String, String)> {
        match self.view {
            ResourceKind::Containers => self
                .selected_container()
                .map(|r| (r.id.clone(), r.name.clone())),
            ResourceKind::Images => self
                .selected_image()
                .map(|r| (r.id.clone(), r.repo_tags.clone())),
            ResourceKind::Volumes => self
                .selected_volume()
                .map(|r| (r.name.clone(), r.name.clone())),
            ResourceKind::Networks => self
                .selected_network()
                .map(|r| (r.id.clone(), r.name.clone())),
        }
    }

    /// Open the remove-confirmation dialog for the selection, if any.
    fn prompt_remove_selected(&mut self) {
        let kind = self.view;
        let Some((id, label)) = self.selected_target() else {
            return;
        };

        self.pending_remove = Some((kind, id));
        self.confirm_dialog = Some(ConfirmDialog::new(
            format!(" Remove {}? ", singular(kind)),
            format!(
                "Remove {} '{label}'?\nThis action cannot be undone.",
                singular(kind)
            ),
            modal_border(),
            1, // default to No (k9s-style)
        ));
    }

    fn start_container(&mut self, id: &str) {
        use crate::{app::BackgroundEvent, in_flight::container_key};

        let key = container_key(id);
        if !self.in_flight.try_begin(key.clone()) {
            self.set_status("Already busy with this container");
            return;
        }
        let Some(docker) = self.docker.clone() else {
            self.in_flight.end(&key);
            return;
        };
        self.set_status(format!("Starting {id}…"));
        let tx = self.bg_tx.clone();
        let id = id.to_string();
        spawn_keyed(tx.clone(), key.clone(), async move {
            let event = match docker.start(&id).await {
                Ok(()) => BackgroundEvent::ActionDone {
                    key,
                    message: "Container started".into(),
                },
                Err(e) => BackgroundEvent::ActionFailed {
                    key,
                    message: format!("Start failed: {e}"),
                },
            };
            let _ = tx.send(event);
        });
    }

    fn stop_container(&mut self, id: &str) {
        use crate::{app::BackgroundEvent, in_flight::container_key};

        let key = container_key(id);
        if !self.in_flight.try_begin(key.clone()) {
            self.set_status("Already busy with this container");
            return;
        }
        let Some(docker) = self.docker.clone() else {
            self.in_flight.end(&key);
            return;
        };
        self.set_status(format!("Stopping {id}…"));
        let tx = self.bg_tx.clone();
        let id = id.to_string();
        spawn_keyed(tx.clone(), key.clone(), async move {
            let event = match docker.stop(&id).await {
                Ok(()) => BackgroundEvent::ActionDone {
                    key,
                    message: "Container stopped".into(),
                },
                Err(e) => BackgroundEvent::ActionFailed {
                    key,
                    message: format!("Stop failed: {e}"),
                },
            };
            let _ = tx.send(event);
        });
    }

    fn restart_container(&mut self, id: &str) {
        use crate::{app::BackgroundEvent, in_flight::container_key};

        let key = container_key(id);
        if !self.in_flight.try_begin(key.clone()) {
            self.set_status("Already busy with this container");
            return;
        }
        let Some(docker) = self.docker.clone() else {
            self.in_flight.end(&key);
            return;
        };
        self.set_status(format!("Restarting {id}…"));
        let tx = self.bg_tx.clone();
        let id = id.to_string();
        spawn_keyed(tx.clone(), key.clone(), async move {
            let event = match docker.restart(&id).await {
                Ok(()) => BackgroundEvent::ActionDone {
                    key,
                    message: "Container restarted".into(),
                },
                Err(e) => BackgroundEvent::ActionFailed {
                    key,
                    message: format!("Restart failed: {e}"),
                },
            };
            let _ = tx.send(event);
        });
    }

    fn remove_resource(&mut self, kind: ResourceKind, id: &str) {
        use crate::{app::BackgroundEvent, in_flight::resource_key};

        let key = resource_key(kind, id);
        if !self.in_flight.try_begin(key.clone()) {
            self.set_status(format!(
                "Already busy with this {}",
                singular(kind).to_lowercase()
            ));
            return;
        }
        let Some(docker) = self.docker.clone() else {
            self.in_flight.end(&key);
            return;
        };
        self.set_status(format!("Removing {id}…"));
        let tx = self.bg_tx.clone();
        let id = id.to_string();
        spawn_keyed(tx.clone(), key.clone(), async move {
            let result = match kind {
                ResourceKind::Containers => docker.remove(&id).await,
                ResourceKind::Images => docker.remove_image(&id).await,
                ResourceKind::Volumes => docker.remove_volume(&id).await,
                ResourceKind::Networks => docker.remove_network(&id).await,
            };
            let event = match result {
                Ok(()) => BackgroundEvent::ActionDone {
                    key,
                    message: format!("{} removed", singular(kind)),
                },
                Err(e) => BackgroundEvent::ActionFailed {
                    key,
                    message: format!("Remove failed: {e}"),
                },
            };
            let _ = tx.send(event);
        });
    }
}

fn modal_border() -> Style {
    theme::border()
}

/// Human-readable singular label for a resource kind, for status/dialog text.
const fn singular(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Containers => "Container",
        ResourceKind::Images => "Image",
        ResourceKind::Volumes => "Volume",
        ResourceKind::Networks => "Network",
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::time::Instant;

    use k9tui::{
        theme, theme_source,
        widgets::table::{TableData, TableDataState},
    };
    use ratatui::{
        backend::TestBackend, buffer::Cell, style::Color, text::Line,
    };
    use tokio::time::sleep;

    use super::*;
    use crate::{
        app::BackgroundEvent,
        docker::{
            ContainerRow, ImageRow, NetworkRow, VolumeRow,
            client::{DaemonHealth, DockerClient},
        },
        in_flight::container_key,
        log_level::LevelFilter,
    };

    type Term = Terminal<TestBackend>;

    fn term() -> Term {
        Terminal::new(TestBackend::new(120, 30)).unwrap()
    }

    /// App with one row selected in every view and a daemon that is always
    /// unreachable, so docker calls fail fast and surface in the status line.
    fn app() -> App {
        let mut app = App::new();
        app.state = AppState::List;
        app.docker = Some(DockerClient::unreachable());
        app.containers = TableDataState::new(vec![ContainerRow {
            id: "c1".into(),
            name: "web".into(),
            ..Default::default()
        }]);
        app.images = TableDataState::new(vec![ImageRow {
            id: "i1".into(),
            repo_tags: "nginx:latest".into(),
            ..Default::default()
        }]);
        app.volumes = TableDataState::new(vec![VolumeRow {
            name: "data".into(),
            ..Default::default()
        }]);
        app.networks = TableDataState::new(vec![NetworkRow {
            id: "n1".into(),
            name: "backend".into(),
            ..Default::default()
        }]);
        app.containers.view.state.select(Some(0));
        app.images.view.state.select(Some(0));
        app.volumes.view.state.select(Some(0));
        app.networks.view.state.select(Some(0));
        app
    }

    /// Real terminals report `D` as Char('D') + SHIFT.
    fn shift_d() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('D'), KeyModifiers::SHIFT)
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// Drain until spawned work settles; wall-clock bound so slow CI runners
    /// (blocking pool, unreachable daemon) still finish.
    async fn flush_background(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            app.drain_background_events();
            if app.in_flight.is_empty() {
                return;
            }
            sleep(Duration::from_millis(1)).await;
        }
    }

    fn screen(app: &mut App, term: &mut Term) -> String {
        term.draw(|f| app.render(f)).unwrap();
        let buf = term.backend().buffer();
        buf.content
            .chunks(usize::from(buf.area.width))
            .map(|row| row.iter().map(Cell::symbol).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    const KINDS: [ResourceKind; 4] = [
        ResourceKind::Containers,
        ResourceKind::Images,
        ResourceKind::Volumes,
        ResourceKind::Networks,
    ];

    fn char_key(c: char) -> KeyEvent {
        key(KeyCode::Char(c))
    }

    /// No config: the existing key set behaves exactly as before.
    #[tokio::test]
    async fn default_keys_match_the_hardcoded_set() {
        let mut t = term();
        for k in [shift_d(), key(KeyCode::Delete)] {
            let mut app = app();
            app.on_key_event(k, &mut t).unwrap();
            assert!(app.confirm_dialog.is_some(), "{k:?}");
        }
        for k in [char_key('d'), key(KeyCode::Enter)] {
            let mut app = app();
            app.on_key_event(k, &mut t).unwrap();
            assert!(app.confirm_dialog.is_none(), "{k:?}");
            flush_background(&mut app).await;
            let out = screen(&mut app, &mut t);
            assert!(out.contains("Inspect failed"), "{k:?}: {out}");
        }
    }

    #[tokio::test]
    async fn info_closes_on_remapped_keys() {
        let mut app = app();
        assert!(app.config.keymap.set("health", KeyCode::Char('z')));
        app.state = AppState::Connecting;
        app.on_key_info(char_key('i'));
        assert!(
            matches!(app.state, AppState::Connecting),
            "old key released"
        );
        app.on_key_info(char_key('z'));
        assert!(matches!(app.state, AppState::List));
    }

    #[tokio::test]
    async fn processes_close_on_remapped_back() {
        let mut app = app();
        assert!(app.config.keymap.set("back", KeyCode::Char('z')));
        app.state = AppState::Connecting;
        app.on_key_processes(key(KeyCode::Esc));
        assert!(
            matches!(app.state, AppState::Connecting),
            "old key released"
        );
        app.on_key_processes(char_key('z'));
        assert!(matches!(app.state, AppState::List));
    }

    #[tokio::test]
    async fn describe_scrolls_on_remapped_down() {
        let mut app = app();
        assert!(app.config.keymap.set("down", KeyCode::Char('z')));
        app.describe_view_len = 100;
        app.describe_viewport_height = 10;
        app.on_key_describe(char_key('j'));
        assert_eq!(app.describe_scroll, 0, "old key released");
        app.on_key_describe(char_key('z'));
        assert_eq!(app.describe_scroll, 1);
    }

    #[tokio::test]
    async fn logs_follow_remapped_keys() {
        let mut app = app();
        assert!(app.config.keymap.set("dedup", KeyCode::Char('z')));
        assert!(app.config.keymap.set("page-down", KeyCode::Char('y')));
        app.log_view_len = 100;
        app.log_viewport_height = 10;
        let before = app.log_dedup;
        app.on_key_logs(char_key('z'));
        assert_ne!(app.log_dedup, before);
        app.on_key_logs(char_key('y'));
        assert_eq!(app.log_scroll, 10);
    }

    #[tokio::test]
    async fn ctrl_z_cycles_log_level_filter() {
        let mut app = app();
        let ctrl_z = KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL);
        app.on_key_logs(ctrl_z);
        assert_eq!(app.log_level, LevelFilter::Warn);
        app.on_key_logs(char_key('z'));
        assert_eq!(
            app.log_level,
            LevelFilter::Warn,
            "plain z is not the chord"
        );
    }

    #[tokio::test]
    async fn ctrl_u_pages_when_top_is_u() {
        let mut app = app();
        assert!(app.config.keymap.set("top", KeyCode::Char('u')));
        app.log_view_len = 100;
        app.log_viewport_height = 10;
        app.log_scroll = 30;
        app.on_key_logs(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        ));
        assert_eq!(app.log_scroll, 20, "Ctrl+u pages, it must not fire top");
    }

    #[tokio::test]
    async fn list_view_keys_and_nav_follow_remap() {
        let mut app = app();
        let mut t = term();
        assert!(app.config.keymap.set("images", KeyCode::Char('z')));
        app.on_key_event(char_key('2'), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Containers, "old key released");
        app.on_key_event(char_key('z'), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Images);
    }

    #[tokio::test]
    async fn bracket_keys_cycle_resource_kinds() {
        let mut app = app();
        let mut t = term();
        assert_eq!(app.view, ResourceKind::Containers);
        app.on_key_event(char_key(']'), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Images);
        app.on_key_event(char_key(']'), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Volumes);
        app.on_key_event(char_key(']'), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Networks);
        app.on_key_event(char_key(']'), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Containers);
        app.on_key_event(char_key('['), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Networks);
    }

    #[tokio::test]
    async fn search_typing_ignores_remapped_nav() {
        let mut app = app();
        let mut t = term();
        assert!(app.config.keymap.set("down", KeyCode::Char('x')));
        app.on_key_event(char_key('/'), &mut t).unwrap();
        app.on_key_event(char_key('x'), &mut t).unwrap();
        assert_eq!(app.list_filter, "x");
    }

    #[tokio::test]
    async fn connect_error_retry_follows_remap() {
        let mut app = app();
        app.running = true;
        assert!(app.config.keymap.set("quit", KeyCode::Char('z')));
        app.on_key_connect_error(char_key('q'));
        assert!(app.running, "old key released");
        app.on_key_connect_error(char_key('z'));
        assert!(!app.running);
    }

    #[tokio::test]
    async fn left_right_and_column_jumps_move_on_the_list() {
        let mut app = app();
        let mut t = term();
        assert_eq!(app.containers.view.state.selected_column(), None);

        app.on_key_event(key(KeyCode::Right), &mut t).unwrap();
        assert_eq!(app.containers.view.state.selected_column(), Some(0));
        app.on_key_event(key(KeyCode::Right), &mut t).unwrap();
        assert_eq!(app.containers.view.state.selected_column(), Some(1));

        app.on_key_event(char_key('$'), &mut t).unwrap();
        assert_eq!(
            app.containers.view.state.selected_column(),
            Some(ContainerRow::cols().len() - 1)
        );
        app.on_key_event(char_key('0'), &mut t).unwrap();
        assert_eq!(app.containers.view.state.selected_column(), Some(0));

        app.on_key_event(key(KeyCode::Left), &mut t).unwrap();
        assert_eq!(
            app.containers.view.state.selected_column(),
            Some(ContainerRow::cols().len() - 1)
        );

        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        assert_eq!(
            app.containers.view.state.selected_column(),
            None,
            "Esc leaves column focus"
        );
    }

    #[tokio::test]
    async fn l_still_opens_logs_not_column_right() {
        let mut app = app();
        let mut t = term();
        app.on_key_event(char_key('l'), &mut t).unwrap();
        assert!(matches!(app.state, AppState::Logs { .. }));
        assert_eq!(app.containers.view.state.selected_column(), None);
    }

    #[tokio::test]
    async fn column_nav_is_live_on_resources_and_processes() {
        let keymap = app().config.keymap;
        for screen in ["resources", "processes"] {
            assert_eq!(
                keymap.nav(screen, KeyCode::Left),
                Some(Nav::Left),
                "{screen}"
            );
            assert_eq!(
                keymap.nav(screen, KeyCode::Right),
                Some(Nav::Right),
                "{screen}"
            );
            assert_eq!(
                keymap.nav(screen, KeyCode::Char('h')),
                None,
                "{screen}: h is not column-left (no half-vim without l)"
            );
            assert_eq!(
                keymap.nav(screen, KeyCode::Char('w')),
                None,
                "{screen}: w is not column-right"
            );
            assert_eq!(
                keymap.nav(screen, KeyCode::Char('0')),
                Some(Nav::FirstColumn),
                "{screen}"
            );
            assert_eq!(
                keymap.nav(screen, KeyCode::Char('$')),
                Some(Nav::LastColumn),
                "{screen}"
            );
        }
        assert_eq!(
            keymap.nav("list", KeyCode::Char('l')),
            None,
            "l stays logs on containers"
        );
    }

    #[tokio::test]
    async fn off_screen_left_does_not_beat_top_in_logs() {
        let mut app = app();
        assert!(app.config.keymap.set("top", KeyCode::Char('h')));
        app.log_view_len = 100;
        app.log_viewport_height = 10;
        app.log_scroll = 30;
        app.on_key_logs(char_key('h'));
        assert_eq!(app.log_scroll, 0);
    }

    #[tokio::test]
    async fn uppercase_remap_fires_with_shift() {
        let mut app = app();
        assert!(app.config.keymap.set("dedup", KeyCode::Char('D')));
        let before = app.log_dedup;
        app.on_key_logs(KeyEvent::new(KeyCode::Char('D'), KeyModifiers::SHIFT));
        assert_ne!(app.log_dedup, before);
    }

    #[tokio::test]
    async fn ctrl_c_quits_during_log_search() {
        let mut app = app();
        app.running = true;
        app.log_search_open = true;
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.on_key_event(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &mut t,
        )
        .unwrap();
        assert!(!app.running);
        assert_eq!(app.log_filter, "");
    }

    #[tokio::test]
    async fn ctrl_c_quits_while_connecting() {
        let mut app = app();
        let mut t = term();
        app.running = true;
        app.state = AppState::Connecting;
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        app.on_key_event(ctrl_c, &mut t).unwrap();
        assert!(!app.running);
    }

    #[tokio::test]
    async fn remapped_keys_follow_config() {
        let mut app = app();
        let mut t = term();
        assert!(app.config.keymap.set("remove", KeyCode::Char('x')));
        app.on_key_event(shift_d(), &mut t).unwrap();
        assert!(app.confirm_dialog.is_none(), "old key is released");
        app.on_key_event(char_key('x'), &mut t).unwrap();
        assert!(app.confirm_dialog.is_some(), "new key fires");
        app.confirm_dialog = None;
        app.pending_remove = None;
        app.on_key_event(key(KeyCode::Delete), &mut t).unwrap();
        assert!(app.confirm_dialog.is_none(), "a remap replaces the list");
    }

    #[tokio::test]
    async fn remapped_start_stop_replaces_its_keys() {
        let mut t = term();
        for c in ['s', 'S'] {
            let mut released = app();
            assert!(
                released.config.keymap.set("start-stop", KeyCode::Char('x'))
            );
            released.on_key_event(char_key(c), &mut t).unwrap();
            assert!(released.in_flight.is_empty(), "{c} is released");
        }
        let mut app = app();
        assert!(app.config.keymap.set("start-stop", KeyCode::Char('x')));
        app.on_key_event(char_key('x'), &mut t).unwrap();
        assert!(!app.in_flight.is_empty(), "x fires");
    }

    #[tokio::test]
    async fn container_actions_do_nothing_outside_containers() {
        for kind in [ResourceKind::Images, ResourceKind::Volumes] {
            for c in ['s', 'S', 'r', 'l', 'e', 'p', 'a'] {
                let mut app = app();
                let mut t = term();
                app.switch_view(kind);
                app.on_key_event(char_key(c), &mut t).unwrap();
                assert_eq!(app.state, AppState::List, "{kind:?} {c}");
                assert!(app.in_flight.is_empty(), "{kind:?} {c}");
                assert!(!app.running_only, "{kind:?} {c}");
            }
        }
    }

    #[tokio::test]
    async fn remapped_quit_and_search_follow_config() {
        let mut app = app();
        let mut t = term();
        app.running = true;
        assert!(app.config.keymap.set("quit", KeyCode::Char('z')));
        assert!(app.config.keymap.set("search", KeyCode::Char('x')));
        app.on_key_event(char_key('q'), &mut t).unwrap();
        assert!(app.running, "old quit key is released");
        app.on_key_event(char_key('/'), &mut t).unwrap();
        assert!(!app.list_search_open, "old search key is released");
        app.on_key_event(char_key('x'), &mut t).unwrap();
        assert!(app.list_search_open, "new search key fires");
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        app.on_key_event(char_key('z'), &mut t).unwrap();
        assert!(!app.running, "new quit key fires");
    }

    fn send_connected(app: &mut App) {
        app.bg_tx
            .send(BackgroundEvent::Connected(DockerClient::unreachable()))
            .unwrap();
        app.drain_background_events();
    }

    #[tokio::test]
    async fn connecting_keeps_a_config_warning() {
        let mut app = app();
        app.set_status("Config: bad");
        send_connected(&mut app);
        assert_eq!(app.status_line.message(), "Config: bad");
    }

    #[tokio::test]
    async fn connecting_reports_when_there_is_no_warning() {
        let mut app = app();
        send_connected(&mut app);
        assert_eq!(app.status_line.message(), "Connected to Docker");
    }

    fn assert_fully_painted(term: &Term) {
        for cell in &term.backend().buffer().content {
            assert_ne!(cell.bg, Color::Reset, "unpainted {:?}", cell.symbol());
            if cell.symbol() != " " {
                assert_ne!(
                    cell.fg,
                    Color::Reset,
                    "no fg on {:?}",
                    cell.symbol()
                );
            }
        }
    }

    #[tokio::test]
    async fn background_paints_every_cell_when_set() {
        let palette = theme_source::palette("rose-pine").unwrap();
        theme::override_for_thread(Some(palette));
        let mut app = app();
        let mut t = term();
        // A second row, because only the selected row has its own colours.
        app.containers = TableDataState::new(vec![
            ContainerRow {
                id: "c1".into(),
                name: "web".into(),
                ..Default::default()
            },
            ContainerRow {
                id: "c2".into(),
                name: "db".into(),
                ..Default::default()
            },
        ]);
        app.containers.view.state.select(Some(0));
        let out = screen(&mut app, &mut t);
        assert!(out.contains("db"), "{out}");
        assert_fully_painted(&t);
        app.on_key_event(shift_d(), &mut t).unwrap();
        screen(&mut app, &mut t);
        assert_fully_painted(&t);
        theme::override_for_thread(None);
    }

    #[tokio::test]
    async fn default_palette_paints_no_background() {
        let mut app = app();
        let mut t = term();
        screen(&mut app, &mut t);
        let cell = t.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(cell.bg, Color::Reset);
    }

    #[tokio::test]
    async fn hotkey_bar_shows_remapped_keys() {
        let mut app = app();
        let mut t = term();
        assert!(app.config.keymap.set("remove", KeyCode::F(5)));
        assert!(app.config.keymap.set("search", KeyCode::F(6)));
        let out = screen(&mut app, &mut t);
        assert!(out.contains("F5") && out.contains("F6"), "{out}");
    }

    #[tokio::test]
    async fn i_failure_stays_on_list_with_status_in_every_view() {
        for kind in KINDS {
            let mut app = app();
            let mut t = term();
            app.switch_view(kind);
            app.on_key_event(key(KeyCode::Char('i')), &mut t).unwrap();
            flush_background(&mut app).await;
            assert_eq!(app.state, AppState::List, "{kind:?}");
            let out = screen(&mut app, &mut t);
            assert!(out.contains("Daemon info failed"), "{kind:?}: {out}");
        }
    }

    #[tokio::test]
    async fn info_panel_closes_on_q_esc_i_and_ctrl_c_quits() {
        for code in [KeyCode::Char('q'), KeyCode::Esc, KeyCode::Char('i')] {
            let mut app = app();
            let mut t = term();
            app.running = true;
            app.state = AppState::Info(DaemonHealth::default());
            app.on_key_event(key(code), &mut t).unwrap();
            assert_eq!(app.state, AppState::List, "{code:?}");
            assert!(app.running, "{code:?} must not quit");
        }
        let mut app = app();
        let mut t = term();
        app.running = true;
        app.state = AppState::Info(DaemonHealth::default());
        app.on_key_event(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &mut t,
        )
        .unwrap();
        assert!(!app.running);
    }

    #[tokio::test]
    async fn d_and_enter_describe_every_kind() {
        for kind in KINDS {
            for code in [KeyCode::Char('d'), KeyCode::Enter] {
                let mut app = app();
                let mut t = term();
                app.switch_view(kind);
                app.on_key_event(key(code), &mut t).unwrap();
                flush_background(&mut app).await;
                // Reached the inspect call (daemon unreachable) rather than
                // the old "only available for containers" refusal.
                let out = screen(&mut app, &mut t);
                assert!(out.contains("Inspect failed"), "{kind:?}: {out}");
                assert!(!out.contains("only available"), "{kind:?}");
            }
        }
    }

    #[tokio::test]
    async fn shift_d_opens_confirm_for_every_kind_and_enter_removes() {
        for kind in KINDS {
            let mut app = app();
            let mut t = term();
            app.switch_view(kind);
            app.on_key_event(shift_d(), &mut t).unwrap();
            assert!(app.confirm_dialog.is_some(), "{kind:?}");
            assert_eq!(app.pending_remove.as_ref().map(|p| p.0), Some(kind));
            assert_eq!(app.state, AppState::List, "D must not describe");

            // Default is No: move to Yes, then Enter attempts the removal.
            app.on_key_event(key(KeyCode::Left), &mut t).unwrap();
            app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
            assert!(app.confirm_dialog.is_none());
            assert!(app.pending_remove.is_none());
            flush_background(&mut app).await;
            let out = screen(&mut app, &mut t);
            assert!(out.contains("Remove failed"), "{kind:?}: {out}");
        }
    }

    #[tokio::test]
    async fn enter_on_default_no_does_not_remove() {
        let mut app = app();
        let mut t = term();
        app.on_key_event(shift_d(), &mut t).unwrap();
        app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
        assert!(app.confirm_dialog.is_none() && app.pending_remove.is_none());
        let out = screen(&mut app, &mut t);
        assert!(!out.contains("Remove failed"), "{out}");
    }

    #[tokio::test]
    async fn pending_remove_targets_selected_id() {
        let mut app = app();
        let mut t = term();
        app.switch_view(ResourceKind::Volumes);
        app.on_key_event(key(KeyCode::Delete), &mut t).unwrap();
        assert_eq!(
            app.pending_remove,
            Some((ResourceKind::Volumes, "data".to_string()))
        );
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        assert!(app.confirm_dialog.is_none() && app.pending_remove.is_none());
    }

    #[tokio::test]
    async fn esc_cancels_confirm_without_removing() {
        let mut app = app();
        let mut t = term();
        app.on_key_event(shift_d(), &mut t).unwrap();
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        let out = screen(&mut app, &mut t);
        assert!(!out.contains("Remove failed"));
        assert!(app.pending_remove.is_none());
    }

    #[tokio::test]
    async fn confirm_dialog_renders_in_buffer() {
        let mut app = app();
        let mut t = term();
        app.switch_view(ResourceKind::Networks);
        app.on_key_event(shift_d(), &mut t).unwrap();
        let out = screen(&mut app, &mut t);
        assert!(out.contains("Remove Network?"), "{out}");
        assert!(out.contains("Remove Network 'backend'?"));
        assert!(out.contains("Yes") && out.contains("No"));
    }

    #[tokio::test]
    async fn describe_view_renders_and_scrolls() {
        let mut app = app();
        let mut t = term();
        let text = (0..100)
            .map(|i| format!("line-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        app.state = AppState::Describe {
            name: "web".into(),
            text,
        };
        let out = screen(&mut app, &mut t);
        assert!(out.contains("Describe: web"));
        assert!(out.contains("line-0"));
        assert!(!out.contains("line-99"));

        app.on_key_event(key(KeyCode::Char('G')), &mut t).unwrap();
        let out = screen(&mut app, &mut t);
        assert!(out.contains("line-99"));
        assert!(!out.contains("line-0\n") || app.describe_scroll > 0);

        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        assert_eq!(app.state, AppState::List);
    }

    fn type_cmd(app: &mut App, t: &mut Term, s: &str) {
        for c in s.chars() {
            app.on_key_event(key(KeyCode::Char(c)), t).unwrap();
        }
    }

    #[tokio::test]
    async fn colon_bar_types_completes_runs_and_switches_view() {
        let mut app = app();
        let mut t = term();
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        assert!(app.command_mode && app.list_search_open);
        type_cmd(&mut app, &mut t, "im");
        assert_eq!(app.command_text, "im");
        assert_eq!(app.list_filter, "", "typing must not filter rows");
        let out = screen(&mut app, &mut t);
        assert!(out.contains(" Command "), "{out}");
        assert!(out.contains(":images"), "dim ghost completion: {out}");
        app.on_key_event(key(KeyCode::Tab), &mut t).unwrap();
        assert_eq!(app.command_text, "images");
        app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
        assert!(!app.command_mode && !app.list_search_open);
        assert_eq!(app.view, ResourceKind::Images);
    }

    #[tokio::test]
    async fn w_toggles_column_width_mode_on_all_tables() {
        use k9tui::widgets::table::ColumnWidthMode::{Content, Fit};
        let mut app = app();
        let mut t = term();
        let w = KeyEvent::new(KeyCode::Char('W'), KeyModifiers::SHIFT);
        app.on_key_event(w, &mut t).unwrap();
        assert_eq!(app.column_width_mode, Content);
        assert_eq!(app.status_line.message(), "Column width: Content");
        assert_eq!(app.networks.view.column_width_mode, Content);
        assert_eq!(app.processes.view.column_width_mode, Content);
        // Processes are recreated on open; render re-syncs them.
        app.processes = TableDataState::new(Vec::new());
        screen(&mut app, &mut t);
        assert_eq!(app.processes.view.column_width_mode, Content);
        app.on_key_event(w, &mut t).unwrap();
        assert_eq!(app.images.view.column_width_mode, Fit);
    }

    #[tokio::test]
    async fn colon_aliases_unknown_quit_esc_and_ctrl_c() {
        let mut app = app();
        let mut t = term();
        for (cmd, kind) in [
            ("v", ResourceKind::Volumes),
            ("n", ResourceKind::Networks),
            ("c", ResourceKind::Containers),
        ] {
            app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
            type_cmd(&mut app, &mut t, cmd);
            app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
            assert_eq!(app.view, kind, "{cmd}");
        }
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "zz");
        app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
        assert_eq!(app.view, ResourceKind::Containers);
        assert!(screen(&mut app, &mut t).contains("Unknown command: zz"));

        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "images");
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        assert!(!app.command_mode && !app.list_search_open);
        assert_eq!(app.view, ResourceKind::Containers);

        app.running = true;
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        app.on_key_event(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &mut t,
        )
        .unwrap();
        assert!(!app.running);

        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        app.running = true;
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "quit");
        app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
        assert!(!app.running);
    }

    #[tokio::test]
    async fn colon_is_text_in_search_and_inert_in_other_views() {
        let mut app = app();
        let mut t = term();
        app.on_key_event(key(KeyCode::Char('/')), &mut t).unwrap();
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        assert!(!app.command_mode);
        assert_eq!(app.list_filter, ":");

        let mut app = self::app();
        app.state = AppState::Describe {
            name: "web".into(),
            text: "x".into(),
        };
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        assert!(!app.command_mode && !app.list_search_open);
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn colon(app: &mut App, t: &mut Term, cmd: &str) {
        app.on_key_event(key(KeyCode::Char(':')), t).unwrap();
        type_cmd(app, t, cmd);
        app.on_key_event(key(KeyCode::Enter), t).unwrap();
    }

    #[tokio::test]
    async fn colon_whitespace_case_and_unicode_input() {
        let mut app = app();
        let mut t = term();
        colon(&mut app, &mut t, "  IMAGES  ");
        assert_eq!(app.view, ResourceKind::Images);
        // Empty and whitespace-only just close the bar, no status noise.
        for cmd in ["", "   "] {
            colon(&mut app, &mut t, cmd);
            assert!(!app.command_mode && !app.list_search_open, "{cmd:?}");
            assert_eq!(app.view, ResourceKind::Images);
            assert!(!screen(&mut app, &mut t).contains("Unknown command"));
        }
        // Multibyte / emoji input: Unknown, Backspace removes a whole char.
        colon(&mut app, &mut t, "🦀é");
        // (wide glyphs render as glyph + filler cell, so only match the prefix)
        assert!(screen(&mut app, &mut t).contains("Unknown command: 🦀"));
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "🦀é");
        app.on_key_event(key(KeyCode::Backspace), &mut t).unwrap();
        assert_eq!(app.command_text, "🦀");
        app.on_key_event(key(KeyCode::Backspace), &mut t).unwrap();
        app.on_key_event(key(KeyCode::Backspace), &mut t).unwrap();
        assert_eq!(app.command_text, "");
        let _ = screen(&mut app, &mut t);
    }

    #[tokio::test]
    async fn colon_bar_ignores_ctrl_chars_and_keeps_filter_untouched() {
        let mut app = app();
        let mut t = term();
        // Applied row filter survives a cancelled command and a `/` after.
        app.on_key_event(key(KeyCode::Char('/')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "web");
        app.on_key_event(key(KeyCode::Enter), &mut t).unwrap();
        assert_eq!(app.list_filter, "web");
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "zz");
        app.on_key_event(ctrl('w'), &mut t).unwrap();
        app.on_key_event(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT),
            &mut t,
        )
        .unwrap();
        assert_eq!(app.command_text, "zz", "Ctrl/Alt chords are not text");
        assert_eq!(app.list_filter, "web", "typing a command never filters");
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        assert_eq!(app.list_filter, "web", "Esc must not clear the filter");
        assert!(!app.command_mode && app.command_text.is_empty());
        app.on_key_event(key(KeyCode::Char('/')), &mut t).unwrap();
        assert!(app.list_search_open && !app.command_mode);
        type_cmd(&mut app, &mut t, "x");
        assert_eq!(app.list_filter, "webx", "`/` is a normal filter again");
    }

    #[tokio::test]
    async fn restart_moves_lines_to_previous_run_and_p_toggles() {
        let mut app = app();
        let mut t = term();
        app.open_logs("c1", "web");
        app.on_key_event(key(KeyCode::Char('p')), &mut t).unwrap();
        assert!(!app.log_show_prev, "nothing to show before a restart");

        let tx = app.bg_tx.clone();
        tx.send(BackgroundEvent::LogLine("old".into())).unwrap();
        // A restart of another container must not touch this view.
        tx.send(BackgroundEvent::LogRestarted {
            id: "c2".into(),
            since: 5,
        })
        .unwrap();
        tx.send(BackgroundEvent::LogRestarted {
            id: "c1".into(),
            since: 5,
        })
        .unwrap();
        tx.send(BackgroundEvent::LogLine("new".into())).unwrap();
        app.drain_background_events();
        let old = vec![Line::from("old")];
        assert_eq!(app.log_prev(), Some(&old));
        assert_eq!(app.log_lines, vec![Line::from("new")]);

        app.on_key_event(key(KeyCode::Char('p')), &mut t).unwrap();
        assert!(app.log_show_prev);
        app.on_key_event(key(KeyCode::Char('p')), &mut t).unwrap();
        assert!(!app.log_show_prev);

        // Leaving and reopening the logs keeps the previous run.
        app.close_logs();
        app.open_logs("c1", "web");
        assert_eq!(app.log_prev(), Some(&old));
        app.on_key_event(key(KeyCode::Char('p')), &mut t).unwrap();
        assert!(app.log_show_prev);
    }

    #[tokio::test]
    async fn shift_h_in_logs_reloads_same_source_keeping_back_state() {
        let mut app = app();
        let mut t = term();
        let back = ("c1".into(), "web".into());
        app.state = AppState::Logs {
            id: "c1".into(),
            name: "web".into(),
        };
        app.logs_back = Some(back.clone());
        app.log_files = Some(vec!["/var/log/app.log".into()]);
        app.on_key_event(key(KeyCode::Char('H')), &mut t).unwrap();
        assert!(matches!(&app.state, AppState::Logs { id, .. } if id == "c1"));
        assert_eq!(app.logs_back, Some(back));
        assert_eq!(app.log_files, Some(vec!["/var/log/app.log".into()]));
        assert_eq!(app.status_line.message(), "Loading full log history…");
    }

    #[tokio::test]
    async fn colon_q_in_bar_is_text_and_inert_with_dialog_or_in_logs() {
        let mut app = app();
        let mut t = term();
        app.running = true;
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "q");
        assert!(app.running, "q is typed, not a quit key, until Enter");
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();

        // Confirm dialog open: `:` must not open the bar.
        app.on_key_event(shift_d(), &mut t).unwrap();
        assert!(app.confirm_dialog.is_some());
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        assert!(!app.command_mode && !app.list_search_open);
        assert!(app.confirm_dialog.is_some());
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();

        // Log view + its search bar: `:` is just text.
        app.state = AppState::Logs {
            id: "c1".into(),
            name: "web".into(),
        };
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        assert!(!app.command_mode && !app.list_search_open);
        app.on_key_event(key(KeyCode::Char('/')), &mut t).unwrap();
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        assert_eq!(app.log_filter, ":");
        assert!(!app.command_mode);
    }

    #[tokio::test]
    async fn colon_bar_renders_at_tiny_and_normal_sizes_with_long_text() {
        let mut app = app();
        let mut t = term();
        app.on_key_event(key(KeyCode::Char(':')), &mut t).unwrap();
        type_cmd(&mut app, &mut t, "im");
        for (w, h) in [(20, 5), (80, 24), (1, 1), (3, 3), (10, 4)] {
            let mut small = Terminal::new(TestBackend::new(w, h)).unwrap();
            small.draw(|f| app.render(f)).unwrap();
        }
        type_cmd(&mut app, &mut t, &"x".repeat(200));
        let mut small = Terminal::new(TestBackend::new(20, 5)).unwrap();
        small.draw(|f| app.render(f)).unwrap();
        // 120-col hotkey bar still lists the new hint.
        app.on_key_event(key(KeyCode::Esc), &mut t).unwrap();
        let out = screen(&mut app, &mut t);
        assert!(out.contains("command"), "{out}");
    }

    #[tokio::test]
    async fn remove_refuses_when_resource_in_flight() {
        let mut app = App::new();
        app.docker = Some(DockerClient::unreachable());
        let key = container_key("x");
        assert!(app.in_flight.try_begin(key.clone()));
        app.remove_resource(ResourceKind::Containers, "x");
        assert!(app.in_flight.contains(&key));
    }

    #[tokio::test]
    async fn restart_refuses_when_container_in_flight() {
        let mut app = App::new();
        app.docker = Some(DockerClient::unreachable());
        let id = "abc123";
        assert!(app.in_flight.try_begin(container_key(id)));
        app.restart_container(id);
        assert!(app.in_flight.contains(&container_key(id)));
    }

    #[tokio::test]
    async fn action_done_clears_in_flight_and_sets_status() {
        let mut app = App::new();
        let key = container_key("c1");
        assert!(app.in_flight.try_begin(key.clone()));
        app.bg_tx
            .send(BackgroundEvent::ActionDone {
                key: key.clone(),
                message: "Restarted".into(),
            })
            .unwrap();
        app.drain_background_events();
        assert!(!app.in_flight.contains(&key));
    }
}

#[cfg(test)]
mod filter_tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    use crate::{
        app::App,
        docker::{ContainerRow, ImageRow, NetworkRow, VolumeRow},
    };

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn press(app: &mut App, code: KeyCode) -> bool {
        app.on_key_list_filter_or_quit(key(code))
    }

    fn type_str(app: &mut App, s: &str) {
        for c in s.chars() {
            press(app, KeyCode::Char(c));
        }
    }

    #[test]
    fn running_only_hides_stopped_containers() {
        let mut app = app();
        for (row, status) in
            app.containers_all.iter_mut().zip(["running", "exited"])
        {
            row.status = status.into();
        }
        app.running_only = true;
        app.reapply_list_filter();
        assert_eq!(app.containers.model.items.len(), 1);
        app.running_only = false;
        app.reapply_list_filter();
        assert_eq!(app.containers.model.items.len(), 2);
    }

    fn app() -> App {
        let mut app = App::new();
        app.running = true;
        app.containers_all = vec![
            ContainerRow {
                name: "Web".into(),
                image: "nginx".into(),
                ..Default::default()
            },
            ContainerRow {
                name: "db".into(),
                image: "postgres".into(),
                ..Default::default()
            },
        ];
        app.images_all = vec![ImageRow {
            repo_tags: "nginx:latest".into(),
            ..Default::default()
        }];
        app.volumes_all = vec![
            VolumeRow {
                name: "data".into(),
                ..Default::default()
            },
            VolumeRow {
                name: "cache".into(),
                driver: "NGINX-driver".into(),
                ..Default::default()
            },
        ];
        app.networks_all = vec![NetworkRow {
            name: "bridge".into(),
            scope: "local".into(),
            ..Default::default()
        }];
        app.reapply_list_filter();
        app
    }

    #[test]
    fn slash_opens_search_and_chars_append() {
        let mut app = app();
        assert!(press(&mut app, KeyCode::Char('/')));
        assert!(app.list_search_open);
        type_str(&mut app, "ng");
        assert_eq!(app.list_filter, "ng");
        // 'q' while typing is text, not quit/clear.
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.list_filter, "ngq");
        assert!(app.running);
    }

    #[test]
    fn backspace_pops() {
        let mut app = app();
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "abc");
        press(&mut app, KeyCode::Backspace);
        assert_eq!(app.list_filter, "ab");
    }

    #[test]
    fn enter_closes_keeping_filter() {
        let mut app = app();
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "nginx");
        press(&mut app, KeyCode::Enter);
        assert!(!app.list_search_open);
        assert_eq!(app.list_filter, "nginx");
        assert_eq!(app.containers.model.items.len(), 1);
    }

    #[test]
    fn esc_clears_and_closes() {
        let mut app = app();
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "nginx");
        press(&mut app, KeyCode::Esc);
        assert!(!app.list_search_open);
        assert_eq!(app.list_filter, "");
        assert_eq!(app.containers.model.items.len(), 2);
    }

    #[test]
    fn ctrl_c_while_filtering_quits_without_appending() {
        let mut app = app();
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "ab");
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.on_key_event(ctrl_c, &mut t).unwrap();
        assert!(!app.running);
        assert_eq!(app.list_filter, "ab");
    }

    #[test]
    fn ctrl_c_outside_search_quits() {
        let mut app = app();
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.on_key_event(ctrl_c, &mut t).unwrap();
        assert!(!app.running);
    }

    #[test]
    fn ctrl_c_quits_with_a_filter_when_quit_is_c() {
        let mut app = app();
        assert!(app.config.keymap.set("quit", KeyCode::Char('c')));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "ab");
        press(&mut app, KeyCode::Enter);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.on_key_event(ctrl_c, &mut t).unwrap();
        assert!(!app.running);
        assert_eq!(app.list_filter, "ab");
    }

    #[test]
    fn q_with_filter_clears_instead_of_quitting() {
        let mut app = app();
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "nginx");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.running);
        assert_eq!(app.list_filter, "");
        assert_eq!(app.containers.model.items.len(), 2);
    }

    #[test]
    fn q_without_filter_quits() {
        let mut app = app();
        assert!(press(&mut app, KeyCode::Char('q')));
        assert!(!app.running);
    }

    #[test]
    fn other_keys_are_not_consumed() {
        let mut app = app();
        assert!(!press(&mut app, KeyCode::Char('j')));
        assert!(app.running);
    }

    #[test]
    fn filter_applies_to_all_lists_case_insensitive_any_column() {
        let mut app = app();
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "NgInX");
        // containers: image column; images: tags; volumes: driver column;
        // networks: no match.
        assert_eq!(app.containers.model.items.len(), 1);
        assert_eq!(app.images.model.items.len(), 1);
        assert_eq!(app.volumes.model.items.len(), 1);
        assert_eq!(app.networks.model.items.len(), 0);
        // Backspacing to empty restores everything.
        for _ in 0..5 {
            press(&mut app, KeyCode::Backspace);
        }
        assert_eq!(app.containers.model.items.len(), 2);
        assert_eq!(app.volumes.model.items.len(), 2);
        assert_eq!(app.networks.model.items.len(), 1);
    }
}
