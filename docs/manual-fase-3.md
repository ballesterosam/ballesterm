# Checklist manual — Fase 3

Estado: **completada** (verificación manual hecha por el usuario; los arreglos que salieron están en el commit `79f7aa2`).

Nada de esto se pudo verificar visualmente durante el desarrollo (el entorno no tiene pantalla). Los tests automáticos cubren la lógica; esto cubre el pintado y la interacción. Arranca con `just run` (o `just bundle` y abre el `.app` para la última casilla).

## 1. Integración de shell y bloques (3a, 3b)
- [x] En zsh, bash y fish: ejecutar `true`, `false`, `sh -c 'exit 42'` → los chips muestran ✓, `✗ exit 1`, `✗ exit 42`.
- [x] Con tu `.zshrc` real (oh-my-zsh / powerlevel10k): el prompt se ve igual que en Terminal.app y los bloques se pintan.
- [x] Bloque fallido: tinte rojo suave y borde izquierdo; cápsula con rama git, duración y estado.
- [x] `⌘↑/⌘↓` seleccionan bloques; `⌘⇧C` copia la salida, `⌘⌥C` el comando, `⌘⌥⇧C` ambos; `⌘⇧R` re-ejecuta; `⌘⌥F` pliega; `⌘⌥S` copia como markdown; `⌘⇧⌫` limpia el panel.
- [x] `vim`, `htop`, `tmux`, Claude Code y `ssh host`: se comportan como antes (modo clásico, sin bloques raros).
- [x] Subtítulo de pestaña: muestra la rama git del directorio actual; cambia al hacer `cd` a otro repo.
- [x] `shell.integration = false` en `config.toml`: desaparecen bloques y editor, la terminal sigue funcionando.

## 2. Historial (3c)
- [x] Primera vez: aparece el diálogo de importar el historial de la shell; «Importar» lo trae, «Ahora no» no vuelve a preguntar de inmediato.
- [x] Un comando con espacio inicial o que case con `history.ignore` (`*password*`) no se guarda.

## 3. Editor de entrada (3d)
- [x] Escribir, mover (←→, ⌥←→, ⌃A/⌃E), borrar (⌃W, ⌃K, ⌃U), deshacer/rehacer (⌘Z/⌘⇧Z), seleccionar (⇧←→).
- [x] `⇧⏎` inserta salto de línea; ⏎ ejecuta la línea (también multilínea). Pegar varias líneas no ejecuta nada hasta ⏎.
- [x] Una línea muy larga se ajusta y empuja la pantalla hacia arriba sin romper el prompt ni los bloques.
- [x] ↑/↓: navegan el historial (con texto escrito, filtran por prefijo); Esc/edición salen.
- [x] Texto fantasma gris: → o ⌃F lo aceptan, ⌥→ acepta una palabra.
- [x] `⌃R`: popover difuso, ↑↓ elige, ⏎ inserta, Esc cierra; muestra directorio, antigüedad y ✗ en los fallidos.
- [x] `⌘⇧I` alterna a modo shell (las teclas van al shell: su propio ↑, ⌃R, Tab) y de vuelta.
- [x] ⌃C limpia la línea; ⌃D con la línea vacía cierra el shell; IME (tilde muerta, japonés) compone junto al cursor.
- [x] Latencia al teclear: sin diferencia perceptible con el modo shell.
- [x] Primer token: verde si el comando existe (`git`), rojo si no (`gti ` con espacio detrás), sin color mientras se escribe.

## 4. Completado (3e)
- [x] `git ch` + Tab → menú con `checkout`, `cherry-pick`…; Tab/⇧Tab/↑↓ mueven, ⏎ inserta, Esc cierra.
- [x] `git checkout ` + Tab → ramas y etiquetas del repo; `npm run ` → scripts de `package.json`; `make `/`just ` → objetivos.
- [x] `cd ` + Tab solo directorios; nombres con espacios se escapan; `~/` se expande.
- [x] `ssh ` + Tab → hosts de `~/.ssh/config` y `known_hosts`.
- [x] Un candidato único se inserta directamente; con varios se inserta el prefijo común.
- [x] Una spec propia en `~/.config/ballesterm/completions/specs/mi.toml` (reiniciar la app) aparece.
- [x] `[input] completions = false`: Tab no hace nada en el editor.

## 5. Búsqueda en el panel (3f)
- [x] `⌘F` abre la barra arriba a la derecha; al escribir resalta todas las coincidencias y salta a la más cercana al final.
- [x] ⏎ / `⌘G` siguiente, `⇧⏎` / `⌘⇧G` anterior (con vuelta), el contador «n de m» es correcto, Esc cierra.
- [x] Coincidencias en el historial fuera de pantalla: el panel se desplaza hasta ellas.
- [x] Botones `Aa` (mayúsculas) y `.*` (regex) y atajos `⌘⌥I` / `⌘⌥R`; regex inválida muestra el aviso en rojo.
- [x] Con `seq 1 100000` y búsqueda de «9»: no se congela la interfaz ni el eco de teclas.

## 6. Rendimiento y empaquetado
- [x] `just bench`: sin regresión > 5 % (si marca `startup`, repetir: el ruido entre ejecuciones llega al 20 %; el A/B directo es la referencia).
- [x] Actividad: CPU ≈ 0 % en reposo con el editor abierto y con la barra ⌘F abierta.
- [x] `just bundle` y abrir el `.app`: la integración de shell funciona desde el bundle (los scripts se extraen a `~/Library/Application Support/ballesterm/shell/`).
