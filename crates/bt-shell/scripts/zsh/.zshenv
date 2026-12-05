# ballesterm: carga el .zshenv del usuario con su ZDOTDIR y vuelve al nuestro.
_bt_zdot=${BALLESTERM_ORIG_ZDOTDIR:-$HOME}
ZDOTDIR=$_bt_zdot
[[ -r $_bt_zdot/.zshenv ]] && source $_bt_zdot/.zshenv
ZDOTDIR=$BALLESTERM_ZDOTDIR
unset _bt_zdot
