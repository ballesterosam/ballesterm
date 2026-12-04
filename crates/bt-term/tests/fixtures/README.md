# Fixtures de sesiones PTY

Sesiones grabadas con `bt-record` (80×24) que `tests/snapshots.rs` reproduce contra `Term`.
Si cambia la emulación, revisa los snapshots con `cargo insta review`.

Para regrabarlas (desde la raíz del repo, con `cargo build --release -p bt-term --bin bt-record`):

```sh
R=target/release/bt-record F=crates/bt-term/tests/fixtures
$R $F/ls-color.rec --duration 800 -- /bin/sh -c 'CLICOLOR_FORCE=1 ls -lG /usr; printf "\033[0m"'
$R $F/vim.rec --duration 1500 -- /usr/bin/vim -N -u NONE -i NONE -c 'syntax on' -c 'set number' -c 'set background=dark' -c 'set laststatus=2' $F/sample.rs
$R $F/htop.rec --duration 2500 -- htop -u nobody -d 50
$R $F/tmux.rec --duration 2000 --input '1000:echo ballesterm\r' -- tmux -L btrec -f /dev/null new-session -s rec /bin/sh \; set -g status-right "" \; split-window -h /bin/sh \; split-window -v /bin/sh \; select-pane -t 0
tmux -L btrec kill-server
```

`unicode.rec` se genera con `printf` (anchos dobles, combinantes, cajas, subrayados, truecolor y OSC 8).
La grabación de Claude Code se añade a mano con `--input MS:TEXTO` para guiar la sesión.
