# Checklist manual — Fase 4

Nada de esto se ha podido verificar visualmente (el entorno de desarrollo no tiene pantalla). Los tests automáticos cubren la lógica; esto cubre el pintado, las integraciones con los agentes reales y macOS. Compila con `just bundle` (o `just run`, que compila también el auxiliar y el hook).

## 1. Auxiliar y hook (4a)
- [ ] Al arrancar hay un proceso `ballesterm-helper` (Monitor de Actividad). `kill -9` sobre él: reaparece con otro pid en ~1 s y la terminal ni se entera.
- [ ] Cerrar la app con ⌘Q: el auxiliar desaparece. `kill -9` a la app: el auxiliar también desaparece (EOF).
- [ ] `ls $TMPDIR/ballesterm-$UID/` muestra `hooks.sock` (permisos del directorio `drwx------`).
- [ ] Dentro de un panel: `ballesterm-hook generic --state working --message hola` → sale al instante, sin salida, código 0. Fuera de ballesterm (otra terminal) no hace nada.
- [ ] `scripts/check-hook.sh`: tamaño < 1 MB y mediana < 5 ms.

## 2. Panel de Agentes (4b)
- [ ] `⇧⌘A` abre la barra derecha con el foco en ella; otra vez la cierra y el foco vuelve al terminal. Estado vacío: «No agents running» y el enlace «Install agent integrations…».
- [ ] «Install agent integrations…»: el diálogo lista los ficheros y el diff; al aceptar aparece un toast con los agentes instalados; `~/.claude/settings.json`, `~/.codex/config.toml`, `~/.config/opencode/plugin/ballesterm.js` y `~/.gemini/config/hooks.json` contienen las entradas. Repetirlo: «Nada que cambiar». «Remove integrations» las quita y deja el resto del fichero igual (hay copia `*.ballesterm.bak`).
- [ ] **Claude Code** en un panel: al enviar un mensaje → Working con el paso (`Read …`, `Bash …`); al pedir un permiso → Needs permission (llave); al terminar → Done y a los ~2 s «Waiting for your message»; al salir (`/exit`) → Exited y desaparece a los 60 s.
- [ ] **Codex**: al terminar un turno aparece Done → Waiting. (Codex no avisa de que empieza a trabajar: el estado Working depende del título del panel.)
- [ ] **OpenCode** (tras instalar el plugin y reiniciarlo): Working al actuar, Done/Waiting al quedar inactivo, permiso → Needs permission.
- [ ] **Antigravity**: con `/hooks` dentro de la TUI se ve el hook `ballesterm`; Working al trabajar, Done al parar. Comprobar el nombre real del ejecutable (`antigravity`/`agy`) y que el `matcher` `.*` de `PreToolUse` se acepta (si no, solo falta el paso).
- [ ] **Grok** (sin hooks): con la sección abierta aparece una fila por proceso; Working mientras el título lleva un spinner.
- [ ] Sin la integración instalada, Claude Code abierto aparece igualmente (descubierto por proceso) y pasa a la fila con hooks al llegar el primer hook (no se duplica).
- [ ] Orden: primero los que esperan, luego los que trabajan, luego los terminados. Cabecera: «Agents · N working» o «· N waiting».
- [ ] `↑↓` elige, `⏎` va a la sesión (enfoca ventana, pestaña y panel, también en otra ventana), `s` y `▢` paran: SIGINT; repetido en < 3 s, SIGTERM. `esc` vuelve al terminal.
- [ ] `⌘⇧J` salta al agente que más tiempo lleva esperando.
- [ ] Cerrar el panel o la pestaña de un agente: su fila pasa a Exited.
- [ ] Con el panel cerrado y sin agentes: CPU del auxiliar 0,0 % en Monitor de Actividad (y del principal ≈ 0 % en reposo).
- [ ] Matar el auxiliar con el panel abierto: aparece «Helper restarting…», las filas se vacían y vuelven al siguiente hook.
- [ ] Idioma en/es: textos del panel y del diálogo de instalación.

## 3. Panel de Puertos (4c)
- [ ] `⇧⌘L` abre Puertos con el foco; otra vez lo cierra. Cambiar entre `⇧⌘A` y `⇧⌘L` conmuta la sección sin parpadeos. Al abrir: «Looking for servers…» y enseguida la lista (escaneo inmediato).
- [ ] En un panel: `python3 -m http.server 8123` → aparece `:8123` en «Ports · 1 web servers» con nombre, comando, carpeta y `→` (pestaña de origen). Al cortar el servidor, desaparece en ≤ 2 s.
- [ ] Un servidor TCP que no es web (`nc -l 9999`) no cuenta como web: va a «› N more ports (not web)» (clic o `o` lo expande).
- [ ] Un servidor lanzado desde otra app (fuera de ballesterm) aparece sin `→`; `g` no hace nada.
- [ ] `⏎` o clic en una fila web abre `http://localhost:PUERTO` en el navegador; `c` copia esa URL.
- [ ] `x` (o `▢`) envía SIGTERM: la fila muestra «Stopping…» y, al desaparecer el puerto, un toast «Stopped :8123 (python3)» solo en la ventana que lo pidió. Con un proceso que ignora SIGTERM (`trap '' TERM`), a los 5 s la fila dice «Still running · x to force quit» y otra `x` envía SIGKILL.
- [ ] `g` salta al panel de origen (también en otra ventana). `↑↓` y `esc` funcionan.
- [ ] Con Puertos oculto: el auxiliar a 0,0 % de CPU. Con Puertos visible: < 1 % de CPU sostenido (Monitor de Actividad).
- [ ] Cambiar `[ports] scan_interval_ms` en `config.toml` se aplica sin reiniciar (recarga en caliente).
- [ ] Idioma en/es.

## 4. Toasts, notificaciones, Dock y Actividad (4d)
- [ ] Provocar varios avisos seguidos (p. ej. instalar integraciones y parar un puerto): se apilan abajo a la derecha (máx. 4), cada uno desaparece a los 3 s; clic en uno lo descarta. Repetir la misma acción refresca el aviso, no lo duplica.
- [ ] Barra de título: iconos ∿ ◉ ⇄ a la derecha; ◉ y ⇄ abren Agentes/Puertos (se iluminan al estar activos); hacer clic en ellos no arrastra la ventana.
- [ ] Con Claude Code en un panel y la app **en segundo plano** (otra app activa): al pedir un permiso llega una notificación «Claude Code necesita tu permiso» con el nombre de la carpeta como título; al terminar, «ha terminado». (Primera vez: macOS puede pedir permiso a «Script Editor»/osascript para notificar.) Con la app en primer plano no llega nada.
- [ ] `[agents] notify_waiting = false` / `notify_done = false` silencian cada tipo; el cambio se aplica sin reiniciar.
- [ ] Insignia del Dock: muestra el número de agentes esperando y desaparece al llegar a 0; `dock_badge = false` la quita.
- [ ] `⌘⇧M` o el icono ∿ abre el popover: RAM y CPU de ballesterm y del auxiliar con sparklines que se llenan cada segundo, pestañas con memoria/PTYs/hijos. Cerrarlo: en Monitor de Actividad el consumo vuelve a ≈ 0 % (sin temporizadores).
- [ ] «Copiar diagnóstico» copia versión, sistema, métricas, pestañas y configuración efectiva; aparece el toast «Diagnóstico copiado».
- [ ] RAM del principal con la app en reposo ≤ 60 MB y del auxiliar ≤ 15 MB (popover o Monitor de Actividad).
- [ ] Clic en la notificación: **no** enfoca la sesión (limitación conocida de 4d); `⌘⇧J` sí.

## 5. CLI y enlaces (4e)
- [ ] Menú ballesterm → «Install command line tools…»: toast «Installed ballesterm, ballesterm-hook in ~/.local/bin» (y «Add … to your PATH» si falta). Repetirlo: sigue OK. `ls -l ~/.local/bin` apunta al `.app`.
- [ ] Si ya existe un fichero propio `~/.local/bin/ballesterm`, no se toca y el toast dice «Skipped…».
- [ ] Con la app abierta: `ballesterm open ~/Dev` desde otra terminal abre una **ventana nueva** en esa carpeta y la trae al frente; `ballesterm open fichero.txt` abre la carpeta del fichero; sin argumento, la carpeta actual; ruta inexistente: error por stderr y código 1.
- [ ] Con la app cerrada: `ballesterm open ~/Dev` la arranca (desacoplada de la terminal: cerrar esa terminal no la cierra) con una ventana en esa carpeta, además de la sesión restaurada.
- [ ] `ballesterm --version` y `--help` responden al instante sin abrir ventana.
- [ ] `ballesterm-hook` lanzado por el enlace funciona igual que el del `.app`; el auxiliar se encuentra aunque la app se arranque desde el enlace.
