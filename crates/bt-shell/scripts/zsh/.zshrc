_bt_zdot=${BALLESTERM_ORIG_ZDOTDIR:-$HOME}
ZDOTDIR=$_bt_zdot
[[ -r $_bt_zdot/.zshrc ]] && source $_bt_zdot/.zshrc
# A partir de aquí ZDOTDIR es el del usuario (así lee su .zlogin).
if [[ -n $BALLESTERM_ORIG_ZDOTDIR ]]; then ZDOTDIR=$BALLESTERM_ORIG_ZDOTDIR; else unset ZDOTDIR; fi
unset _bt_zdot
[[ -r $BALLESTERM_ZDOTDIR/ballesterm.zsh ]] && source $BALLESTERM_ZDOTDIR/ballesterm.zsh
