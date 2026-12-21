# Tandem: reports the checks you run here, never the command itself. In ~/.config/fish/config.fish:
#   tandem shell fish | source
# VS Code's own terminals already report theirs.
if test "$TERM_PROGRAM" != vscode
    function _tandem_ran --on-event fish_postexec
        set -l code $status
        printf %s "$argv[1]" | tandem ran $code >/dev/null 2>&1 &
        disown 2>/dev/null
    end
end
