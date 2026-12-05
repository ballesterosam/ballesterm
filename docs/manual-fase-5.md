# Checklist manual — Fase 5 (Wiki)

Lo que depende de la pantalla o de un shell real y no se puede cubrir con tests automáticos. Las secciones se van rellenando a medida que se cierra cada subfase.

## 1. Modelo (5a)

- [ ] Crear `~/.config/ballesterm/wiki/prueba.md` con el frontmatter de ejemplo del SPEC §3.7 (`title`, `tags`, `params`) y comprobar más adelante (5c) que el título y las etiquetas aparecen.
- [ ] (hecho en 5b si todo va bien) Con `[wiki] global_dir = "~/otra"` en `config.toml`, la wiki global pasa a esa carpeta (5b).
- [ ] Con `project_dir = "docs/wiki"`, la raíz de proyecto usa esa carpeta (5b).

## 2. Barra izquierda y árbol (5b)

- [ ] Arriba de la barra izquierda hay dos pestañas, **Tabs** y **Wiki**; la activa lleva subrayado de acento. En es dicen «Pestañas» y «Wiki».
- [ ] Clic en Wiki muestra el árbol y clic en Tabs vuelve a la lista de pestañas (arrastrar, renombrar y cerrar pestañas siguen funcionando).
- [ ] `⌘⇧E` abre la wiki aunque la barra esté oculta (`⌘B`) y enfoca el árbol; pulsarlo otra vez devuelve el foco al terminal.
- [ ] Cerrar y reabrir la app conserva la vista elegida (Tabs o Wiki).
- [ ] Sin carpeta de wiki global aparece «Aún no hay notas. Pulsa + para crear una.»; `+` en la vista Wiki pide un nombre y crea `~/.config/ballesterm/wiki/<nombre>.md` (la carpeta se crea sola).
- [ ] En un repo con `.ballesterm/wiki/` aparece la raíz `Proyecto · <nombre>` encima de `Global`; al `cd` a otro proyecto (o fuera de uno) el árbol cambia en el acto.
- [ ] Carpetas primero, luego notas, alfabético; las carpetas se pliegan con clic y con `←`/`→`; ↑/↓ mueven la selección; las notas se muestran sin `.md`.
- [ ] Clic derecho en una carpeta: Nueva nota, Nueva carpeta, Renombrar, Mover a la Papelera, Mostrar en Finder. En una nota: sin las dos primeras. En una raíz: solo crear y Mostrar en Finder.
- [ ] `F2` renombra en la propia fila (`⏎` confirma, `esc` cancela); un nombre repetido o con `/` avisa y deja el campo abierto.
- [ ] `⌘⌫` manda la nota a la Papelera de macOS (comprobar «Poner de nuevo» en la Papelera) y sale el aviso.
- [ ] Arrastrar una nota sobre una carpeta (o sobre `Global`/`Proyecto`) la mueve; la carpeta de destino se resalta mientras se arrastra; no se puede soltar una carpeta dentro de sí misma.
- [ ] Editar el árbol desde Finder, `git checkout` u otro editor (crear, renombrar, borrar) se refleja en el árbol casi al instante.
- [ ] Con el árbol abierto y sin tocar nada, `Actividad` (`⌘⇧M`) muestra 0 % de CPU.
- [ ] `⌘⌥N` y `⌘⌥⇧N` crean nota y carpeta en la carpeta seleccionada (o en la raíz de proyecto/global si no hay selección).

## 3. Panel de Nota: lectura (5c)

- [ ] Clic en una nota del árbol la abre a la derecha del panel activo; otro clic en otra nota la sustituye en ese mismo panel; `⌘`+clic la abre en un panel nuevo.
- [ ] Se ven títulos (tamaños distintos), listas (viñetas, numeradas, anidadas), tareas ☑/☐, tablas con alineación, citas, reglas, **negrita**, *cursiva*, ~~tachado~~ y `código`.
- [ ] Los bloques de código muestran su lenguaje o título, `confirm`/`skip` como etiquetas y resaltado (shell: flags, variables, cadenas, comentarios, `{{parámetros}}` destacados). Los bloques ejecutables llevan una marca de acento a la izquierda; el botón ⧉ (al pasar el ratón) copia el bloque.
- [ ] Enlaces: uno relativo (`[x](otra.md)`) y un `[[wikilink]]` abren la nota en el mismo panel; `⌘`+clic en un panel nuevo; uno inexistente avisa; `https://…` abre el navegador; `file:///…` se rechaza con un aviso.
- [ ] Una nota con ~500 bloques se desplaza con fluidez (rueda, ↑↓, PageUp/PageDown, Home/End); `esc` devuelve el foco al terminal.
- [ ] Cambiar el fichero desde fuera (otro editor, `git checkout`) actualiza la nota abierta casi al instante y conserva el desplazamiento.
- [ ] Renombrar o mover la nota abierta desde el árbol hace que el panel la siga; moverla a la Papelera deja «Nota no encontrada».
- [ ] ⌘W en una nota la cierra sin tocar los terminales; ⌘W en el último terminal de la pestaña cierra la pestaña entera (con sus notas).
- [ ] Cerrar y reabrir la app restaura las notas abiertas en su sitio del árbol de paneles.
- [ ] Una nota con frontmatter muestra el título del frontmatter y sus etiquetas (`#deploy`); sin él, el nombre del fichero.
- [ ] Con una nota abierta y sin tocar nada, Actividad muestra 0 % de CPU.

## 4. Editor de notas (5d)

- [ ] `⌘E` (o el botón Editar) abre el editor en el panel de la nota; `⌘E` o `esc` vuelven a lectura. El texto se ve con resaltado: títulos, `código`, bloques ```, listas, enlaces, `{{parámetros}}`, frontmatter apagado.
- [ ] Teclear, borrar, flechas, ⌥←/→ (palabra), ⌘←/→ (línea), ⌘↑/↓ (documento), PageUp/Down, selección con ⇧, doble/triple clic, arrastrar con el ratón. ↑/↓ conservan la columna entre líneas de distinta longitud.
- [ ] ⌘Z / ⇧⌘Z, ⌘X/⌘C/⌘V (el pegado respeta saltos de línea), ⌘A.
- [ ] IME (japonés/chino o acentos con ⌥E): el texto en composición se subraya y se confirma bien.
- [ ] `Enter` en `- item`/`1. item`/`- [ ] tarea`/`> cita` continúa el elemento; en uno vacío lo termina. `Tab`/`⇧Tab` sangran con o sin selección.
- [ ] Líneas largas se ajustan al ancho; al teclear al final de una nota larga, la vista sigue al cursor.
- [ ] Tras ~0,5 s sin teclear aparece «Sin guardar» y desaparece al guardarse; el fichero en disco tiene el cambio. `⌘S` guarda al instante.
- [ ] Editar el fichero desde fuera sin cambios propios actualiza el editor. Con cambios sin guardar aparece la barra «Recargar / Mantener los míos» y ambas opciones funcionan.
- [ ] Una nota abierta en dos paneles refleja los cambios del otro al guardarse.
- [ ] Con el editor abierto y sin teclear, Actividad muestra 0 % de CPU.

## 5. Envío a terminal, parámetros y Run all (5e)

Preparación: una nota `runbook.md` con frontmatter `params: { env: { default: staging, options: [staging, prod] } }`, un bloque `sh` (`echo {{env}}`), uno `sh confirm title="Deploy"`, uno `sh` con `false`, uno `sh` con `echo final`, y uno `sh skip`.

- [ ] Al pasar el ratón por un bloque ejecutable salen ▶ Insertar, ⏎ Ejecutar y ⧉ Copiar. ▶ deja el comando escrito en el prompt del último terminal (con el foco allí); ⏎ lo ejecuta.
- [ ] Un bloque con `{{env}}` y valor por defecto se ejecuta sin preguntar; uno con parámetro sin valor ni defecto abre el formulario (chips de `options` rellenan el campo, Intro envía, `esc` cancela) y recuerda el valor la próxima vez.
- [ ] Bloques de varias líneas se envían como un único pegado (zsh, bash y fish).
- [ ] Con `vim` o `less` abierto en el terminal, ▶/⏎ muestran el aviso «pantalla completa» y no envían nada; con un comando en curso, «La terminal está ocupada».
- [ ] En un terminal con ssh (sin integración): ▶/⏎ sueltos funcionan; «Ejecutar todo» avisa de que necesita integración.
- [ ] `▶▶ Ejecutar todo` muestra siempre el formulario de parámetros; al confirmarlo avanza paso a paso en el terminal correcto, con ⏳/✓ en cada bloque y el progreso.
- [ ] El paso `confirm` pregunta (Ejecutar / Omitir / Parar); Omitir sigue con el siguiente; el bloque `skip` nunca se ejecuta.
- [ ] El paso con `false` detiene la ejecución con «falló (salida 1)»: Reintentar lo repite; Continuar lo da por bueno y sigue; Parar cancela.
- [ ] `esc` durante un paso largo (`sleep 30`) lo interrumpe (⌃C) y cancela el resto.
- [ ] Con el editor abierto (⌘E), `⌘⏎` con el cursor dentro de un bloque lo ejecuta; fuera de uno no hace nada.
- [ ] El terminal sigue usable (escribir, ⌃R, Tab) durante y después de un Run all; Actividad muestra 0 % de CPU en reposo.

## 6. ⌘P, ⌘⇧F y guardar bloque (5f)

- [ ] `⌘P` abre el selector aunque nunca se haya abierto la pestaña Wiki: escribir un trozo del título, de la ruta o una etiqueta (difuso) lista notas de proyecto y globales; ↑/↓ mueven, Intro o clic abren; `esc` o clic fuera lo cierran y devuelven el foco.
- [ ] `⌘⇧F` busca texto completo (mín. 2 letras; varias palabras = todas en la misma línea); cada resultado muestra título y `línea: fragmento`; mayúsculas solo importan si se escriben.
- [ ] Crear o editar una nota fuera de la app y volver a buscar: el resultado aparece sin reiniciar.
- [ ] En un terminal, seleccionar un bloque (`⌘↑`) y pulsar `⌘⌥W`: el diálogo propone el comando como título; cambiar destino (proyecto/global) y «solo comando / comando y salida»; Intro o «Guardar» crea la nota, la abre en edición y muestra el aviso.
- [ ] La nota guardada tiene el comando en un bloque `sh` que se puede ejecutar con ⏎; con salida larga (>200 líneas) conserva las últimas 200 con `… (n)`.
- [ ] Guardar dos veces con el mismo título muestra un error claro (la nota no se pisa).
- [ ] Todo en inglés y español (cambiar `language` en la configuración).

## 7. Retoques tras las pruebas

- [ ] Al seleccionar un bloque (`⌘↑`/`⌘↓` o clic en su cápsula) aparecen en su cabecera «⧉ Copiar bloque» y «▤ Guardar como nota»; ambos funcionan con el ratón (copiar deja `$ comando` + salida en el portapapeles).
- [ ] En un repo sin `.ballesterm/wiki`, la vista Wiki ofrece «+ Crear wiki para <repo>»; al pulsarla aparece la raíz «Proyecto · <repo>» y las notas nuevas pueden ir allí.
- [ ] Menú contextual de una nota o carpeta: «Mover a la wiki global» (si está en la del proyecto) o «Mover a la wiki del proyecto» (si está en la global); conserva la subcarpeta y actualiza la nota si estaba abierta; no aparece en las raíces ni si falta la otra wiki.

