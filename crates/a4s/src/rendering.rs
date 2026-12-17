use k9tui::{
    pty::render_terminal,
    theme,
    widgets::{
        hotkey::Hotkey,
        status_line::FOOTER_HEIGHT,
        table::DataTable,
        top_bar::{TOPBAR_HEIGHT, TopBarView},
    },
};
use ratatui::{
    Frame,
    prelude::*,
    widgets::{Block, Borders, Paragraph},
};

use crate::{
    app::{APP_NAME, AgentMode, App, View},
    session::glyph,
};

impl App {
    /// Top bar entries for the most recently focused sessions.
    fn recent_hotkeys(&self) -> Vec<Hotkey> {
        self.mux
            .recent
            .iter()
            .filter_map(|id| {
                let (i, s) = self
                    .mux
                    .sessions_by_id
                    .iter()
                    .enumerate()
                    .find(|(_, s)| s.id == *id)?;
                let glyph = glyph(s.status.status());
                let digit = char::from_digit(u32::try_from(i + 1).ok()?, 10)?;
                Some(Hotkey::new(digit, &format!("{glyph} {}", s.name)))
            })
            .take(usize::from(TOPBAR_HEIGHT - 2))
            .collect()
    }

    fn render_top_bar(&self, frame: &mut Frame, area: Rect, count: usize) {
        let (screen, show_global) = match (self.view, self.agent_mode) {
            (View::Sessions, _) => ("sessions", true),
            (View::Agent, AgentMode::Insert) => ("agent", false),
            (View::Agent, AgentMode::Normal) => ("agent-normal", true),
        };
        let hotkeys = self.config.bar(screen);
        // In Insert mode q goes to the agent; its bar lists only the Normal chord.
        let global = if show_global {
            self.config.bar("global")
        } else {
            Vec::new()
        };
        let recent = self.recent_hotkeys();
        frame.render_widget(
            TopBarView {
                summary: &format!("Sessions: {count}"),
                recent_hotkeys: &recent,
                hotkeys: &hotkeys,
                global_hotkeys: &global,
                app_name: APP_NAME,
                build_info: Some(self.build_info.clone()),
            },
            area,
        );
    }

    fn render_agent(&mut self, frame: &mut Frame, area: Rect) -> bool {
        let mode = self.agent_mode;
        let Some(s) = (match (self.view, self.mux.focused) {
            (View::Agent, Some(id)) => self.session_mut(id),
            _ => None,
        }) else {
            return false;
        };
        let scrollback = s
            .pty
            .as_ref()
            .map_or(0, |p| p.screen().screen().scrollback());
        let (title, border_style, show_cursor) = match mode {
            AgentMode::Insert => (
                format!(" {} · {} [INSERT] ", s.name, s.agent.name),
                theme::border(),
                scrollback == 0,
            ),
            AgentMode::Normal => {
                let tag = if scrollback > 0 {
                    format!("NORMAL · ↑{scrollback}")
                } else {
                    "NORMAL".to_string()
                };
                (
                    format!(" {} · {} [{tag}] ", s.name, s.agent.name),
                    theme::warning(),
                    false,
                )
            }
        };
        let block = Block::bordered()
            .border_style(border_style)
            .title(title)
            .title_alignment(Alignment::Center);
        // The focused session is the only one on screen.
        render_terminal(
            frame,
            area,
            block,
            s.pty.as_mut(),
            show_cursor,
            "session exited",
            theme::muted(),
        );
        true
    }

    pub fn render(&mut self, frame: &mut Frame) {
        theme::paint_background(frame);
        let top_h = if self.fullscreen { 0 } else { TOPBAR_HEIGHT };
        let layout = Layout::vertical([
            Constraint::Length(top_h),
            Constraint::Min(0),
            Constraint::Length(FOOTER_HEIGHT),
        ])
        .split(frame.area());
        let top_area = layout.first().copied().unwrap_or_default();
        let content_area = layout.get(1).copied().unwrap_or_default();
        let footer_area = layout.get(2).copied().unwrap_or_default();

        // Read the sessions, not the table: the table is stale outside the sessions view.
        let n = self.mux.sessions_by_id.len();
        if !self.fullscreen {
            self.render_top_bar(frame, top_area, n);
        }

        if !self.render_agent(frame, content_area) {
            let block = Block::new()
                .borders(Borders::ALL)
                .border_style(theme::border())
                .title(format!(" Sessions [{n}] "))
                .title_alignment(Alignment::Center);
            let inner = block.inner(content_area);
            frame.render_widget(block, content_area);
            if n == 0 {
                Paragraph::new("No sessions — press n to create one")
                    .style(theme::muted())
                    .alignment(Alignment::Center)
                    .render(inner, frame.buffer_mut());
            } else {
                frame.render_stateful_widget(
                    DataTable::default(),
                    inner,
                    &mut self.sessions,
                );
            }
        }

        frame.render_widget(self.status_line.clone(), footer_area);

        if let Some(modal) = &self.new_modal {
            frame.render_widget(modal, frame.area());
        }
        if let Some(dialog) = self.confirm_dialog.clone() {
            frame.render_widget(dialog, frame.area());
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]

    use core::fmt::Write as _;
    #[cfg(unix)]
    use std::env::temp_dir;
    use std::time::{Instant, SystemTime};

    #[cfg(unix)]
    use k9tui::pty::fit_pty;
    use ratatui::{Terminal, backend::TestBackend, buffer::Cell};

    use super::*;
    use crate::{agent::AgentProfile, session::Session, status::StatusTracker};

    #[test]
    fn empty_sessions_view_shows_hint() {
        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let out: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(Cell::symbol)
            .collect();
        assert!(out.contains("No sessions"));
    }

    static SLEEP: AgentProfile = AgentProfile {
        name: "test-sleep",
        command: &["/bin/sh", "-c", "sleep 30"],
        resume: None,
        blocked: &[],
        working: &[],
    };

    fn dump(terminal: &Terminal<TestBackend>) -> String {
        let w = usize::from(terminal.backend().buffer().area.width);
        let mut text = String::new();
        for row in terminal.backend().buffer().content().chunks(w) {
            let line: String = row.iter().map(Cell::symbol).collect();
            writeln!(text, "{}", line.trim_end()).unwrap();
        }
        text
    }

    // PTY spawn needs `/bin/sh`; Windows smoke has none.
    #[cfg(unix)]
    #[test]
    fn zero_area_does_not_resize() {
        let mut app = App::new();
        app.create_session("one", &SLEEP, &temp_dir());
        let pty = app.mux.sessions_by_id[0].pty.as_mut().unwrap();
        let before = pty.screen().screen().size();
        assert!(!fit_pty(pty, Rect::new(0, 0, 0, 5)));
        assert!(!fit_pty(pty, Rect::new(0, 0, 5, 0)));
        assert_eq!(pty.screen().screen().size(), before);
        assert!(fit_pty(pty, Rect::new(0, 0, 30, 7)));
        assert_eq!(pty.screen().screen().size(), (7, 30));
        assert!(
            !fit_pty(pty, Rect::new(0, 0, 30, 7)),
            "same size is a no-op"
        );
        // A frame too short for any content must not panic or resize.
        let mut terminal = Terminal::new(TestBackend::new(100, 3)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let pty = app.mux.sessions_by_id[0].pty.as_ref().unwrap();
        assert_eq!(pty.screen().screen().size(), (7, 30));
    }

    // PTY spawn needs `/bin/sh`; Windows smoke has none.
    #[cfg(unix)]
    #[test]
    fn agent_view_renders() {
        let mut app = App::new();
        app.build_info = String::new();
        app.create_session("one", &SLEEP, &temp_dir());
        let mut terminal = Terminal::new(TestBackend::new(60, 16)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        app.mux.sessions_by_id[0]
            .pty
            .as_ref()
            .unwrap()
            .screen()
            .process(b"hello \x1b[1;31mred\x1b[0m\r\nsecond line");
        terminal.draw(|f| app.render(f)).unwrap();
        insta::assert_snapshot!(dump(&terminal));
    }

    #[cfg(unix)]
    #[test]
    fn normal_mode_renders_indicator_and_scrollback() {
        let mut app = App::new();
        app.build_info = String::new();
        app.create_session("one", &SLEEP, &temp_dir());
        app.agent_mode = AgentMode::Normal;
        let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let text = dump(&terminal);
        assert!(text.contains("[NORMAL]"), "{text}");

        let pty = app.mux.sessions_by_id[0].pty.as_mut().unwrap();
        let mut lines = String::new();
        for i in 1..=30 {
            let _ = writeln!(lines, "line-{i}");
        }
        pty.screen().process(lines.as_bytes());
        pty.screen().screen_mut().set_scrollback(4);
        terminal.draw(|f| app.render(f)).unwrap();
        let text = dump(&terminal);
        assert!(text.contains("[NORMAL · ↑4]"), "{text}");
    }

    #[test]
    fn top_bar_shows_recent_sessions() {
        let mut app = App::new();
        app.build_info = String::new();
        for (i, name) in ["alpha", "beta", "gamma"].into_iter().enumerate() {
            app.mux.sessions_by_id.push(Session {
                id: i as u64 + 1,
                name: name.into(),
                agent: &SLEEP,
                dir: "/w".into(),
                pty: None,
                status: StatusTracker::new(Instant::now()),
                created: SystemTime::UNIX_EPOCH,
                repo: None,
            });
        }
        app.mux.sessions_by_id[2]
            .status
            .exited(1, SystemTime::UNIX_EPOCH);
        app.focus_session(1);
        app.focus_session(3);
        app.view = View::Sessions;
        app.refresh_table_at(SystemTime::UNIX_EPOCH);
        let mut terminal = Terminal::new(TestBackend::new(110, 12)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        insta::assert_snapshot!(dump(&terminal));
    }
}
