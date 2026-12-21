# Tandem: reports the checks you run here, never the command itself. In ~/.bashrc, after anything else that sets
# PROMPT_COMMAND:  eval "$(tandem shell bash)"
# VS Code's own terminals already report theirs. PS0 needs bash 4.4.
if [[ $TERM_PROGRAM != vscode && ${BASH_VERSINFO[0]}${BASH_VERSINFO[1]} -ge 44 && $PROMPT_COMMAND != *_tandem_prompt* ]]; then
  _tandem_ran=0
  _tandem_prompt() {
    local code=$? line
    if ((_tandem_ran)); then
      _tandem_ran=0
      line=$(HISTTIMEFORMAT= history 1)
      # Without the number in front. A command history leaves out, as one after a space, isn't there to read.
      [[ $line =~ ^\ *[0-9]+\*?\ +(.*)$ ]] &&
        (printf %s "${BASH_REMATCH[1]}" | tandem ran $code >/dev/null 2>&1 &)
    fi
    return $code
  }
  # Set just before a command runs, so an empty line doesn't report the last one again.
  PS0+='${_tandem_ran:$((_tandem_ran=1,0)):0}'
  PROMPT_COMMAND="_tandem_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
fi
