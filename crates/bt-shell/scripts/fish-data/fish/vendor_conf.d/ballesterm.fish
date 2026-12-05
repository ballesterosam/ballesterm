# Integración de ballesterm para fish (OSC 133 / 633 / 7). Idempotente.
status is-interactive; or exit 0
set -q BALLESTERM_SHELL_INTEGRATION_LOADED; and exit 0
set -g BALLESTERM_SHELL_INTEGRATION_LOADED 1
set -g _bt_ran 0
set -g _bt_aliases_dirty 1
# fish >= 4 ya emite OSC 133 (A/B/C/D) y OSC 7 por sí mismo: duplicarlas rompería los bloques.
# Entonces solo se añaden 633;E (texto del comando) y 633;P (alias y funciones).
set -g _bt_native 0
string match -qr '^[4-9]' -- $version; and set -g _bt_native 1

function _bt_osc
    printf '\e]%s\a' $argv[1]
end

function _bt_emit_aliases
    set -l names (begin; builtin -n; functions -n; alias | string replace -r '^alias (\S+) .*' '$1'; end | string match -rv '^_')
    _bt_osc "633;P;Aliases="(string join , -- $names)
end

function _bt_wrap_prompt
    functions -q fish_prompt; or return
    functions -q _bt_orig_fish_prompt; and return
    functions -c fish_prompt _bt_orig_fish_prompt
    function fish_prompt
        set -l s $status
        printf '\e]133;A\a'
        # Restaura $status para el prompt original.
        test $s -eq 0; and true; or false
        _bt_orig_fish_prompt
        printf '\e]133;B\a'
    end
end

function _bt_on_prompt --on-event fish_prompt
    set -l s $status
    if test $_bt_native = 1
        if test $_bt_aliases_dirty = 1
            set -g _bt_aliases_dirty 0
            _bt_emit_aliases
        end
        return
    end
    if test $_bt_ran = 1
        _bt_osc "133;D;$_bt_last_status"
        set -g _bt_ran 0
    end
    _bt_osc "7;file://$hostname"(string replace -a '%' '%25' -- $PWD | string replace -a ' ' '%20')
    if test $_bt_aliases_dirty = 1
        set -g _bt_aliases_dirty 0
        _bt_emit_aliases
    end
    _bt_wrap_prompt
end

function _bt_on_preexec --on-event fish_preexec
    set -l c (string replace -a '\\' '\\\\' -- $argv[1] | string replace -a \n '\\x0a' | string replace -a ';' '\\x3b' | string join '\\x0a')
    _bt_osc "633;E;$c"
    if test $_bt_native = 0
        _bt_osc "133;C"
        set -g _bt_ran 1
    end
    if string match -qr '^(alias|abbr|function|source|\.) ' -- $argv[1]
        set -g _bt_aliases_dirty 1
    end
end

function _bt_on_postexec --on-event fish_postexec
    set -g _bt_last_status $status
end
