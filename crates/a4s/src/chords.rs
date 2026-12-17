//! Agent-mode key router: in Insert mode every key goes to the agent's PTY
//! except the Normal-mode chord (`Ctrl+Space`) and `Esc` once exited.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::defaults::NORMAL_MODE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppAction {
    Normal,
    Sessions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Agent(KeyEvent),
    App(AppAction),
    Ignore,
}

/// True if `key` is the `Ctrl+Space` chord (including legacy NUL `0x00`).
#[must_use]
pub fn is_normal_chord(key: KeyEvent) -> bool {
    if key.kind != KeyEventKind::Press {
        return false;
    }
    let chord = (key.code, key.modifiers);
    chord == NORMAL_MODE
        || (key.code == KeyCode::Null
            && matches!(
                key.modifiers,
                KeyModifiers::NONE | KeyModifiers::CONTROL
            ))
}

/// 1-based session number from a plain or Ctrl digit key `1..=9`, or `None`.
#[must_use]
pub fn digit_focus(key: KeyEvent) -> Option<usize> {
    if key.kind != KeyEventKind::Press {
        return None;
    }
    let KeyCode::Char(c) = key.code else {
        return None;
    };
    let n = c.to_digit(10).filter(|d| *d >= 1)?;
    let n = usize::try_from(n).ok()?;
    matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::CONTROL)
        .then_some(n)
}

/// Route one key in Agent Insert mode.
///
/// `exited` is true when the focused agent is gone, so Esc has no one to
/// interrupt and goes back to the sessions list instead.
#[must_use]
pub fn route(key: KeyEvent, exited: bool) -> Route {
    if key.kind != KeyEventKind::Press {
        return Route::Ignore;
    }
    if is_normal_chord(key) {
        return Route::App(AppAction::Normal);
    }
    let chord = (key.code, key.modifiers);
    if exited && chord == (KeyCode::Esc, KeyModifiers::NONE) {
        return Route::App(AppAction::Sessions);
    }
    Route::Agent(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }
    fn ctrl(c: char) -> KeyEvent {
        press(KeyCode::Char(c), KeyModifiers::CONTROL)
    }
    fn esc() -> KeyEvent {
        press(KeyCode::Esc, KeyModifiers::NONE)
    }

    #[test]
    fn agent_keys_pass_through() {
        for k in [
            ctrl('c'),
            ctrl('a'),
            ctrl('q'),
            ctrl(']'),
            ctrl('1'),
            ctrl('5'),
            press(KeyCode::Char('['), KeyModifiers::NONE),
            press(KeyCode::Char(']'), KeyModifiers::NONE),
            esc(),
            ctrl('0'),
        ] {
            assert_eq!(route(k, false), Route::Agent(k));
        }
    }

    #[test]
    fn normal_chord_routes_to_normal_mode() {
        assert_eq!(route(ctrl(' '), false), Route::App(AppAction::Normal));
        assert_eq!(
            route(press(KeyCode::Null, KeyModifiers::NONE), false),
            Route::App(AppAction::Normal)
        );
        assert_eq!(
            route(press(KeyCode::Null, KeyModifiers::CONTROL), false),
            Route::App(AppAction::Normal)
        );
        assert!(!is_normal_chord(press(
            KeyCode::Char(' '),
            KeyModifiers::NONE
        )));
    }

    #[test]
    fn esc_goes_back_only_after_exit() {
        assert_eq!(route(esc(), true), Route::App(AppAction::Sessions));
        let shift_esc = press(KeyCode::Esc, KeyModifiers::SHIFT);
        assert_eq!(route(shift_esc, true), Route::Agent(shift_esc));
    }

    #[test]
    fn release_events_ignored() {
        let mut k = ctrl(' ');
        k.kind = KeyEventKind::Release;
        assert_eq!(route(k, false), Route::Ignore);
        assert!(!is_normal_chord(k));
        k.kind = KeyEventKind::Repeat;
        assert_eq!(route(k, false), Route::Ignore);
    }

    #[test]
    fn digit_focus_plain_and_ctrl() {
        assert_eq!(
            digit_focus(press(KeyCode::Char('3'), KeyModifiers::NONE)),
            Some(3)
        );
        assert_eq!(digit_focus(ctrl('3')), Some(3));
        assert_eq!(
            digit_focus(press(KeyCode::Char('0'), KeyModifiers::NONE)),
            None
        );
        assert_eq!(
            digit_focus(press(KeyCode::Char('3'), KeyModifiers::ALT)),
            None
        );
    }
}
