_bt_zdot=${BALLESTERM_ORIG_ZDOTDIR:-$HOME}
ZDOTDIR=$_bt_zdot
[[ -r $_bt_zdot/.zprofile ]] && source $_bt_zdot/.zprofile
ZDOTDIR=$BALLESTERM_ZDOTDIR
unset _bt_zdot
