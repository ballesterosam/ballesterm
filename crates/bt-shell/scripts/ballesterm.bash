# Integración de ballesterm para bash >= 3.2 (OSC 133 / 633 / 7). Idempotente.
case $- in *i*) ;; *) return 0 ;; esac
[ -n "$BALLESTERM_SHELL_INTEGRATION_LOADED" ] && return 0
BALLESTERM_SHELL_INTEGRATION_LOADED=1
_bt_status=0
_bt_ran=0
_bt_ready=0
_bt_aliases_dirty=1

_bt_osc() { builtin printf '\e]%s\a' "$1"; }

_bt_cwd_osc() {
  local p=${PWD//%/%25}
  p=${p// /%20}
  _bt_osc "7;file://${HOSTNAME}${p}"
}

# Alias, funciones públicas y builtins, separados por comas (sin procesos externos).
_bt_emit_aliases() {
  local n names=
  while IFS= read -r n; do
    case $n in _*|'') ;; *) names="$names$n," ;; esac
  done < <(compgen -a; compgen -A function; compgen -b)
  _bt_osc "633;P;Aliases=${names%,}"
}

# Primero en PROMPT_COMMAND.
_bt_prompt_first() {
  _bt_status=$?
  _bt_ready=0
  if [ "$_bt_ran" = 1 ]; then
    _bt_osc "133;D;${_bt_status}"
    _bt_ran=0
  fi
  return $_bt_status
}

# Último en PROMPT_COMMAND.
_bt_prompt_last() {
  local s=$?
  _bt_cwd_osc
  if [ "$_bt_aliases_dirty" = 1 ]; then _bt_aliases_dirty=0; _bt_emit_aliases; fi
  case $PS1 in
    *'133;B'*) ;;
    *) PS1='\[\e]133;A\a\]'"$PS1"'\[\e]133;B\a\]' ;;
  esac
  _bt_ready=1
  return $s
}

# DEBUG trap: el primer comando tras el prompt es el "preexec".
_bt_debug() {
  [ "$_bt_ready" = 1 ] || return 0
  case $BASH_COMMAND in _bt_*) return 0 ;; esac
  _bt_ready=0
  local c
  c=$(HISTTIMEFORMAT= builtin history 1 2>/dev/null)
  c=${c#"${c%%[![:space:]]*}"}   # espacios iniciales
  c=${c#*[0-9]}                   # número de historial
  c=${c#"${c%%[![:space:]]*}"}
  [ -n "$c" ] || c=$BASH_COMMAND
  c=${c//\\/\\\\}
  c=${c//$'\n'/\\x0a}
  c=${c//;/\\x3b}
  _bt_osc "633;E;${c}"
  _bt_osc "133;C"
  _bt_ran=1
  case $BASH_COMMAND in alias\ *|unalias\ *|function\ *|source\ *|.\ *|*\(\)*) _bt_aliases_dirty=1 ;; esac
  return 0
}

# Encadena con un DEBUG trap previo, si lo hubiera.
_bt_prev_debug=$(trap -p DEBUG)
if [ -n "$_bt_prev_debug" ]; then
  _bt_prev_debug=${_bt_prev_debug#trap -- \'}
  _bt_prev_debug=${_bt_prev_debug%\' DEBUG}
  eval "_bt_user_debug() { $_bt_prev_debug; }"
  trap '_bt_debug; _bt_user_debug' DEBUG
else
  trap '_bt_debug' DEBUG
fi
unset _bt_prev_debug

# PROMPT_COMMAND puede ser cadena o (bash 5.1) array.
if [ "${BASH_VERSINFO[0]}" -ge 5 ] && [ "${BASH_VERSINFO[1]}" -ge 1 ] && declare -p PROMPT_COMMAND 2>/dev/null | command grep -q '^declare -a'; then
  PROMPT_COMMAND=(_bt_prompt_first "${PROMPT_COMMAND[@]}" _bt_prompt_last)
else
  PROMPT_COMMAND="_bt_prompt_first${PROMPT_COMMAND:+;$PROMPT_COMMAND};_bt_prompt_last"
fi
