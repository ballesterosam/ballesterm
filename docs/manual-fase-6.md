# Checklist manual — Fase 6 (Pulido)

Lo que no cubren los tests automáticos.

## 1. Soak (6a)

- [ ] `target/release/ballesterm --bench soak --soak-secs 600` termina con `failures: 0` y `growth_pct` < 10.
- [ ] Con `--soak-secs 86400`: `failures: 0` (criterio de cierre de la fase). Cambia de tema a mano varias veces durante la prueba.

## 2. Secure Keyboard Entry (6b)

- [ ] Menú de la app → «Activar teclado seguro»; `ioreg -l -w 0 | grep SecureInput` muestra el PID de ballesterm.
- [ ] «Desactivar teclado seguro» lo quita.
- [ ] Con `secure_keyboard_entry = true` en `config.toml`, arranca activado.

## 3. Kitty keyboard protocol (6c)

- [ ] `kitten show-key -m kitty`: ⌃C, ⌃⇧I, Esc, ⇧Enter, flechas muestran códigos Kitty; soltar teclas se informa (`:3`).
- [ ] `nvim` reciente (con `kitty` activado): ⌃I distinto de Tab, ⌃⏎ y ⇧⏎ mapeables.
- [ ] Fuera de esos programas (zsh normal) nada cambia: acentos, ⌥ como Meta, flechas, ⌃R.
- [ ] Al salir de `kitten show-key` con ⌃C el terminal vuelve al modo normal.
- [ ] Con `kitty_keyboard = false` en `config.toml`, `kitten show-key` no detecta el protocolo.

## 4. Paleta de comandos (6d)

- [ ] ⌘K abre la paleta con todas las acciones y su atajo a la derecha; Esc la cierra.
- [ ] Escribir «nueva pes» deja «Nueva pestaña» arriba; ⏎ la ejecuta y el foco vuelve al terminal.
- [ ] Una acción de panel (dividir) y una de la wiki se ejecutan en la pestaña activa.
- [ ] Escribir un título de nota muestra la nota; ⏎ la abre. Una pestaña abierta aparece como «Pestaña» y ⏎ cambia a ella.
- [ ] Con «Tema: …»: ↑/↓ cambia el tema en vivo; Esc lo deshace; ⏎ lo conserva hasta que se recargue `config.toml`.
- [ ] Con un atajo cambiado en `[keybindings]`, la paleta muestra el nuevo.
