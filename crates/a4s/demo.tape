# a4s README demo — real shell PTYs, isolated HOME/XDG_STATE_HOME.
# Prereq: just a4s-demo (builds release + wipes .demo-home)
# Create auto-opens the agent view; Ctrl+Space enters Normal mode, Esc returns to Sessions.
# Table-heavy: linger on Sessions so VHS keeps the cyan selection bar in the palette.

Output demo.gif

Set Shell "bash"
Set Width 1400
Set Height 900
Set Theme "Catppuccin Mocha"
Set FontSize 16
Set Padding 24
Set TypingSpeed 35ms
Set Framerate 24

Hide
Type "PS1='a4s $ '"
Enter
Type "clear"
Enter
Type "./demo/run.sh"
Enter
Sleep 2s
Show

# empty sessions list (house style linger, like c8s/p7s)
Sleep 1.5s

# new session → frontend shell (Left wraps claude → shell)
Type "n"
Sleep 500ms
Type "frontend"
Sleep 300ms
Tab
Sleep 200ms
Left
Sleep 400ms
Enter
Sleep 500ms

# brief echo in agent, then back to list
Type "echo hello from frontend"
Enter
Sleep 500ms
Ctrl+Space
Sleep 150ms
Escape

# show selection bar with 1 row before second create
Sleep 1.5s

# second session → backend shell
Type "n"
Sleep 500ms
Type "backend"
Sleep 300ms
Tab
Sleep 200ms
Left
Sleep 400ms
Enter
Sleep 500ms

Type "echo hello from backend"
Enter
Sleep 500ms
Ctrl+Space
Sleep 150ms
Escape

# linger on Sessions [2] so cyan selection dominates the GIF palette
Sleep 4.5s
Down
Sleep 1.2s
Up
Sleep 1.2s
Down
Sleep 800ms

# brief open, back, quit
Enter
Sleep 600ms
Ctrl+Space
Sleep 150ms
Escape
Sleep 800ms

Type "q"
Sleep 800ms
