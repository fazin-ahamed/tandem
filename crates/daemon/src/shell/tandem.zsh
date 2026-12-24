# Tandem: reports the checks you run here, never the command itself. In ~/.zshrc:  eval "$(tandem shell zsh)"
# VS Code's own terminals already report theirs.
if [[ $TERM_PROGRAM != vscode ]]; then
  _tandem_preexec() { _tandem_command=$1 }
  _tandem_precmd() {
    local code=$?
    [[ -n $_tandem_command ]] || return 0
    (print -rn -- "$_tandem_command" | tandem ran $code >/dev/null 2>&1 &)
    _tandem_command=
  }
  autoload -Uz add-zsh-hook
  add-zsh-hook preexec _tandem_preexec
  add-zsh-hook precmd _tandem_precmd
fi
