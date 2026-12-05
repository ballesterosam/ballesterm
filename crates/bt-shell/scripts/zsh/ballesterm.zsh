# Integración de ballesterm para zsh (OSC 133 / 633 / 7). Idempotente.
[[ -o interactive ]] || return 0
[[ -n $BALLESTERM_SHELL_INTEGRATION_LOADED ]] && return 0
typeset -g BALLESTERM_SHELL_INTEGRATION_LOADED=1
typeset -g _bt_status=0 _bt_ran=0 _bt_aliases_dirty=1

_bt_osc() { builtin printf '\e]%s\a' "$1" }

_bt_cwd_osc() {
  local p=${PWD//\%/%25}
  p=${p// /%20}
  _bt_osc "7;file://${HOST}${p}"
}

# Alias, funciones públicas y builtins, separados por comas (sin procesos externos).
_bt_emit_aliases() {
  local -a n
  n=(${(k)aliases} ${(k)functions:#_*} ${(k)builtins})
  _bt_osc "633;P;Aliases=${(j:,:)n}"
}

# Primero en precmd: captura $? y cierra el bloque anterior.
_bt_precmd_first() {
  _bt_status=$?
  if (( _bt_ran )); then
    _bt_osc "133;D;${_bt_status}"
    _bt_ran=0
  fi
  return $_bt_status
}

# Último en precmd: marca el prompt (A/B) y publica cwd.
_bt_precmd_last() {
  local s=$?
  _bt_cwd_osc
  # A justo antes de pintar el prompt; B lo emite zle-line-init (no se toca PS1: p10k lo regenera).
  _bt_osc "133;A"
  return $s
}

_bt_preexec() {
  local c=${1//\\/\\\\}
  c=${c//$'\n'/\\x0a}
  c=${c//;/\\x3b}
  _bt_osc "633;E;${c}"
  _bt_osc "133;C"
  _bt_ran=1
  case $1 in
    alias\ *|unalias\ *|function\ *|source\ *|.\ *|*\(\)*) _bt_aliases_dirty=1 ;;
  esac
}

_bt_zle_line_init() {
  _bt_osc "133;B"
  if (( _bt_aliases_dirty )); then _bt_aliases_dirty=0; _bt_emit_aliases; fi
  (( $+widgets[_bt_orig_lineinit] )) && zle _bt_orig_lineinit
  return 0
}
(( $+widgets[zle-line-init] )) && zle -A zle-line-init _bt_orig_lineinit
zle -N zle-line-init _bt_zle_line_init

autoload -Uz add-zsh-hook
precmd_functions=(_bt_precmd_first ${precmd_functions:#_bt_precmd_first})
add-zsh-hook precmd _bt_precmd_last
add-zsh-hook preexec _bt_preexec
