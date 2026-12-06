# a4s README demo — real shell PTYs, isolated HOME/XDG_STATE_HOME.
# Prereq: just a4s-demo (builds release + wipes .demo-home)
# Create auto-opens the agent view; Ctrl+] is BACK (same chord a4s binds).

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

# new session → frontend shell (Left wraps claude → shell)
Type "c"
Sleep 600ms
Type "frontend"
Sleep 400ms
Tab
Sleep 300ms
Left
Sleep 500ms
Enter
Sleep 1.5s

# agent view: short command, then back to sessions
Type "echo hello from frontend"
Enter
Sleep 1.5s
Ctrl+]
Sleep 1s

# second session → backend shell
Type "c"
Sleep 600ms
Type "backend"
Sleep 400ms
Tab
Sleep 300ms
Left
Sleep 500ms
Enter
Sleep 1.5s

Type "echo hello from backend"
Enter
Sleep 1.5s
Ctrl+]
Sleep 1.5s

# open frontend from the list, then back
Enter
Sleep 1.5s
Ctrl+]
Sleep 800ms

# open backend
Down
Sleep 400ms
Enter
Sleep 1.5s
Ctrl+]
Sleep 1s

Type "q"
Sleep 800ms
