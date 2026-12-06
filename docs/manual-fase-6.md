# Checklist manual — Fase 6 (Pulido)

Lo que no cubren los tests automáticos.

## 1. Soak (6a)

- [ ] `target/release/ballesterm --bench soak --soak-secs 600` termina con `failures: 0` y `growth_pct` < 10 (5 min medidos: 3,3 %).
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
- [ ] Escribir en la paleta (p. ej. «too») nunca cambia el tema; solo ↑/↓ sobre una fila «Tema: …» lo previsualiza.
- [ ] Con «Tema: …»: ↑/↓ cambia el tema en vivo; Esc lo deshace; ⏎ lo conserva hasta que se recargue `config.toml`.
- [ ] Con un atajo cambiado en `[keybindings]`, la paleta muestra el nuevo.

## 5. Previsualización de archivos (6e)

- [ ] `ls`, `cargo build` con un error o `git status` en un proyecto: pasar el ratón 350 ms sobre `src/main.rs` abre un popover con nombre, tipo, líneas, tamaño, antigüedad, directorio y contenido con números de línea.
- [ ] Con `src/main.rs:42:7` el popover se centra en la línea 42 y la resalta.
- [ ] Sobre un directorio muestra las primeras 30 entradas; sobre un binario o un PNG, solo metadatos.
- [ ] El popover se va al mover el ratón fuera, al escribir o al hacer scroll; en `vim`/`htop` no aparece.
- [ ] ⌘ pulsado subraya rutas que existen (y URLs) y no las que no existen; ⌘+clic abre la ruta con la app por defecto.
- [ ] Con `[editor] open_command = "code -g {path}:{line}"` ⌘+clic en `src/main.rs:42` abre VS Code en la línea 42 (también con rutas con espacios).
- [ ] ⌘+clic en una URL de la salida la abre en el navegador.

## 6. Imágenes en notas (6f)

- [ ] Una nota con `![captura](img/a.png)` muestra la imagen, nítida y al ancho de la nota; con una ruta con espacios (`%20`) también.
- [ ] Una nota con 20 capturas grandes se desplaza con fluidez y sin saltos al cargar; Activity Monitor no pasa de +100 MB sobre la nota sin imágenes.
- [ ] Una imagen que no existe o corrupta muestra «No se pudo cargar la imagen».
- [ ] `![x](https://…)` muestra «Imagen remota (no se descarga)» y no hay tráfico de red.
- [ ] Al pasar el ratón sobre la ruta de un PNG en la salida del terminal, el popover enseña una miniatura.
- [ ] Cambiar el tema o el tamaño de letra con imágenes abiertas no las rompe.

## 7. Accesibilidad (6g)

- [ ] Con «Reducir movimiento» activado en Ajustes del Sistema (reabre la app): el trackpad desplaza por líneas enteras, el cursor no parpadea y la campana no destella. Con `appearance.reduce_motion = "off"` vuelve el scroll suave.
- [ ] En un tema claro (Catppuccin Latte, Solarized Light) y uno oscuro, el texto atenuado (subtítulos, rutas, atajos) se lee sin esfuerzo y los avisos/éxitos son legibles.
- [ ] VoiceOver (⌘F5): al enfocar la ventana anuncia «Terminal: …» como área de texto; con VO+↓ lee el contenido visible del terminal (cambiar de pestaña cambia el texto).
- [ ] Con VoiceOver activo, escribir y que salga salida no bloquea ni cuelga la app (comprobar que el proveedor no entra en conflicto con el dibujado).
- [ ] Los campos de texto (⌘K, ⌘P, renombrar) muestran el borde de acento al tener el foco.

## 8. Ratón (copiar al seleccionar y pegar con el botón central)

- [ ] Seleccionar texto (arrastrar, doble o triple clic) lo copia al portapapeles sin ⌘C (`terminal.copy_on_select`, activo por defecto).
- [ ] Clic con el botón central pega el portapapeles en el panel (con confirmación si son varias líneas y el programa no admite bracketed paste). En apps con ratón (vim, htop) el clic central va a la app; con ⇧ pulsado se pega.
- [ ] Triple clic en una línea y pegar (⌘V o botón central) en el prompt: no queda ningún salto de línea invisible; ⌫ borra el texto pegado carácter a carácter.
- [ ] Seleccionar con el ratón arrastrando un poco más allá del final de una palabra o línea, copiar y pegar: ⌫ borra el texto pegado carácter a carácter (no hay espacios finales invisibles).
- [ ] La sugerencia del editor (texto fantasma tras lo escrito) se ve claramente más tenue que el texto escrito, en un tema claro y en uno oscuro.
