# Especificación técnica: ballesterm

Versión 2 · 4 dic 2026 · @Alberto

ballesterm es un emulador de terminal nativo para macOS escrito en Rust. Se inspira en **midterm** de midudev y toma de Warp las ideas de bloques, paneles de agentes y base de conocimiento. Es software de un solo usuario: se compila en local, no envía telemetría y solo funciona en macOS.

## 0. Decisiones cerradas

| Tema | Decisión |
| --- | --- |
| **Prioridad nº 1** | **Rendimiento.** Si latencia y memoria chocan, gana la latencia, siempre dentro del presupuesto de memoria de §5 (ver §5.1) |
| Plataforma | Solo macOS (Apple Silicon e Intel, macOS 14+) |
| UI | GPUI (framework de Zed), aislado tras una capa `ui` para que el núcleo no dependa de él (ver §6.2) |
| Widgets | Propios sobre GPUI, hechos a medida; sin `gpui-component` ni el editor de Zed |
| SSH | Modo clásico en remoto: sin bloques ni editor nativo y sin instalar nada en los servidores |
| Wiki "Run all" | Sí: ejecuta los bloques en orden y se detiene en el primer fallo |
| Distribución | Uso personal: compilación local en un `.app` con firma ad hoc, sin notarizar y sin auto-update |
| Sugerencias | Historial local + motor de completado propio (rutas, git, scripts, `$PATH`, specs de comandos) |
| Layout | Barra izquierda: pestañas verticales + árbol de la wiki. Barra derecha: Agentes y Puertos |
| Wiki | Markdown en disco: carpeta global + carpeta por proyecto. Con editor integrado, envío de comandos al panel, parámetros `{{arg}}` y opción de guardar un bloque como nota |
| Idioma | Inglés y español (Fluent); por defecto, el idioma del sistema |
| Shells | zsh (principal), bash y fish |
| Agentes | Claude Code, Codex, OpenCode, Grok Build, Antigravity y un adaptador genérico |

### Glosario

- **Ventana:** ventana de macOS. Puede haber varias.
- **Pestaña:** entrada de la lista vertical. Contiene un árbol de paneles.
- **Panel:** cada hoja del árbol de divisiones. Puede ser de tipo *Terminal* o *Nota* (wiki).
- **Bloque:** un comando con su salida dentro de un panel de terminal.
- **Barra lateral:** columna izquierda (pestañas + wiki) o derecha (Agentes + Puertos).
- **Auxiliar:** proceso `ballesterm-helper`, que escanea puertos y detecta agentes.

## 1. Contexto y origen

- **Fuente:** vídeo [Anthropic va a salir a bolsa (y tengo dudas)](https://www.youtube.com/watch?v=fvY3OEIer3M&t=586s), midudev, 18 nov 2026, de 9:46 a 14:10. Ahí se enseña midterm: Rust, \~49 MB de RAM, paneles de agentes y de puertos al estilo Warp.
- **Problema de partida:** Warp llega a \~2 GB de RAM tras un día abierto, tarda en abrir pestañas ("Starting ZSH…") y trunca los títulos de las pestañas de agentes.
- **Objetivo de diseño:** "la terminal de Warp, pero lo más rápida posible", con memoria acotada.
- **Diferencias con midterm:** pestañas verticales, wiki markdown con comandos ejecutables, motor de completado y UI bilingüe.

## 2. Arquitectura de pantalla

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ ● ● ●  [≡]   ~/Dev/api · claude — Refactor auth          [∿] [◆ A] [⇄ P]     │  barra de título (28 pt)
├───────────────────┬───────────────────────────────────────┬──────────────────┤
│ TABS          [+] │ ┌ 📁 ~/Dev/api  main ───── 0.8s ✓ ┐  │ Agents · 2 working│
│ ✳ Refactor auth   │ │ pnpm test                        │  │ ✳ api            │
│   ~/Dev/api · main│ │ ✓ 42 passed                      │  │   Refactor auth  │
│ ▸ aws-emulator    │ └──────────────────────────────────┘  │   ● Working · 3s │
│   ~/Dev/aws…      │ ┃ 📁 ~/Dev/api ── exit 1 ✗         ┃  │ ◎ web            │
│ ⋯ zsh             │ ┃ pnpm build                       ┃  │   ● Waiting…     │
│                   │ ┃ error TS2304 …                   ┃  ├──────────────────┤
├───────────────────┤ ┌ 📁 ~/Dev/api ───────────────────┐  │ Ports · 2 web    │
│ WIKI          [+] │ │ ❯ git sw▌itch feature/login      │  │ :3000 node next… │
│ ▾ Project · api   │ └──────────────────────────────────┘  │ :5173 vite       │
│   deploy.md       │                                       │ › 9 more ports   │
│   db-reset.md     │                                       │                  │
│ ▾ Global          │                                       │ ↑↓ ⏎ open c copy │
│   git.md          │                                       │ x stop g go      │
└───────────────────┴───────────────────────────────────────┴──────────────────┘
```

- **Barra de título:** semáforos, botón para plegar la barra izquierda (`⌘B`), título de la pestaña activa y, a la derecha, los iconos Actividad, Agentes (`⇧⌘A`) y Puertos (`⇧⌘L`) con un tooltip que muestra el atajo. No usa la barra de título clásica (`titlebar_appears_transparent` + vista de contenido a tamaño completo).
- **Barra izquierda:** dos secciones con un separador redimensionable (*Tabs* arriba y *Wiki* abajo). Se pliega entera. Ancho por defecto 240 pt, entre 160 y 480.
- **Área central:** árbol de paneles de la pestaña activa.
- **Barra derecha:** Agentes y Puertos, apilados o por separado. Cada sección se muestra y se oculta de forma independiente. Ancho por defecto 320 pt.
- Las dos barras y sus separadores guardan su tamaño en el estado de la sesión.

## 3. Especificación funcional

### 3.1 Pestañas verticales

- Cada fila tiene un icono de estado, un título (una línea) y un subtítulo (cwd abreviado + rama git).
- **Título por defecto:** nombre del directorio de trabajo. Con un agente activo pasa a `<dir> · <agente>` y, cuando el agente emite un título de sesión (OSC 0/2), se usa ese título.
- **Icono de estado:**
  - Shell en reposo: `›`.
  - Comando en ejecución: spinner discreto.
  - Agente: su icono (asterisco de Claude, Codex, OpenCode, Grok). Se anima mientras trabaja y lleva un punto ámbar si espera respuesta o verde si ha terminado.
- **Hover:** si el título no cabe, se desplaza en marquesina (30 pt/s, pausa de 1 s en cada extremo). Aparece también el botón ×. La marquesina se desactiva con "Reducir movimiento".
- **Reordenar:** arrastrando la fila con el asa ⋮⋮, o con `⌘⌥↑/↓`.
- **Insignias:** número de agentes esperando en esa pestaña.
- **Menú contextual:** renombrar (fija el título manualmente), duplicar (mismo cwd), guardar sesión… (§3.12), cerrar, cerrar otras, mover a ventana nueva.
- **Clic derecho en el fondo de la barra:** menú de sesiones guardadas (§3.12).
- `+` abre una pestaña nueva en el cwd del panel activo (configurable: `home` o `cwd`).
- Cerrar una pestaña con procesos vivos pide confirmación, salvo que solo esté el shell en reposo.

### 3.2 Paneles divididos

- El árbol binario de divisiones admite divisiones verticales (`⌘D`) y horizontales (`⌘⇧D`), anidadas sin límite.
- Hay dos tipos de panel: **Terminal** y **Nota**. Una nota abierta junto a una terminal permite ver el runbook y ejecutarlo a la vez.
- Separadores redimensionables con el ratón y con `⌘⌃←→↑↓`. Doble clic en el separador iguala los tamaños.
- Para mover el foco: `⌘⌥←→↑↓` o clic. Zoom del panel activo: `⌘⇧⏎`.
- Atenuar los paneles inactivos es opcional (opacidad del 70 % sobre el contenido).
- Cada panel de terminal tiene su propio PTY, shell, historial de bloques y scrollback.

### 3.3 Terminal y salida en bloques

- **Emulación:** compatible con xterm-256color, truecolor, ratón SGR, bracketed paste, OSC 8 (hipervínculos), OSC 52 (portapapeles, desactivado por defecto), modo de pantalla alternativa, sincronización de salida (DEC 2026), Kitty keyboard protocol (fase 6, hecho: ADR 0007) y estilos de subrayado.
- **Bloques** (requieren la integración con el shell, §6.6):
  - Cada bloque tiene una cabecera tipo chip con icono de carpeta, cwd abreviado, rama git y, a la derecha, duración y estado (✓, o `exit N` ✗).
  - Debajo va el comando con resaltado sintáctico (primer token en verde si existe en `$PATH` o es alias/función, rojo si no) y después la salida.
  - Los bloques se separan con un filete de 1 px.
  - **Bloque fallido:** fondo tintado en rojo (8 % de opacidad) y borde izquierdo rojo de 3 px.
  - Seleccionar un bloque (clic en la cabecera o `⌘↑/⌘↓`) lo resalta con un borde de acento.
  - **Acciones de bloque** (menú y atajos): copiar comando, copiar salida, copiar ambos, re-ejecutar, plegar o desplegar la salida, guardar como nota de la wiki, compartir como texto markdown al portapapeles.
- **Prompt:** el prompt del shell no se modifica, pero las filas entre `OSC 133;A` y `133;B` se ocultan y en su lugar se pinta el chip. Así p10k, starship u oh-my-zsh siguen funcionando sin conflicto.
- **Comando en ejecución:** la entrada va directa al PTY y la región del bloque se pinta como rejilla normal. Las TUIs inline (Claude Code, Codex) y las de pantalla alternativa (vim, htop) se muestran sin decoración dentro del bloque.
- **Pantalla alternativa:** se pinta la rejilla a pantalla completa del panel, sin bloques ni editor.
- **Sin integración:** modo clásico, sin bloques, con el prompt del shell visible y la entrada directa al PTY.
- **SSH:** al ejecutar `ssh` (o cualquier comando que no termina), el bloque local queda abierto y todo lo que pasa en remoto se ve en modo clásico dentro de él. No se sube nada a los servidores. Al salir de ssh, el bloque se cierra con su código de salida y vuelven los bloques.
- **Redimensionado:** el contenido se reajusta (reflow) y SIGWINCH se agrupa (un `TIOCSWINSZ` como máximo cada 16 ms y siempre al soltar).
- **Búsqueda** `⌘F`: barra flotante en el panel con texto o regex y distinción opcional de mayúsculas. Resalta todas las coincidencias; `⌘G`/`⌘⇧G` salta entre ellas. Busca en todo el scrollback.
- **Selección:** con ratón, doble clic (palabra), triple clic (línea) y `⌥`+arrastre (rectangular). Opción de copiar al seleccionar. Con una app que captura el ratón, `⇧`+arrastre fuerza la selección.
- **Enlaces:** URLs y OSC 8 se subrayan al pasar el ratón con `⌘` y se abren con `⌘`+clic. Las rutas, igual (§3.8).
- **Pegado:** usa bracketed paste. Si el texto tiene varias líneas y se pega directamente en un comando en ejecución sin bracketed paste, pide confirmación (configurable).
- **Limpiar** `⌘⇧⌫`: borra los bloques y el scrollback del panel.
- **Campana:** visual (destello breve en la fila de la pestaña); sonido opcional.

### 3.4 Editor de entrada, historial y sugerencias

Con la integración activa y el shell esperando en el prompt (estado entre `133;B` y `133;C`), ballesterm muestra su propio editor de línea en el lugar del prompt.

- **Edición:**
  - Multilínea con `⇧⏎` y atajos emacs (`⌃A ⌃E ⌃K ⌃U ⌃W ⌥←→ ⌥⌫`).
  - Selección con ratón y teclado, deshacer/rehacer, resaltado del comando y cursor según las preferencias.
- **Envío:** `⏎` manda el texto al PTY dentro de una secuencia de bracketed paste (`ESC[200~ … ESC[201~`) seguida de `\r`. El texto queda registrado en el historial con cwd, hora, duración y código de salida.
- **Historial con `↑`:**
  - Con el cursor en la primera línea, `↑`/`↓` recorre el historial y prioriza los comandos del mismo cwd.
  - Si hay texto escrito, filtra por prefijo.
  - `⌃R` abre la búsqueda difusa del historial en un popover, con columnas para comando, cwd, antigüedad y código de salida.
- **Sugerencias mientras se escribe** (texto fantasma estilo fish):
  - Se muestra la mejor coincidencia. `→` o `⌃F` la acepta entera y `⌥→` acepta una palabra.
- **Completado** con `Tab`:
  - Abre un menú con los candidatos de los proveedores (§6.7), cada uno con icono de tipo y una descripción breve.
  - `Tab`/`⇧Tab` o `↑↓` navegan, `⏎` acepta y `esc` cierra.
  - Si hay un solo candidato, se inserta directamente.
- **Modo shell:** `⌘⇧I` cambia el panel a entrada directa al PTY para usar el zle del usuario (widgets, `!!`, vi-mode), y el ajuste `input.mode = "shell"` lo hace permanente. En modo shell siguen disponibles el historial propio con `⌃R` y los bloques; las sugerencias y el completado propios se desactivan.

### 3.5 Barra derecha: Agentes (`⇧⌘A`)

- **Cabecera:** `Agents · N working` (o `· N waiting`, si alguno espera respuesta).
- **Cuota de uso:** bajo la cabecera, un bloque por agente que publique su cuota (hoy Claude Code y Codex), con una barra por ventana (`5 h`, `Semana`…): porcentaje usado y tiempo hasta el reinicio (`↻ 2 h 10 min`). Una marca vertical en la barra indica cuánto ha pasado de la ventana; si la barra la adelanta, se gasta más deprisa de lo que corre el tiempo. Color: acento; ámbar desde el 75 % o si va más de 15 puntos por delante del tiempo; rojo desde el 90 %. Una ventana ya reiniciada se ve al 0 %. La última cuota conocida se guarda en `quota.json` (carpeta de soporte) para verla nada más abrir. Sin datos, el bloque no aparece.
- **Filas:** una por sesión de agente en cualquier pestaña o ventana. Cada fila lleva icono, proyecto (nombre del cwd), título de la sesión, estado con punto de color, paso en curso (truncado, completo en tooltip) y tiempo relativo.
- **Estados:**

  | Estado | Color |
  | --- | --- |
  | **Working** | Azul animado |
  | **Waiting for your message** | Ámbar |
  | **Needs permission** | Ámbar con icono de llave |
  | **Done** | Verde |
  | **Error** | Rojo |
  | **Exited** | Gris; se mantiene 60 s y luego desaparece |

- **Orden:** primero los que esperan, después los que trabajan, después los terminados; dentro de cada grupo, el más reciente primero.
- **Acciones:** parar (▢) e ir a la sesión (→).
  - Parar envía SIGINT al grupo de procesos en primer plano del PTY. Si se repite en menos de 3 s, envía SIGTERM.
  - Ir a la sesión enfoca la ventana, la pestaña y el panel.
- **Teclado:** `↑↓` seleccionar, `⏎` ir, `s` parar, `esc` volver al panel de terminal.
- **Atajo global** `⌘⇧J`: salta al agente que más tiempo lleva esperando.
- **Notificaciones del sistema:** cuando un agente pasa a Waiting, Needs permission o Done y la ventana no tiene el foco. Al hacer clic se va a la sesión. Se pueden configurar por estado.
- **Dock:** insignia con el número de agentes esperando.
- **Estado vacío:** "No agents running" con un enlace a "Install agent integrations…".

### 3.6 Barra derecha: Puertos (`⇧⌘L`)

- **Cabecera:** `Ports · N web servers`.
- **Filas por servidor web:** `:puerto`, nombre del proceso, comando (truncado), cwd del proceso, pestaña de origen (si desciende de un shell de ballesterm) y estado ("Stopping…" en rojo mientras se para).
- **Grupo plegable** `› N more ports (not web)` con el resto de puertos TCP en escucha del usuario.
- **Estados vacíos:** "Looking for servers…" en el primer escaneo y "No web servers running".
- **Teclado:**

  | Tecla | Acción |
  | --- | --- |
  | `↑↓` | Seleccionar |
  | `⏎` | Abrir `http://localhost:PORT` en el navegador por defecto |
  | `c` | Copiar la URL |
  | `x` | Parar: SIGTERM y, si a los 5 s sigue vivo, ofrecer SIGKILL |
  | `g` | Ir al panel que lanzó el proceso |
  | `esc` | Volver |

- **Al parar:** toast inferior "Stopped :3000 (node)". El bloque de ese proceso termina con `exit code 143`.
- Solo escanea con la sección visible.

### 3.7 Wiki (base de conocimiento)

#### Ubicación y estructura

- **Global:** `~/.config/ballesterm/wiki/` (configurable, p. ej. un repo git o un vault de Obsidian).
- **Proyecto:** carpeta `.ballesterm/wiki/` encontrada subiendo desde el cwd del panel activo hasta la raíz git o `$HOME`. El árbol cambia al cambiar de panel o de cwd.
- **Árbol en la barra izquierda:** una vista de la barra, con dos pestañas de cabecera (Tabs | Wiki) que alternan entre la lista de pestañas y el árbol. Dos raíces, `Project · <nombre>` (si existe) y `Global`. Muestra carpetas y ficheros `.md` en orden alfabético; las carpetas se pliegan.
- **Operaciones:** crear nota o carpeta, renombrar, mover arrastrando, borrar (a la Papelera de macOS) y revelar en Finder. Menú contextual y atajos.
- **Recarga en caliente:** los cambios externos (desde otro editor o git) se reflejan al momento gracias a la vigilancia de ficheros.

#### Formato de nota

```markdown
---
title: Desplegar a staging          # opcional; si falta, el nombre del fichero
tags: [deploy, aws]
params:                             # opcional: metadatos de parámetros
  env:     { description: "Entorno", default: "staging", options: [staging, prod] }
  version: { description: "Tag de la imagen" }
---

# Desplegar

Primero, comprobar la rama:

```sh
git fetch && git status -sb
```

```sh confirm title="Deploy"
./deploy.sh --env {{env}} --version {{version|q}}
```
```

- **Bloques ejecutables:** bloques de código con lenguaje `sh`, `bash`, `zsh`, `fish`, `shell` o `console`. En `console`, las líneas que empiezan por `$ ` son los comandos y el resto se ignora.
- **Opciones en la info string:**
  - `confirm`: pide confirmación antes de ejecutar.
  - `title="…"`: etiqueta visible.
  - `cwd="…"`: hace `cd` antes de ejecutar, relativo a la raíz del proyecto si la nota es de proyecto.
- **Parámetros:**
  - `{{nombre}}` inserta el valor tal cual.
  - `{{nombre:valor por defecto}}` añade un valor por defecto.
  - `{{nombre|q}}` lo inserta entre comillas simples, escapado para el shell.
  - `\{{` es un literal.
  - Los metadatos del frontmatter (descripción, valor por defecto, opciones) son opcionales.
- **Enlaces:** markdown relativos entre notas y `[[wikilinks]]` (compatibles con Obsidian). Se abren en el mismo panel de nota; `⌘`+clic los abre en uno nuevo.

#### Visualización y edición

- La nota se abre como **panel de tipo Nota**, por defecto a la derecha del panel activo.
- **Vista de lectura:** markdown renderizado con títulos, listas, tareas, tablas, citas, código con resaltado, enlaces e imágenes locales (fase 6, hecho: solo ficheros locales, sin descargar URLs).
- **Vista de edición** (`⌘E` alterna): editor de texto con resaltado markdown, autoindentado de listas y guardado automático 500 ms después de dejar de escribir. Hay vista dividida opcional (fuente y vista previa).
- **Conflicto:** si el fichero cambia fuera mientras hay cambios sin guardar, se avisa con las opciones "Recargar" o "Mantener los míos".

#### Envío de comandos a la terminal

- **Panel destino:** cada bloque ejecutable muestra al pasar el ratón ▶ *Insertar*, ⏎ *Ejecutar* y ⧉ *Copiar*. El destino es el último panel de terminal enfocado de la pestaña (indicado con un borde de acento al pasar el ratón por ▶). Si no hay ninguno, se crea una división nueva.
- **Insertar:** pone el comando en el editor de entrada sin ejecutarlo y enfoca el panel.
- **Ejecutar** (`⌘⏎` con el cursor en el bloque): inserta y envía. Si el panel está ocupado con otro comando, pide confirmación (y nunca envía a una TUI en pantalla alternativa).
- **Parámetros:** antes de enviar se abre un mini formulario en popover, con un campo por parámetro, un desplegable si hay `options` y el último valor usado por nota. `⏎` confirma.
- **Varios comandos en un bloque:** se envían como un único texto multilínea.

#### Ejecutar todo ("Run all")

- Botón ▶▶ *Run all* en la cabecera de la nota (y la acción `wiki.run_all` en la paleta).
- Si hay parámetros en cualquier bloque, se piden todos juntos en un único formulario antes de empezar.
- Los bloques ejecutables se envían en orden al panel destino. Cada uno espera al `OSC 133;D` del anterior y **se detiene en el primer código de salida distinto de 0**.
- Los bloques marcados con `confirm` piden confirmación al llegar a ellos. Un bloque con la opción `skip` en la info string se omite en "Run all".
- Progreso visible en la nota: cada bloque muestra un estado (pendiente, en curso con spinner, ✓ o ✗ con el código de salida y un enlace al bloque de terminal correspondiente).
- Tras un fallo: los botones *Reintentar paso* y *Continuar desde aquí*. `esc` o ▢ cancela la ejecución (envía SIGINT al comando en curso).
- Requiere la integración con el shell en el panel destino. Sin ella (p. ej. dentro de ssh), "Run all" se desactiva y se muestra el motivo.

#### Guardar bloque como nota

- Desde el menú de un bloque de terminal: "Save to wiki…".
- Se abre un diálogo con:
  - Título (por defecto, el comando).
  - Destino (Proyecto o Global) y carpeta.
  - Casilla "incluir salida", recortada a 200 líneas.
- Se crea la nota con el comando en un bloque `sh` y, si se marca, la salida en un bloque `text`. Después se abre en modo edición.

#### Búsqueda

- `⌘P` abre un selector difuso de notas (título, ruta, tags) en ambas raíces.
- `⌘⇧F` dentro de la wiki hace búsqueda de texto completo, con un índice en memoria que se reconstruye de forma incremental.

### 3.8 Previsualización de archivos

- Al pasar el ratón sobre una ruta en la salida (relativa al cwd del bloque o absoluta), y si el fichero existe, aparece un popover tras 350 ms con:
  - Nombre, tipo, líneas, tamaño y antigüedad ("Shell · 31 lines · 1.3 KB · 6 hours ago").
  - Directorio.
  - Contenido con números de línea y resaltado (hasta 200 líneas o 64 KB).
- Admite sufijos `:línea[:col]`: la vista se centra en esa línea y la resalta.
- **Directorios:** muestra un listado de las 30 primeras entradas.
- **Binarios o imágenes:** solo metadatos. Las imágenes muestran una miniatura (fase 6).
- `⌘`+clic abre la ruta con `$EDITOR` (configurable: `editor.open_command`, p. ej. `code -g {path}:{line}`) o con la app por defecto.

### 3.9 Actividad (icono ∿)

Este punto resuelve la pregunta abierta del vídeo: el icono abre un popover de recursos con:

- RAM (phys_footprint) y CPU del proceso principal y del auxiliar, con un sparkline de los últimos 5 min (solo mientras está abierto).
- Por pestaña: memoria estimada (rejilla + scrollback), número de PTYs y procesos hijos.
- Botón "Copy diagnostics" (versión, configuración efectiva y métricas) para depurar.

### 3.10 Preferencias (`⌘,`)

Modal sobre la terminal. Se navega con teclado (`↑↓` mover, `⏎` entrar en una lista, `←→` cambiar el valor, `esc` cerrar) y lleva una leyenda de teclas en el pie. Escribe en `~/.config/ballesterm/config.toml` preservando los comentarios (`toml_edit`) y muestra la ruta del fichero. Todos los cambios se aplican en vivo.

| Sección | Ajuste | Valores | Por defecto |
| --- | --- | --- | --- |
| General | Language | System / English / Español | System |
| General | New tab directory | Home / Current pane | Current pane |
| General | Restore session on launch | on/off | on |
| General | Confirm before closing running processes | on/off | on |
| Appearance | Theme | lista + System (par claro/oscuro) | System (Catppuccin Latte/Mocha) |
| Appearance | Font | familias monoespaciadas instaladas | Hack |
| Appearance | Font size | 8–32 pt | 15 |
| Appearance | Line height | 0.8–2.0 | 1.05 |
| Appearance | Ligatures | on/off | off |
| Appearance | Padding | 0–48 pt | 16 |
| Appearance | Cursor | Bar / Block / Underline | Bar |
| Appearance | Cursor color | Theme / personalizado | Theme |
| Appearance | Blinking cursor | on/off | off |
| Appearance | Background opacity | 50–100 % | 100 |
| Appearance | Blur background | on/off | off |
| Terminal | Scrollback per pane | 1000–100 000 líneas | 5000 |
| Terminal | Option as Alt | No / Left / Right / Both | No |
| Terminal | Copy on select | on/off | on |
| Terminal | Dim inactive panes | on/off | on |
| Terminal | Input mode | ballesterm / shell | ballesterm |
| Terminal | History on ↑ | on/off | on |
| Terminal | Suggestions as you type | on/off | on |
| Terminal | Completions on Tab | on/off | on |
| Terminal | Bell | Visual / Sound / Off | Visual |
| Agents | Notify when waiting / done | on/off cada uno | on / on |
| Agents | Dock badge | on/off | on |
| Wiki | Global folder | ruta | `~/.config/ballesterm/wiki` |
| Wiki | Project folder name | texto | `.ballesterm/wiki` |
| Wiki | Open notes | Split right / Split down / Replace pane | Split right |
| Privacy | Secure keyboard entry | on/off | off |

### 3.11 Paleta de comandos (`⌘K`)

- Lista difusa de todas las acciones registradas, con su atajo, más pestañas abiertas, notas de la wiki y temas (con vista previa en vivo al moverse).
- Cada acción tiene un id estable (`tab.new`, `pane.split_right`, `wiki.open`…) que sirve tanto para la paleta como para los atajos configurables.

### 3.12 Sesión y ventanas

- `⌘N` abre una ventana nueva y `⌘⇧N`, una ventana nueva en el cwd actual.
- **Restaurar sesión:** al cerrar se guardan las ventanas, las pestañas, el árbol de paneles, el cwd de cada panel, las notas abiertas y el tamaño de las barras laterales en `~/Library/Application Support/ballesterm/session.json`. No se restauran procesos ni scrollback.
- **Sesiones guardadas:** se graba el estado de una pestaña ya abierta (árbol de paneles, proporciones, direcciones y cwd de cada panel; las notas no se incluyen) con un nombre, en `~/Library/Application Support/ballesterm/sessions.json`. No hay un editor de sesiones: se graba la pestaña tal como está.
  - **Guardar:** menú *Sesiones → Guardar la pestaña actual como sesión…*, o clic derecho en una pestaña → *Guardar sesión…*, o clic derecho en el fondo de la barra. Pide el nombre; si ya existe, se sustituye (el diálogo lo avisa).
  - **Cargar:** menú *Sesiones → <nombre>*, o clic derecho en el fondo de la barra → <nombre>. Abre una pestaña nueva, justo después de la activa, con la disposición guardada. Un cwd que ya no existe se sustituye por el de una pestaña nueva.
  - **Eliminar:** menú *Sesiones → Eliminar sesión → <nombre>*, o el × de la fila en el menú del fondo de la barra. Pide confirmación.
  - La lista se lee en segundo plano al arrancar y los menús usan una caché en memoria; las escrituras van al pool de fondo.
- Cerrar la última ventana no cierra la app (comportamiento de macOS). `⌘Q` pide confirmación si hay procesos vivos.

## 4. Atajos de teclado

Son configurables en `config.toml` (`[keybindings]`, con los ids de acción de §3.11). Valores por defecto:

| Acción | Atajo |
| --- | --- |
| Nueva pestaña / ventana | `⌘T` / `⌘N` |
| Cerrar panel (o la pestaña si es el último) | `⌘W` |
| Cerrar pestaña | `⌘⇧W` |
| Ir a la pestaña 1–9 | `⌘1`…`⌘9` |
| Pestaña siguiente / anterior | `⌘⇧]` / `⌘⇧[` (y `⌃Tab` / `⌃⇧Tab`) |
| Mover pestaña arriba / abajo | `⌘⌥↑` / `⌘⌥↓` (con el foco en la lista) |
| Dividir vertical / horizontal | `⌘D` / `⌘⇧D` |
| Mover foco entre paneles | `⌘⌥←→↑↓` |
| Redimensionar panel | `⌘⌃←→↑↓` |
| Zoom del panel | `⌘⇧⏎` |
| Barra izquierda | `⌘B` |
| Agentes / Puertos | `⇧⌘A` / `⇧⌘L` |
| Enfocar el árbol de la wiki | `⌘⇧E` |
| Buscar nota / texto en la wiki | `⌘P` / `⌘⇧F` |
| Guardar el bloque seleccionado como nota | `⌘⌥W` |
| Editar / leer la nota; ejecutar el bloque bajo el cursor | `⌘E` / `⌘⏎` |
| Nueva nota / carpeta en la wiki | `⌘⌥N` / `⌘⌥⇧N` |
| Editar / leer nota | `⌘E` |
| Ejecutar el bloque de nota bajo el cursor | `⌘⏎` |
| Paleta de comandos | `⌘K` |
| Preferencias | `⌘,` |
| Buscar en el panel / siguiente / anterior | `⌘F` / `⌘G` / `⌘⇧G` |
| Bloque anterior / siguiente | `⌘↑` / `⌘↓` |
| Copiar la salida del bloque seleccionado | `⌘⇧C` |
| Limpiar el panel | `⌘⇧⌫` |
| Ir al agente que espera | `⌘⇧J` |
| Búsqueda en el historial | `⌃R` |
| Alternar el modo de entrada | `⌘⇧I` |
| Tamaño de fuente + / − / reset | `⌘+` / `⌘−` / `⌘0` |
| Copiar / pegar | `⌘C` / `⌘V` |

## 5. Requisitos no funcionales

El requisito que manda es la **memoria acotada y plana en el tiempo**.

| Requisito | Referencia midterm | Objetivo ballesterm | Cómo se mide |
| --- | --- | --- | --- |
| RAM del proceso principal | 48,6 MB, 14 hilos | ≤ 60 MB con 1 ventana y 1 pestaña en reposo | `phys_footprint` (`task_info`), comprobado con `footprint` |
| RAM del auxiliar | 15,3 MB, 4 hilos | ≤ 15 MB | ídem |
| Coste por pestaña | — | ≤ 3 MB con scrollback vacío; scrollback lleno según §7.2 | métricas internas |
| Crecimiento | — | < 10 % en 24 h con carga constante | test de soak (§10.4) |
| Nueva pestaña | 8 seguidas sin espera | < 50 ms hasta el prompt usable (p95) | marca desde la acción hasta el primer `133;B` |
| Arranque en frío | — | < 300 ms hasta la ventana con prompt | `os_signpost` |
| Latencia tecla → píxel | "superrápido" | ≤ 1 vsync + 1,5 ms p99 (pintado alineado con el refresco; ver ADR 0001); sin perder frames a 120 Hz | instrumentación + Instruments |
| Throughput | — | `cat` de 100 MB en < 3 s sin bloquear la UI | benchmark |
| CPU en reposo | — | 0 % (sin timers activos, 0 frames) | Activity Monitor / `powermetrics` |
| CPU con Puertos visible | — | < 1 % de media | ídem |
| Hilos | 14 | ≤ 16 con independencia del número de pestañas | `ps -M` |
| Privacidad | sin telemetría | cero conexiones salientes; solo sockets Unix locales y `HEAD` a 127.0.0.1 | Little Snitch / `nettop` |
| Robustez | — | si el auxiliar cae, se reinicia sin afectar a la terminal | test de kill |

Si en la fase 0 la base de GPUI supera los 35 MB, los presupuestos se revisan con datos (§11).

### 5.1 Principios de rendimiento

El rendimiento es el motivo de existir de ballesterm. Estas reglas se aplican en todas las fases y ningún PR las incumple sin un benchmark que lo justifique.

**Compilación**

- Perfil `release`: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `debug = "line-tables-only"` (para perfilar sin coste en ejecución) y `strip = "debuginfo"` en el bundle.
- Al ser una compilación personal: `-C target-cpu=native` en `.cargo/config.toml` (NEON/AVX2 sin detección en ejecución).
- PGO opcional (`cargo pgo`) con un perfil de carga grabado (scroll, `cat` masivo, tecleo) a partir de la fase 3, si mejora más de un 5 %.
- Asignador: el del sistema por defecto. En la fase 0 se mide `mimalloc` y se adopta solo si mejora la latencia sin subir la RSS más de 2 MB.

**Camino de la tecla al píxel (latencia mínima)**

1. La tecla llega al hilo de UI y se escribe **directamente** en el fd del PTY (no bloqueante) desde ese hilo, sin pasar por el reactor. Solo si devuelve `EAGAIN` se encola en el reactor.
2. Al escribir, el panel entra en **modo interactivo** durante 50 ms: el reactor notifica en cuanto lee el eco, sin esperar a agrupar más salida.
3. La UI pinta en el siguiente vsync (GPUI sincroniza con `CVDisplayLink`), así que entre la tecla y el frame pasa un solo vsync.
4. Fuera del modo interactivo (salida masiva), el reactor agrupa y notifica como mucho una vez por frame.

**Sin contención ni copias**

- El lock de `Term` se mantiene solo para copiar las filas visibles sucias a un snapshot propio (doble búfer). La conformación del texto y el pintado trabajan sobre el snapshot sin lock.
- El reactor nunca espera a la UI: si el lock está ocupado, sigue leyendo en su búfer de 64 KB y procesa en el siguiente turno.
- Cero asignaciones por frame en el camino caliente: búferes y vectores de quads y tramos se reutilizan entre frames (`clear()` sin liberar). Se verifica con un asignador contador en tests.
- El prescáner OSC busca `ESC` con `memchr` (SIMD) y, si no hay ninguno, pasa el lote entero al parser sin copiarlo.

**Cachés generosas (se prioriza la latencia)**

- La caché de filas conformadas cubre las filas visibles más dos pantallas por panel (scroll sin reconformar). Tope de 8 MB por ventana.
- El atlas de glifos se precalienta en segundo plano al arrancar con ASCII imprimible en regular, negrita y cursiva, para que el primer frame no rasterice.
- El PTY precalentado está activo por defecto (+3–5 MB) para que `⌘T` sea instantáneo.
- El scrollback caliente no se comprime. La compresión en frío (§7.2) solo aplica a las líneas que exceden la parte caliente, y solo si la medición lo exige.

**Arranque**

- La ventana se muestra con el primer PTY ya lanzado en paralelo; temas, configuración y fuente se cargan antes del primer frame y todo lo demás después: historial (SQLite se abre en segundo plano), índice de la wiki, specs de completado, syntect y auxiliar.
- Sin E/S bloqueante en el hilo de UI: lecturas de ficheros, `read_dir`, SQLite y `stat` de la preview van al pool de background.

**Medición continua**

- Harness `ballesterm-bench` en el workspace con escenarios fijos: latencia tecla→frame (marca interna en la escritura al PTY y en el `present` del frame), throughput (`cat` de 100 MB), scroll de 10 000 líneas, apertura de 10 pestañas, arranque en frío y RSS en reposo.
- Cada escenario guarda un histórico en `bench/history.csv`. Un script local (`just bench`) falla si alguno empeora más de un 5 % respecto a la mediana de las últimas 5 ejecuciones.
- Herramientas: `samply` (CPU), Instruments (Metal System Trace, Allocations), `dhat` (heap), `os_signpost` en las fases de frame.

## 6. Arquitectura

### 6.1 Procesos

```
┌────────────────────────────── ballesterm (principal) ─────────────────────────────┐
│  GPUI (ventanas, vistas, render Metal, eventos)                                    │
│     ▲ notify(dirty)                         │ teclas/ratón                         │
│  ┌──┴───────────────┐   ┌────────────────┐  ▼                                      │
│  │ Modelo de UI     │◄──│ Sesiones de    │◄─── Reactor PTY (1 hilo, kqueue)        │
│  │ pestañas/paneles │   │ terminal       │     lee lotes de 64 KB, prescanea OSC,  │
│  │ wiki, editor     │   │ Term+bloques   │     alimenta vte → alacritty Term       │
│  └──────────────────┘   └────────────────┘                                         │
│  Config (notify)  ·  Historial (SQLite)  ·  Completado  ·  Wiki index              │
└──────────────▲─────────────────────────────────────────────────────────────────────┘
               │ socketpair, JSON por líneas
┌──────────────┴──────── ballesterm-helper (auxiliar) ──────────────────────────────┐
│  Escáner de puertos (libproc)  ·  Árbol de procesos  ·  Detección de agentes       │
│  Servidor de hooks: $TMPDIR/ballesterm-$UID/hooks.sock  ◄── ballesterm-hook (CLI)  │
└────────────────────────────────────────────────────────────────────────────────────┘
       ▲ los agentes (claude, codex…) corren dentro de los PTY y llaman a ballesterm-hook
```

- **Principal:** UI, PTYs, emulación, editor, wiki, configuración. Hilos: el principal de GPUI, el reactor PTY, un pool pequeño de background de GPUI (resaltado, índice de la wiki, completado de rutas) y el watcher de ficheros.
- **Auxiliar:** lo lanza el principal con un `socketpair` heredado. Si muere, el principal lo relanza con backoff (1 s, 2 s, 4 s… máximo 30 s) y muestra un aviso discreto en Agentes y Puertos. Se termina cuando se cierra el principal (detecta EOF en el socket).
- **`ballesterm-hook`:** binario mínimo (sin dependencias pesadas, < 1 MB) que leen los hooks de los agentes. Lee stdin/argv, añade `BALLESTERM_PANE_ID` y envía una línea JSON a `hooks.sock`. Sale en < 5 ms y no falla nunca de forma visible: sale con 0 aunque el socket no exista.

### 6.2 GPUI: evaluación y cómo evitar trabas

**Qué es:** el framework de UI de Zed (Apache-2.0), acelerado por GPU (Metal en macOS), con layout flexbox (Taffy), sistema de texto sobre CoreText, modelo de entidades reactivo (`Entity`, `cx.notify()`), elementos personalizados (`Element`) y gestión de acciones y atajos de teclado. Se distribuye como crate `gpui`.

**Por qué encaja:**

- Zed ya implementa una terminal con GPUI + `alacritty_terminal`, así que el camino está probado.
- Renderiza bajo demanda: solo pinta cuando una entidad notifica. En reposo, 0 frames.
- El layout flexbox resuelve sin esfuerzo barras laterales, pestañas verticales, árbol de paneles, popovers y modales. Las pestañas verticales o la wiki lateral no suponen ninguna traba.
- El texto enriquecido (estilos por tramos) sirve tanto para el render del markdown como para el resaltado.
- Trae el sistema de acciones, keymaps y contexto de foco que necesitan la paleta y los atajos configurables.

**Limitaciones conocidas:**

| Limitación | Impacto | Mitigación |
| --- | --- | --- |
| API inestable: cambia con frecuencia, sin semver fuerte | Actualizar puede romper código | Fijar versión o rev exacta en `Cargo.lock`. Actualizar solo de forma deliberada, una vez por trimestre como mucho |
| Documentación escasa; la referencia es el código de Zed y sus ejemplos | Curva de aprendizaje | Fase 0 dedicada a prototipos; leer `crates/gpui/examples` y `crates/terminal_view` de Zed |
| Sin biblioteca de widgets "de serie" (input, árbol, scroll virtual) | Hay que construirlos | Widgets propios en `bt-ui/widgets`, solo los necesarios: campo de texto, editor de texto multilínea, lista virtualizada, árbol, separador redimensionable, popover, modal, toast y menú contextual. Hechos a medida, sin funcionalidades sobrantes. El editor de Zed **no** se reutiliza (GPL y muy acoplado) |
| Memoria base desconocida para una app mínima | Riesgo para el objetivo de 60 MB | Medirla en la fase 0 antes de comprometer el resto |
| Integraciones macOS que no expone (badge del Dock, notificaciones, Secure Input) | Faltan APIs | Módulo `platform` propio con `objc2` / `objc2-app-kit` / `objc2-user-notifications` |

**Regla arquitectónica (seguro contra trabas):** los crates de núcleo (`bt-term`, `bt-shell`, `bt-input`, `bt-wiki`, `bt-config`, `bt-ipc`, `bt-complete`, `bt-history`) **no dependen de GPUI**. Exponen modelos y eventos en Rust puro. Solo `bt-ui` y `ballesterm` (binario) conocen GPUI. Si GPUI llegara a bloquear algo, se sustituye solo la capa de vistas (alternativa: `winit` + `wgpu` + `glyphon`) sin tocar emulación, shell, wiki ni completado.

### 6.3 Workspace de Cargo

```
ballesterm/
├─ Cargo.toml                 # workspace, perfiles (release: lto="fat", codegen-units=1, panic="abort" solo en hook)
├─ crates/
│  ├─ ballesterm/             # bin principal: arranque, wiring, app GPUI
│  ├─ bt-ui/                  # vistas GPUI: ventana, barras, tabs, paneles, terminal element, wiki views, modales
│  │                          #   widgets/: input, editor, lista virtual, árbol, splitter, popover, toast, menú
│  ├─ bt-platform/            # objc2: Dock badge, notificaciones, Secure Input, NSWorkspace open, Papelera
│  ├─ bt-term/                # PTY, reactor, prescáner OSC, wrapper de alacritty Term, bloques, búsqueda, scrollback frío
│  ├─ bt-shell/               # scripts de integración embebidos (zsh/bash/fish), inyección, parseo OSC 133/7/633
│  ├─ bt-input/               # modelo del editor de línea (buffer, cursor, selección, undo), resaltado de comando
│  ├─ bt-history/             # historial SQLite, importación de ~/.zsh_history/.bash_history/fish
│  ├─ bt-complete/            # motor de completado y proveedores
│  ├─ bt-wiki/                # descubrimiento de raíces, parseo markdown+frontmatter, bloques ejecutables, params, índice
│  ├─ bt-preview/             # detección de rutas, metadatos, resaltado con syntect (carga perezosa)
│  ├─ bt-config/              # esquema serde, valores por defecto, carga, watcher, temas, keymaps
│  ├─ bt-i18n/                # Fluent, locales en/es embebidos
│  ├─ bt-ipc/                 # tipos de mensajes compartidos (serde), framing JSON por líneas
│  ├─ ballesterm-helper/      # bin auxiliar: puertos, procesos, agentes, servidor de hooks
│  └─ ballesterm-hook/        # bin CLI mínimo para hooks de agentes
├─ assets/ (themes/*.toml, fonts?, icons/*.svg, locales/{en,es}/*.ftl, shell/*)
├─ completions/specs/*.toml   # specs de comandos curadas
├─ crates/ballesterm-bench/   # harness de rendimiento (§5.1)
├─ bench/history.csv          # histórico de resultados
├─ scripts/bundle.sh          # construye ballesterm.app y firma ad hoc
└─ tests/ (fixtures de sesiones PTY grabadas, integración de shells)
```

### 6.4 Dependencias

| Necesidad | Crate | Nota |
| --- | --- | --- |
| UI | `gpui` (versión fijada) | §6.2 |
| Búsqueda de bytes | `memchr` | Prescáner OSC con SIMD |
| Asignador (opcional) | `mimalloc` | Solo si gana en la fase 0 (§5.1) |
| Emulación | `alacritty_terminal` (incluye `vte`) | Se usan `Term` y `ansi::Processor` sin su `EventLoop` |
| PTY | `rustix` (`openpty`, `ioctl TIOCSWINSZ`, `tcgetpgrp`) | Fork/exec con `posix_spawn` + `setsid` + `TIOCSCTTY` |
| Reactor | `polling` (kqueue) | Un hilo para todos los PTY |
| Config | `serde`, `toml`, `toml_edit`, `notify` | `toml_edit` para escribir sin perder comentarios |
| Historial | `rusqlite` (feature `bundled`) | WAL, un fichero |
| Markdown | `pulldown-cmark` + `serde_yaml` para frontmatter | Render propio a elementos GPUI |
| Resaltado | `syntect` (fancy-regex, sin onig) con conjunto de sintaxis reducido | Carga perezosa en el primer uso |
| Búsqueda difusa | `nucleo-matcher` | Paleta, ⌘P, ⌃R, completado |
| Regex | `regex` | Búsqueda en el panel, detección de rutas |
| Puertos y procesos | `libproc` + `libc` (`sysctl KERN_PROC`) | En el auxiliar |
| HTTP local | `std::net::TcpStream` con timeout | Petición `HEAD` mínima escrita a mano, sin cliente HTTP |
| IPC | `serde_json` | JSON por líneas |
| i18n | `fluent-bundle`, `unic-langid` | |
| macOS | `objc2`, `objc2-app-kit`, `objc2-foundation`, `objc2-user-notifications` | |
| Logs | `tracing`, `tracing-subscriber`, `tracing-appender` | Nivel `warn` por defecto |
| Compresión fría | `lz4_flex` | §7.2 |

### 6.5 PTY y reactor

- **Spawn:**
  - `openpty` y luego `posix_spawn` del shell de `$SHELL` (o `shell.program`) como login shell (`argv[0] = "-zsh"`), con `setsid` y la terminal controladora asignada.
  - cwd: el de la pestaña. Entorno: el heredado más las variables de §6.6.
  - Sin pasos intermedios de bootstrap.
- **PTY precalentado:** se mantiene uno en reserva (shell lanzado y parado en su primer prompt) para que `⌘T` sea instantáneo. Si el cwd no coincide, se envía `cd -- <cwd>` oculto antes de mostrarlo; si eso no es posible, se lanza uno nuevo. Configurable con `terminal.prewarm = true`.
- **Reactor:**
  - Un hilo con `polling` registra los fd maestros. En cada evento de lectura, lee en un bucle hasta `EAGAIN` o 64 KB por fd y vuelta.
  - Pasa los bytes por el prescáner OSC (§6.6) y alimenta `Processor::advance(&mut wrapper, bytes)`.
  - Marca el panel como sucio y envía **una** notificación por frame al hilo de UI (canal + `cx.notify` agrupado con un flag atómico `pending_redraw`).
- **Escritura:** las teclas y el texto van a una cola por PTY; el reactor escribe cuando el fd está listo, sin bloquear la UI.
- **Bloqueo:** `Term` vive en un `Arc<FairMutex<Term>>` (como Zed y Alacritty). El reactor lo bloquea para parsear y la UI para leer al pintar. Los lotes de 64 KB acotan el tiempo de bloqueo.
- **Salida masiva:** si un PTY produce más de 4 MB entre dos frames, se procesa en el reactor sin notificar en cada lote, y la UI pinta a 60 Hz como máximo.
- **Fin de proceso:** se detecta con `EVFILT_PROC NOTE_EXIT` en el mismo kqueue y se recoge con `waitpid`. Al terminar el shell, el panel muestra "[Process exited N] · ⏎ to restart · ⌘W to close".

### 6.6 Integración con el shell

**Variables inyectadas en cada PTY:** `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=ballesterm`, `TERM_PROGRAM_VERSION`, `BALLESTERM=1`, `BALLESTERM_PANE_ID=<uuid>`, `BALLESTERM_HOOK_SOCKET=$TMPDIR/ballesterm-$UID/hooks.sock`, `LANG` (si falta, según el idioma del sistema).

**Inyección sin tocar los dotfiles del usuario** (scripts embebidos y extraídos a `~/Library/Application Support/ballesterm/shell/` en cada versión):

- **zsh:** se guarda el `ZDOTDIR` original en `BALLESTERM_ORIG_ZDOTDIR` y se apunta `ZDOTDIR` a la carpeta propia. Su `.zshenv`, `.zprofile`, `.zshrc` y `.zlogin` restauran `ZDOTDIR` y cargan los del usuario; al final de `.zshrc` se carga `ballesterm.zsh`. Los hooks usan `add-zsh-hook precmd/preexec`.
- **bash:** `bash --rcfile <propio>`. El script carga `/etc/profile` y `~/.bash_profile` (o `~/.bashrc`) según corresponda e incluye una copia embebida de `bash-preexec` (MIT).
- **fish:** se antepone la carpeta propia a `XDG_DATA_DIRS` para cargar `vendor_conf.d/ballesterm.fish`. Usa los eventos `fish_prompt`, `fish_preexec` y `fish_postexec`.
- Cada script es idempotente (guarda `BALLESTERM_SHELL_INTEGRATION=1`) y se desactiva con `shell.integration = false`.

**Secuencias emitidas:**

| Momento | Secuencia | Uso |
| --- | --- | --- |
| Antes de pintar el prompt | `OSC 133;A ST` | Inicio de prompt (se oculta) |
| Al terminar el prompt | `OSC 133;B ST` | Inicio de entrada: aquí va el editor |
| Antes de ejecutar | `OSC 633;E;<cmd escapado> ST` y `OSC 133;C ST` | Texto del comando (útil en modo shell) e inicio de salida |
| Al terminar | `OSC 133;D;<exit> ST` | Fin de bloque con su código de salida |
| En cada prompt | `OSC 7;file://<host><cwd> ST` | cwd del bloque y de la pestaña |
| Al arrancar y tras `alias`/`functions` | `OSC 633;P;Aliases=<nombres separados por comas> ST` | Nombres de alias y funciones para el completado y el resaltado |

**Prescáner OSC:** `alacritty_terminal` ignora las OSC que no conoce, así que, antes del parser, una máquina de estados detecta `ESC ] 133;`, `633;` y `7;` (terminadas en BEL o ST, aunque lleguen partidas entre lecturas). Divide el lote en ese punto, entrega el trozo anterior al parser y registra el evento con la **línea absoluta** del cursor en ese momento. OSC 7 se entrega también al parser.

**Línea absoluta:** un `Handler` envoltorio delega todos los métodos en `Term` y cuenta las líneas que salen por arriba del scrollback (`linefeed`/`scroll_up` con el cursor en el borde inferior de la región). `línea_absoluta = desplazadas_total + historia_actual + fila_cursor`. Los bloques guardan líneas absolutas y se convierten a filas visibles al pintar.

**Modelo de bloque:**

```rust
struct Block {
    id: BlockId,
    prompt_start: AbsLine,      // 133;A
    input_start: AbsLine,       // 133;B
    output_start: Option<AbsLine>, // 133;C
    end: Option<AbsLine>,       // 133;D
    command: String,            // del editor o de 633;E
    cwd: PathBuf,               // OSC 7 vigente
    git_branch: Option<String>, // leído de .git/HEAD (sin procesos)
    started_at: Instant,
    duration: Option<Duration>,
    exit_code: Option<i32>,
    collapsed: bool,
}
```

- Solo se guardan metadatos, nunca copias de la salida.
- Los bloques cuyo final queda fuera del scrollback se descartan.
- El tope de bloques por panel es el scrollback / 1, y como máximo 10 000.

### 6.7 Motor de completado

- **Tokenizador** sensible a comillas, escapes, `|`, `&&`, `;`, `$(…)`. Determina el comando actual y la posición (comando, subcomando, flag, argumento).
- **Proveedores** (trait `Provider { fn complete(&self, ctx: &Ctx) -> Vec<Candidate> }`). Se ejecutan en el pool de background con un presupuesto de 30 ms y lo que llega tarde se descarta:

  | Proveedor | Fuente | Cuándo |
  | --- | --- | --- |
  | Comandos | Ejecutables de `$PATH` (escaneo inicial + `notify` en los directorios), builtins, alias y funciones (OSC 633;P) | Primer token |
  | Rutas | `read_dir` del cwd del bloque, con soporte de `~`, relativas y escapes | Argumentos o tras `/` |
  | Git | Ramas, tags y remotos leídos de `.git/refs` y `packed-refs` (sin lanzar `git`) | `git checkout/switch/merge/rebase/push…` |
  | Scripts | `package.json` (npm/pnpm/yarn/bun run), `Makefile` (targets), `justfile`, `Cargo.toml` (bins, examples) | Tras `npm run`, `pnpm`, `make`, `just`, `cargo run --bin` |
  | SSH | Hosts de `~/.ssh/config` y `known_hosts` (sin hash) | `ssh`, `scp`, `rsync` |
  | Specs | `completions/specs/*.toml` curadas (git, npm, pnpm, yarn, cargo, docker, kubectl, brew, gh): subcomandos, flags y descripciones | Según el comando |
  | Historial | Comandos completos del historial con frecuencia y recencia por cwd | Sugerencia fantasma |

- **Orden:** puntuación difusa (`nucleo`) × peso del proveedor × frecuencia y recencia.
- **Spec TOML** (ejemplo):

  ```toml
  name = "git"
  [[subcommands]]
  name = ["switch", "sw"]
  description = "Switch branches"
  args = [{ generator = "git_branches" }]
  options = [{ name = ["-c", "--create"], description = "Create a new branch", args = [{ name = "branch" }] }]
  ```

### 6.8 Historial

- **SQLite** en `~/Library/Application Support/ballesterm/history.db`.
- **Esquema:** `commands(id, command TEXT, cwd TEXT, exit_code INT, started_at INT, duration_ms INT, pane_id TEXT, shell TEXT)` con índices `(command)` y `(cwd, started_at)`.
- **Importación inicial** opcional (una vez, con confirmación) de `~/.zsh_history` (formato extendido y simple), `~/.bash_history` y el historial de fish.
- **Deduplicado:** para las sugerencias se agrupa por comando con `max(started_at)` y `count`.
- **Exclusiones:** los comandos que empiezan por espacio no se guardan (como `HIST_IGNORE_SPACE`). También hay patrones configurables en `history.ignore` (por defecto, `*password*` y `*TOKEN=*`).
- **Tope:** 100 000 entradas; se poda periódicamente.

### 6.9 Detección de agentes

**Señales**, en orden de preferencia:

1. **Hooks oficiales** del agente, que llaman a `ballesterm-hook <agente>`. Dan los estados exactos.
2. **Título OSC 0/2** emitido por el agente: título de sesión y, según el adaptador, indicio de "trabajando".
3. **Árbol de procesos** del PTY: el auxiliar recorre los descendientes del shell de cada panel (`sysctl KERN_PROC_ALL` + `ppid`) cada 1 s, solo para los paneles con un comando en ejecución. Detecta ejecutables conocidos (`claude`, `codex`, `opencode`, `grok`, o `node`/`bun` con un script cuyo nombre coincide).

**Adaptadores por agente** (aislados en módulos y desactivables):

| Agente | Integración | Mapeo |
| --- | --- | --- |
| Claude Code | Hooks en `~/.claude/settings.json`: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `Notification`, `Stop`, `SessionEnd` → `ballesterm-hook claude` (JSON por stdin con `session_id`, `cwd`, `hook_event_name`, `tool_name`, `message`) | `UserPromptSubmit`/`PreToolUse` → Working (paso = `tool_name` + resumen del input); `Notification` de permiso → Needs permission; `Notification` de inactividad → Waiting; `Stop` → Done; `SessionEnd` → Exited |
| Codex | `notify = ["ballesterm-hook", "codex"]` en `~/.codex/config.toml` (recibe JSON como argumento al terminar un turno) + título OSC + proceso | Turno completado → Waiting o Done; proceso activo con salida reciente → Working |
| OpenCode | Plugin JS en `~/.config/opencode/plugin/ballesterm.js` que llama a `ballesterm-hook opencode` en sus eventos de sesión | Evento de inactividad → Waiting o Done; evento de actividad → Working |
| Antigravity | Hooks en `~/.gemini/config/hooks.json` (`SessionStart`, `PreInvocation`, `PostInvocation`, `PreToolUse`, `Stop`) → `ballesterm-hook antigravity` (JSON por stdin con `conversationId`, `cwd`, `hookEventName`, `toolCall`, `lastUserInput`, `error`). No hay evento de fin de sesión ni de permiso | `PreInvocation`/`PostInvocation`/`PreToolUse` → Working; `Stop` → Done (o Error si trae `error`); fin = el panel vuelve al prompt |
| Grok Build | Proceso + título OSC (sin hooks conocidos) | Heurística de título |
| Genérico | `ballesterm-hook generic --state working\|waiting\|done --message "…" [--title "…"]` | Directo |

- **Cuota de uso:** es de la cuenta, no de la sesión.
  - **Claude Code:** solo la publica en el JSON de la status line (`rate_limits.five_hour` / `seven_day`, con `used_percentage` y `resets_at`; solo con suscripción y tras la primera respuesta). La integración añade `statusLine` → `ballesterm-hook claude-status`, que reenvía ese JSON y no imprime nada. Si el usuario ya tiene su propia status line, no se toca (y no hay cuota). `claude-status` funciona también fuera de ballesterm (panel `external`) si hay `hooks.sock`.
  - **Codex:** el auxiliar lee el final (256 KB) del `~/.codex/sessions/AAAA/MM/DD/rollout-*.jsonl` más reciente al terminar cada turno y al arrancar, en un hilo aparte, y toma el último `rate_limits` (`primary`/`secondary`).
  - El auxiliar solo envía `quota` cuando cambia.
- **Instalación:** el comando "Install agent integrations…" (paleta y estado vacío de Agentes) muestra el diff de cada fichero de configuración, pide confirmación y lo aplica de forma idempotente (las entradas llevan la marca `ballesterm`). "Uninstall" las retira. Fuera de ballesterm (sin `BALLESTERM_PANE_ID`), `ballesterm-hook` no hace nada.
- **Máquina de estados** por sesión, con clave `(pane_id, agent, session_id)`. Transiciones: `Working ⇄ Waiting/NeedsPermission → Done → Working`, y cualquier estado → `Exited` cuando muere el proceso. "Done" se convierte en "Waiting for your message" si el agente sigue vivo más de 2 s tras Stop, salvo que el adaptador diga lo contrario (configurable).

### 6.10 Puertos

- **Activación:** solo con la sección Puertos visible. Escanea cada 2 s, con uno inmediato al abrirla.
- **Enumeración:**
  - `proc_listpids` de los procesos del usuario y, por cada uno, `proc_pidinfo(PROC_PIDLISTFDS)`.
  - Para los fd de socket, `proc_pidfdinfo(PROC_PIDFDSOCKETINFO)`, filtrando TCP en estado `LISTEN` (IPv4/IPv6). Se deduplica por puerto.
  - Para no repetir llamadas, hay una caché de `(pid, start_time)`: solo se reconsultan los fd de procesos nuevos y, cada 10 s, todos.
- **Clasificación web:** se abre un `TcpStream` a `127.0.0.1:port` (o `[::1]`) con 200 ms de timeout y se envía `HEAD / HTTP/1.0\r\nHost: localhost\r\n\r\n`. Cualquier respuesta que empiece por `HTTP/` lo marca como web. El resultado se guarda por `(pid, port)` mientras viva el proceso.
- **Atribución a un panel:** se recorre la cadena de `ppid` hasta encontrar el pid de un shell de ballesterm.
- **Comando y cwd:** `KERN_PROCARGS2` y `proc_pidinfo(PROC_PIDVNODEPATHINFO)`.

### 6.11 Protocolo IPC (JSON por líneas, `"v":1`)

Principal → auxiliar:

```json
{"t":"hello","v":1}
{"t":"panes","panes":[{"pane":"9f…","shell_pid":4312,"running":true}]}
{"t":"ports.watch","on":true}
{"t":"signal","pid":5120,"sig":"TERM"}
```

Auxiliar → principal:

```json
{"t":"ports","web":[{"port":3000,"pid":5120,"name":"node","cmd":"next dev","cwd":"/Users/a/Dev/web","pane":"9f…"}],"other":[{"port":5432,"pid":88,"name":"postgres"}]}
{"t":"agent","pane":"9f…","agent":"claude","session":"abc","state":"working","step":"Read README.md","title":"Refactor auth","ts":1764850000}
{"t":"quota","agent":"claude","windows":[{"id":"five_hour","used":42.0,"resets_at":1764860000,"minutes":300}],"ts":1764850000}
{"t":"signal.result","pid":5120,"ok":true,"exited":true}
{"t":"error","msg":"…"}
```

Hook → auxiliar (`hooks.sock`, una línea por conexión):

```json
{"t":"hook","agent":"claude","pane":"9f…","event":"Stop","payload":{…}}
```

### 6.12 Render de la terminal en GPUI

- Elemento personalizado `TerminalElement` (como `terminal_view` de Zed). En `prepaint`:
  - Toma un snapshot de las filas visibles de `Term` bajo el lock, copiando solo las celdas visibles.
  - Construye tramos de estilo por fila y conforma el texto con `text_system().shape_line`, con una **caché por fila** indexada por el hash del contenido. Solo se reconforman las filas que cambian.
- En `paint`: quads de fondo (agrupando celdas contiguas con el mismo color), filas de texto, decoraciones de bloque (cabeceras, tinte rojo, borde), selección, coincidencias de búsqueda, cursor y subrayado de enlaces.
- **Filas virtuales:** las cabeceras de bloque se intercalan como filas de visualización que no existen en la rejilla. Un mapa `DisplayRow ↔ AbsLine` resuelve el scroll, la selección y el ratón. Las filas del prompt (`A..B`) se ocultan.
- **Editor de entrada:** superpuesto en la posición del bloque abierto, como un elemento de texto propio de `bt-ui` sobre el modelo de `bt-input`.
- **Cursor parpadeante** (si está activo): un timer de 530 ms que solo existe mientras la ventana tiene foco. Sin parpadeo, no hay ningún timer.
- **Scroll:** suave en el trackpad (scroll fraccional por píxel) y por líneas con la rueda.

### 6.13 Configuración

`~/.config/ballesterm/config.toml` se recarga en caliente con `notify`. Los errores aparecen como un toast con la línea del fallo y se mantiene la última configuración válida. Ejemplo completo con los valores por defecto:

```toml
language = "system"            # system | en | es

[window]
restore_session = true
new_tab_cwd = "current"        # current | home
confirm_close_running = true
left_sidebar_width = 240
right_sidebar_width = 320

[appearance]
theme = "system"               # nombre de tema o "system"
theme_light = "Catppuccin Latte"
theme_dark = "Catppuccin Mocha"
font_family = "Hack"
font_size = 15
line_height = 1.05
ligatures = false
padding = 16
cursor_style = "bar"           # bar | block | underline
cursor_color = "theme"         # theme | "#RRGGBB"
cursor_blink = false
background_opacity = 1.0
background_blur = false
reduce_motion = "system"       # system | on | off

[terminal]
scrollback_lines = 5000
option_as_alt = "none"         # none | left | right | both
copy_on_select = true
dim_inactive_panes = true
bell = "visual"                # visual | sound | off
prewarm = true
confirm_multiline_paste = true
osc52_clipboard = false

[shell]
program = ""                   # vacío = $SHELL
args = []
integration = true

[input]
mode = "ballesterm"            # ballesterm | shell
history_on_up = true
suggestions = true
completions = true

[history]
max_entries = 100000
ignore = ["*password*", "*TOKEN=*"]

[agents]
notify_waiting = true
notify_done = true
dock_badge = true
enabled = ["claude", "codex", "opencode", "grok", "antigravity", "generic"]

[ports]
scan_interval_ms = 2000
probe_timeout_ms = 200

[wiki]
global_dir = "~/.config/ballesterm/wiki"
project_dir = ".ballesterm/wiki"
open_in = "split_right"        # split_right | split_down | replace
autosave_ms = 500              # espera tras dejar de escribir antes de guardar la nota

[editor]
open_command = ""              # vacío = $EDITOR o app por defecto; p. ej. "code -g {path}:{line}"

[privacy]
secure_keyboard_entry = false

[keybindings]
# "accion.id" = "cmd-shift-a"
# "pane.split_right" = "cmd-d"
```

**Temas:**

- Incluidos: Catppuccin (Latte, Frappé, Macchiato, Mocha), Tokyo Night (Day y Night), One Light/Dark, Solarized Light/Dark, GitHub Light/Dark.
- Personalizados en `~/.config/ballesterm/themes/*.toml`, con 16 colores ANSI más fondo, texto, cursor, selección, acento, error, aviso, éxito y superficies de la UI.
- Un test comprueba que todos los temas cumplen el contraste AA (4,5:1) en texto y fondo.

### 6.14 Internacionalización

- Ficheros Fluent `assets/locales/{en,es}/main.ftl`, embebidos con `include_str!`.
- Toda cadena visible pasa por `t!("id")`, y una comprobación en CI evita literales en `bt-ui`.
- Los tiempos relativos ("1 min ago" / "hace 1 min") y los tamaños se formatean según el idioma.
- Cambiar el idioma en preferencias redibuja sin reiniciar.

### 6.15 Empaquetado

- `scripts/bundle.sh`: `cargo build --release` y después crea `ballesterm.app` con `Info.plist`, icono y los binarios `ballesterm-helper` y `ballesterm-hook` en `Contents/MacOS/`.
- Firma ad hoc con `codesign --force --deep -s -`; las notificaciones necesitan un bundle identificado (`com.ballesterm.app`).
- Opción del menú "Install CLI tools": enlaza `ballesterm-hook` (y un `ballesterm` para abrir ventanas desde la shell, p. ej. `ballesterm open ~/Dev/x`) en `~/.local/bin`. `open` abre una ventana nueva en esa carpeta (la de un fichero, si se da uno); si la app no está en marcha, la arranca (ADR 0005).
- Logs en `~/Library/Logs/ballesterm/`, con rotación diaria y 7 ficheros como máximo. Ante un panic se escribe un `crash-<fecha>.log`.
- Requisito de compilación: Xcode con `xcodebuild -runFirstLaunch` y `xcodebuild -downloadComponent MetalToolchain` (lo necesita `gpui`; ADR 0001).
- El menú nativo cuesta ~3,5 MB de RSS y se instala tras el primer frame para no retrasar el arranque (ADR 0002).

## 7. Optimización de recursos

### 7.1 Principios

1. Nada trabaja si nada cambia: sin bucles de render, sin sondeos con los paneles ocultos y sin timers en reposo.
2. Todo lo que crece con el uso tiene tope: scrollback, bloques, historial, cachés de glifos, filas, preview y completado.
3. Lo caro se carga tarde: syntect, specs de completado e índice de la wiki se cargan en el primer uso.
4. Cerrar libera todo: una pestaña cerrada suelta su `Term`, sus cachés y su PTY, y un test lo verifica.

### 7.2 Memoria por componente (estimación que se valida en la fase 0)

| Componente | Estimación | Notas |
| --- | --- | --- |
| Base GPUI + Metal + atlas de glifos | 32–37 MB (medido) | Fase 0, ADR 0001: ventana vacía, mediana de 5 ejecuciones; ±5 MB de ruido. Roza el umbral de §11 |
| Panel de terminal vacío (200×50) | \~0,3 MB (medido: 0,32 MB a 120×40) | La rejilla visible y las estructuras. Fase 1, ADR 0002 |
| Menú nativo de macOS | \~3,5 MB (medido) | Fase 1, ADR 0002 |
| Scrollback caliente | \~24 B/celda | La celda de `alacritty_terminal` es grande: 1000 líneas × 120 columnas ≈ 2,9 MB |
| Scrollback frío | \~1–3 B/celda | Ver más abajo |
| Caché de filas conformadas | ≤ 8 MB por ventana | Visibles + 2 pantallas por panel (§5.1) |
| Historial SQLite | \~1–2 MB | Caché de páginas limitada (`PRAGMA cache_size`) |
| Resaltado | ≈ 0 MB | Tokenizador propio (shell y datos); no se usa syntect (ADR 0007 §6e) |
| Índice de la wiki | < 1 MB por cada 1000 notas | Índice invertido en memoria |

**Scrollback en dos niveles** (fase 6, solo si la medición lo justifica; **decidido no implementarlo**, ADR 0007 §6h):

- `alacritty_terminal` guarda las últimas 1000 líneas (caliente).
- Antes de que una línea se descarte, el `Handler` envoltorio la copia a un almacén frío: *runs* de texto + atributos y, en bloques de 256 líneas, comprimido con LZ4.
- El total respeta `scrollback_lines`.
- Al subir más allá de lo caliente, se descomprime bajo demanda en una vista de solo lectura. La búsqueda y la selección cubren ambos niveles.
- Sin esta fase, 5000 líneas × 120 columnas ≈ 14 MB por panel lleno.

### 7.3 CPU

- El reactor duerme en `kevent` sin timeout.
- La UI solo despierta por un evento de entrada, un `notify` del reactor, un mensaje del auxiliar o un timer activo (parpadeo, marquesina con hover o spinners de pestañas con un agente trabajando, a 10 fps como máximo).
- Los spinners de agente se pintan a 10 fps y solo si la fila es visible.
- El auxiliar en reposo, con Puertos oculto y sin comandos en ejecución, no tiene timers. Solo atiende el socket de hooks.

## 8. Usabilidad y accesibilidad

- **Teclado primero:** toda acción tiene id y se puede lanzar desde la paleta. Los paneles laterales muestran la leyenda de teclas en el pie.
- **Información al pasar el ratón** en lugar de ventanas: preview de archivos, títulos completos y tooltips con atajos.
- **Feedback no intrusivo:** toasts de 3 s abajo a la derecha, apilables y descartables con `esc`. Los diálogos se reservan para acciones destructivas.
- **Estados vacíos explícitos** en Agentes, Puertos, Wiki ("No notes yet · ⌘⌥N to create one") y búsquedas.
- **Accesibilidad:**
  - Contraste AA verificado en los temas.
  - `⌘+`/`⌘−` para el tamaño de fuente.
  - "Reducir movimiento" desactiva marquesina, spinners animados y scroll suave.
  - Foco visible en todos los controles.
  - VoiceOver: el texto de la rejilla se expone como área de texto de solo lectura. Es la parte más limitada de GPUI: la fase 6 entrega un único elemento por ventana (sin roles por barra, pestaña o panel ni avisos de salida nueva); ver ADR 0007 §6g.

## 9. Plan de implementación

Cada fase deja una terminal usable y se cierra con un criterio medible. Desde la fase 0, `ballesterm-bench` se ejecuta en todas las fases y se considera fallo cualquier regresión de rendimiento superior al 5 % (§5.1).

**Fase 0 — Prototipo y validación de GPUI (1–2 semanas).**

- App GPUI mínima con:
  - Ventana sin barra de título.
  - Barra izquierda con lista vertical y árbol fijo.
  - Un `TerminalElement` con `alacritty_terminal` y un PTY.
  - Una vista markdown simple.
  - Un widget de input propio.
- Primera versión de `ballesterm-bench`: latencia tecla→frame, throughput, RSS en reposo y arranque. Medición de `mimalloc` y `target-cpu=native`.
- Criterio: RAM en reposo, latencia y throughput medidos y registrados. Decisión documentada: seguir con GPUI o cambiar la capa de vistas.

**Fase 1 — Núcleo de terminal.**

- Workspace, `bt-term` (PTY, reactor, prescáner, wrapper), `bt-config` básico, una ventana y una pestaña, render completo de la rejilla, selección, copiar y pegar, scroll y redimensionado.
- Camino de baja latencia (§5.1): escritura directa al PTY desde el hilo de UI y modo interactivo.
- Empaquetado `.app` con firma ad hoc, logs y crash logs.
- Criterio: Claude Code, vim, htop, tmux y `vttest` (secciones principales) se ven bien; ≤ 40 MB en reposo; 0 % de CPU en reposo.
- Resultado (ADR 0002): latencia p99 de 10,8 ms, `cat` de 100 MB en 0,71 s, 0 frames en reposo y ~0,3 MB por sesión. Reposo en 44 MB por el menú nativo (~3,5 MB, mantenido por decisión) y la deriva del entorno.

**Fase 2 — Pestañas, paneles y configuración.**

- Pestañas verticales (título por cwd, marquesina, reordenar), árbol de paneles, atajos, `config.toml` con recarga en caliente, temas, fuentes, i18n, sesión restaurable, PTY precalentado.
- Criterio: 10 pestañas ≤ 60 MB; nueva pestaña < 50 ms.

**Fase 3 — Bloques, editor de entrada e historial.**

- Integración zsh/bash/fish, bloques, editor nativo, historial SQLite con `↑` y `⌃R`, sugerencias fantasma, completado (comandos, rutas, git, scripts, specs), búsqueda en el panel.
- Criterio: códigos de salida correctos en los tres shells, también con oh-my-zsh y p10k; completado < 30 ms p95.

**Fase 4 — Barra derecha: Agentes y Puertos.**

- Auxiliar, IPC, `ballesterm-hook`, adaptadores (Claude, Codex, OpenCode, Grok, genérico), instalador de integraciones, panel de Agentes, panel de Puertos, toasts, notificaciones, insignia del Dock, Actividad, CLI `ballesterm open` y enlaces en `~/.local/bin`.
- Criterio: estados correctos con Claude Code y Codex; 0 % de CPU con los paneles ocultos; el auxiliar se reinicia tras un `kill -9`.

**Fase 5 — Wiki.**

- Raíces global y de proyecto, árbol, vista de lectura, editor, envío de comandos, parámetros, "Run all", guardar bloque como nota, ⌘P y búsqueda de texto completo.
- Criterio: un runbook con parámetros se ejecuta de principio a fin con "Run all" en el panel correcto y se detiene al fallar un paso; los cambios externos se reflejan en < 500 ms.

**Fase 6 — Pulido.**

- Preview de archivos, paleta de comandos, scrollback frío (si hace falta), Kitty keyboard protocol, imágenes en notas, accesibilidad y VoiceOver, Secure Keyboard Entry.
- Criterio: test de 24 h con crecimiento < 10 %.

## 10. Estrategia de pruebas

1. **Unitarias:** prescáner OSC (secuencias partidas y anidadas), tokenizador, parámetros `{{}}` y escapado `|q`, parseo de notas y frontmatter, máquina de estados de agentes, clasificación de puertos, migraciones del historial y fusión de configuración.
2. **Snapshots de rejilla:** sesiones PTY grabadas (bytes con marcas de tiempo) en `tests/fixtures/`, reproducidas contra `Term`. Se compara el texto y los atributos de la rejilla final (`insta`). Incluye salidas de Claude Code, vim, htop y `ls --color`.
3. **Integración de shells:** zsh, bash y fish reales en un PTY sin interfaz, con dotfiles de prueba (vacíos, oh-my-zsh, p10k, starship). Se verifica la secuencia A/B/C/D, el cwd y el código de salida.
4. **Soak de memoria:** `ballesterm --soak 24h` abre 10 pestañas y lanza cada pocos segundos scripts con salida variada, aperturas y cierres de pestañas y cambios de tema. Registra `phys_footprint` cada minuto y falla si crece más del 10 % tras el calentamiento.
5. **Rendimiento:** benchmarks `criterion` del parser + wrapper con 100 MB de salida y medición de la latencia tecla → frame con marcas internas.
6. **Manual:** checklist por fase con las TUIs y los agentes reales.

## 11. Riesgos

| Riesgo | Impacto | Mitigación |
| --- | --- | --- |
| La memoria base de GPUI deja poco margen para los 60 MB | Alto | Medir en la fase 0. Si supera 35 MB, revisar presupuestos o cambiar la capa de vistas (aislada por diseño) |
| La API de GPUI cambia | Medio | Versión fijada, actualizaciones deliberadas, GPUI limitado a `bt-ui` |
| Compatibilidad VT incompleta | Alto | `alacritty_terminal`, `vttest`, snapshots con TUIs reales |
| El prescáner OSC desalinea la posición de los bloques | Medio | Tests de secuencias partidas. Alternativa: fork mínimo de `alacritty_terminal` con un callback para OSC desconocidas |
| El editor nativo choca con hábitos de zle (vi-mode, widgets) | Medio | Modo shell por panel o global (`⌘⇧I`) |
| Integración rota con oh-my-zsh, p10k o starship | Medio | Ocultar el prompt en lugar de modificarlo; scripts idempotentes; tests con esos dotfiles |
| Detección de agentes frágil si cambian sus CLI | Medio | Preferir hooks oficiales; adaptadores aislados y desactivables |
| Celda de 24 B: el scrollback lleno pesa | Medio | Scrollback en dos niveles en la fase 6 |
| Notificaciones sin firma de desarrollador | Bajo | Firma ad hoc con bundle id; alternativa con `osascript` si falla |
| Mantenimiento de software de un solo usuario | Medio | Alcance acotado a esta especificación; nada que no se use a diario |
| Coste de construir widgets propios (sobre todo el editor de texto) | Medio | Alcance mínimo por widget. El editor de notas es texto plano con resaltado, sin funciones de IDE. Se construye en la fase 5, cuando el resto ya está estable |
| Regresiones de rendimiento silenciosas | Alto | `ballesterm-bench` con umbral del 5 % desde la fase 0 (§5.1) |

## 12. Preguntas abiertas

No queda ninguna. Las tres anteriores quedan resueltas en §0: widgets propios, modo clásico en SSH y "Run all" con parada en el primer fallo. Las decisiones que dependen de mediciones (base de memoria de GPUI, `mimalloc`, scrollback frío y PGO) se toman con los datos de `ballesterm-bench`.

## 13. Inventario de funcionalidades

Prioridad: **P0** imprescindible para usarla a diario, **P1** importante, **P2** deseable.

| ID | Funcionalidad | Fase | Prioridad |
| --- | --- | --- | --- |
| F01 | Ventana nativa sin barra de título, semáforos integrados | 1 | P0 |
| F02 | Emulación xterm-256color, truecolor, ratón, bracketed paste, OSC 8, DEC 2026 | 1 | P0 |
| F03 | Render GPU bajo demanda (0 frames en reposo) | 1 | P0 |
| F04 | PTY con reactor único y login shell directo | 1 | P0 |
| F05 | Selección (palabra, línea, rectangular), copiar al seleccionar, ⌘C/⌘V | 1 | P0 |
| F06 | Scroll suave y redimensionado con reflow y SIGWINCH agrupado | 1 | P0 |
| F07 | Scrollback configurable por panel | 1 | P0 |
| F08 | Pestañas verticales en la barra izquierda (título por cwd + rama) | 2 | P0 |
| F09 | Título de pestaña con agente y título de sesión OSC | 2 | P0 |
| F10 | Marquesina en hover y botón × | 2 | P1 |
| F11 | Reordenar pestañas (arrastre y teclado), renombrar, duplicar | 2 | P1 |
| F12 | Paneles divididos vertical/horizontal, redimensionar, zoom, foco | 2 | P0 |
| F13 | Atenuar paneles inactivos | 2 | P2 |
| F14 | `config.toml` con recarga en caliente | 2 | P0 |
| F15 | Temas incluidos y personalizados, modo System claro/oscuro | 2 | P0 |
| F16 | Fuente, tamaño, interlineado, padding, cursor, opacidad, desenfoque | 2 | P1 |
| F17 | Atajos configurables por id de acción | 2 | P1 |
| F18 | UI en inglés y español (Fluent) | 2 | P1 |
| F19 | Múltiples ventanas | 2 | P1 |
| F20 | Restaurar sesión (ventanas, pestañas, paneles, cwd, notas) | 2 | P1 |
| F21 | PTY precalentado para nueva pestaña instantánea | 2 | P2 |
| F22 | Integración con zsh/bash/fish sin tocar dotfiles (OSC 133/7/633) | 3 | P0 |
| F23 | Bloques con cabecera chip (cwd, rama, duración, estado) | 3 | P0 |
| F24 | Bloques fallidos en rojo con borde lateral | 3 | P0 |
| F25 | Acciones de bloque: copiar comando/salida, re-ejecutar, plegar, compartir | 3 | P1 |
| F26 | Navegación entre bloques ⌘↑/⌘↓ | 3 | P1 |
| F27 | Prompt del shell oculto y sustituido por el chip (compatible con p10k/starship) | 3 | P0 |
| F28 | Editor de entrada nativo (multilínea, atajos emacs, resaltado del comando) | 3 | P0 |
| F29 | Modo de entrada shell (zle directo), global o por panel | 3 | P0 |
| F30 | Historial propio en SQLite con importación de zsh/bash/fish | 3 | P0 |
| F31 | Historial con ↑ priorizando el cwd | 3 | P0 |
| F32 | Búsqueda difusa de historial ⌃R | 3 | P1 |
| F33 | Sugerencias fantasma mientras se escribe | 3 | P1 |
| F34 | Completado con Tab: comandos, rutas, git, scripts, ssh, specs | 3 | P1 |
| F35 | Búsqueda en el panel ⌘F (texto y regex) | 3 | P0 |
| F36 | Modo clásico sin integración (ssh, shells desconocidos) | 3 | P0 |
| F37 | Proceso auxiliar aislado con reinicio automático | 4 | P0 |
| F38 | Panel de Agentes con estados, paso en curso y tiempo relativo | 4 | P0 |
| F39 | Adaptadores Claude Code, Codex, OpenCode, Grok y genérico | 4 | P0 |
| F40 | Instalador y desinstalador de integraciones de agentes con diff | 4 | P1 |
| F41 | Parar agente e ir a la sesión; ⌘⇧J al agente que espera | 4 | P0 |
| F42 | Notificaciones del sistema e insignia del Dock por agentes esperando | 4 | P1 |
| F43 | Panel de Puertos (web y otros), abrir, copiar, parar, ir al panel | 4 | P0 |
| F44 | Toasts no intrusivos | 4 | P1 |
| F45 | Popover de Actividad (RAM/CPU por proceso y pestaña, diagnóstico) | 4 | P2 |
| F46 | Wiki: raíces global y de proyecto en la barra izquierda | 5 | P0 |
| F47 | Wiki: vista de lectura markdown con resaltado de código | 5 | P0 |
| F48 | Wiki: editor integrado con guardado automático y detección de conflictos | 5 | P0 |
| F49 | Wiki: insertar o ejecutar bloques de comandos en el panel activo | 5 | P0 |
| F50 | Wiki: parámetros `{{arg}}` con formulario, valores por defecto, opciones y escapado | 5 | P0 |
| F51 | Wiki: guardar bloque de terminal como nota | 5 | P1 |
| F52 | Wiki: ⌘P difuso y búsqueda de texto completo | 5 | P1 |
| F53 | Wiki: enlaces relativos y `[[wikilinks]]` | 5 | P2 |
| F54 | Wiki: gestión de ficheros (crear, renombrar, mover, borrar a Papelera) | 5 | P1 |
| F55 | Previsualización de archivos al pasar el ratón (con `:línea`) | 6 | P1 |
| F56 | Abrir rutas y URLs con ⌘+clic (`editor.open_command`) | 6 | P1 |
| F57 | Paleta de comandos ⌘K con vista previa de temas | 6 | P1 |
| F58 | Modal de preferencias navegable con teclado, escribiendo `config.toml` | 6 | P1 |
| F59 | Scrollback en dos niveles comprimido (LZ4) | 6 | P2 |
| F60 | Kitty keyboard protocol | 6 | P2 |
| F61 | Imágenes locales en notas y miniaturas en la preview | 6 | P2 |
| F62 | Accesibilidad: contraste AA, Reducir movimiento, VoiceOver | 6 | P1 |
| F63 | Secure Keyboard Entry | 6 | P2 |
| F64 | CLI `ballesterm open <ruta>` y enlaces en `~/.local/bin` | 4 | P2 |
| F65 | Empaquetado `.app` con firma ad hoc, logs y crash logs | 1 | P0 |
| F66 | Wiki: "Run all" secuencial con parada en el primer fallo, progreso y reintento | 5 | P1 |
| F67 | Harness de rendimiento `ballesterm-bench` con detección de regresiones | 0 | P0 |
| F68 | Camino de baja latencia: escritura directa al PTY y modo interactivo | 1 | P0 |

## Fuentes

- [Anthropic va a salir a bolsa (y tengo dudas)](https://www.youtube.com/watch?v=fvY3OEIer3M&t=586s), midudev, YouTube, 18 nov 2026, fragmento 9:46–14:10.
- Zed: `crates/gpui` y `crates/terminal_view` (referencia de terminal sobre GPUI + `alacritty_terminal`).
- Especificación de secuencias semánticas FinalTerm / OSC 133 y extensiones OSC 633 de VS Code.
