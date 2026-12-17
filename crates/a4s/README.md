# a4s

Part of [t7s](https://github.com/robertazzopardi/t7s). k9s-style TUI for running CLI coding agents side by side on [Ratatui](https://ratatui.rs) / [k9tui](https://crates.io/crates/k9tui).

![a4s](https://raw.githubusercontent.com/robertazzopardi/t7s/main/crates/a4s/demo.gif)

```sh
just a4s-demo   # vhs + real shell PTYs; isolated HOME, nothing real is touched
```

## Features

- Run several CLI coding agents (Claude Code, Codex, a shell, ...) at once, each in its own PTY.
- Sessions table with live status: working, blocked, done, idle or exited.
- Full-screen agent view with Vim-style Insert and Normal modes; in Insert mode every key except `Ctrl+Space` goes straight to the agent.
- Status from agent hooks (`a4s notify`), with output-based detection as a fallback.
- A bell when a background session becomes blocked.
- Sessions are remembered between runs and can be restarted (resumed where the agent supports it).

## Usage

```sh
cargo install a4s --locked && a4s
# or: cargo run -p a4s
```

## Hotkeys

### Sessions view

| Key | Action |
| --- | --- |
| `j` / `k` / `↑` / `↓` | Move selection |
| `g` / `G` | Jump to top / bottom |
| `Enter` / `l` | Open the selected session |
| `n` | New session |
| `x` | Kill the selected session (asks first) |
| `d` | Kill and delete the selected session (asks first) |
| `r` | Restart the selected session and open it |
| `[` / `H` / `]` / `L` | Open previous / next session |
| `1`-`9` | Open session N |
| `f` | Toggle fullscreen (hide top bar) |
| `q` / `Ctrl+c` | Quit |

### Agent view

The agent view has two modes, shown in the border title (`[INSERT]` or `[NORMAL]`):

- **Insert mode** (default when opening a running session): keys go straight to the agent, including `Esc`, `[`/`]`, `q`, and `Ctrl+c`. Press `Ctrl+Space` to enter Normal mode (or `Esc` once the agent has exited to return to Sessions).
- **Normal mode** (also entered when inspecting an exited session):

| Key | Action |
| --- | --- |
| `i` / `a` / `Enter` / `Ctrl+Space` | Back to Insert mode (snaps to live screen) |
| `Esc` / `h` | Back to the sessions view |
| `k` / `j` | Scroll back / down 1 line |
| `Ctrl+u` / `Ctrl+d` | Scroll back / down half a page |
| `PageUp` / `PageDown` / `Ctrl+b` / `Ctrl+f` | Scroll back / down a full page |
| `g` / `G` | Scroll to top of scrollback / live screen |
| `[` / `H` / `]` / `L` | Previous / next session (stays in Normal mode) |
| `1`-`9` | Jump to session N |
| `n` / `x` / `d` / `r` | New / kill / delete / restart session |
| `f` | Toggle fullscreen |
| `q` / `Ctrl+c` | Quit a4s |

### Confirm dialogs & New session modal

- **Confirm dialogs**: `y` confirms immediately, `n` or `Esc` cancels, `h`/`l`/`←`/`→`/`Tab` toggles Yes/No.
- **New session modal**: `Tab`/`Ctrl+j`/`↓` and `Shift+Tab`/`Ctrl+k`/`↑` move between fields, `h`/`l`/`←`/`→` cycle Agent (`j`/`k` also move off Agent), and leaving Name blank auto-names from the agent (`claude`, `claude-2`, ...).

Quitting while an agent is working asks first. Quitting stops every agent.

## Agent hooks

a4s sets `A4S_SOCKET` and `A4S_SESSION_ID` in every agent's environment. An agent hook can report its state with:

```sh
a4s notify working   # or: blocked, done
```

Outside a4s (no `A4S_SOCKET`) the command does nothing and exits 0, so hooks are safe to leave on. Unix only.

Claude Code example (`~/.claude/settings.json`):

```json
{
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "a4s notify working" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "a4s notify blocked" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "a4s notify done" }] }]
  }
}
```

## Saved sessions

Sessions are saved on every change and loaded at startup:

- Sessions inside a git repo go to `<repo>/.a4s/sessions.toml`, and `/.a4s/` is added to the repo's `.git/info/exclude`.
- Other sessions go to `$XDG_STATE_HOME/a4s/sessions.toml` (default `~/.local/state/a4s/sessions.toml`).

Two a4s instances running at once overwrite each other's session records.
