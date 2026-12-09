# Cadenas de la interfaz (español). Los ids deben coincidir con en/main.ftl.
app-name = ballesterm

tab-new = Nueva pestaña
tab-close = Cerrar pestaña
tab-close-others = Cerrar las demás
tab-rename = Renombrar
tab-duplicate = Duplicar
tab-move-to-window = Mover a ventana nueva
tab-default-title = shell

pane-split-right = Dividir a la derecha
pane-split-down = Dividir hacia abajo
pane-close = Cerrar panel
pane-zoom = Alternar zoom

process-exited = [Proceso terminado { $code }] · ⏎ para reiniciar · ⌘W para cerrar

confirm-close-running = Hay un proceso en ejecución. ¿Cerrar de todos modos?
confirm-quit-running = Hay procesos en ejecución. ¿Salir de todos modos?
confirm-ok = Cerrar
confirm-cancel = Cancelar

config-error = Error de configuración: { $message }
config-reloaded = Configuración recargada
theme-error = Error de tema: { $message }

menu-about = Acerca de ballesterm
menu-quit = Salir de ballesterm
menu-edit = Edición
menu-copy = Copiar
menu-paste = Pegar
menu-select-all = Seleccionar todo
menu-shell = Shell
menu-new-window = Nueva ventana
menu-close = Cerrar

time-now = ahora mismo
time-minutes = hace { $n } min
time-hours = hace { $n } h
time-days = hace { $n } d

# Bloques
block-exit = ✗ exit { $code }
block-collapsed = ▸ { $lines } líneas plegadas

# Historial
history-import-title = ¿Importar el historial de tu shell?
history-import-detail = Se encontró historial de { $shells }. Impórtalo una vez en ballesterm para que ↑ y ⌃R lo encuentren.
history-import-yes = Importar
history-import-no = Ahora no

# Editor de entrada
history-search-title = Buscar en el historial
history-search-empty = Sin coincidencias
history-search-hint = ↑↓ elegir · ⏎ insertar · esc cerrar
complete-hint = Tab/⇧Tab/↑↓ elegir · ⏎ insertar · esc cerrar

# Búsqueda en el panel
find-placeholder = Buscar
find-none = Sin resultados
find-count = { $current } de { $total }
find-invalid = Regex no válida
find-case = Aa
find-regex = .*

# Barra derecha: Agentes
agents-heading = Agentes
agents-heading-working = Agentes · { $n } trabajando
agents-heading-waiting = Agentes · { $n } esperando
agents-empty = No hay agentes en ejecución
agents-install-link = Instalar integraciones de agentes…
agents-uninstall-link = Quitar integraciones
agents-helper-down = Reiniciando el auxiliar…
agents-state-working = Trabajando
agents-state-waiting = Esperando tu mensaje
agents-state-permission = Necesita permiso
agents-state-done = Terminado
agents-state-error = Error
agents-state-exited = Cerrado
agents-stop = Parar
agents-go = Ir a la sesión
agents-hint = ↑↓ elegir · ⏎ ir · s parar · esc volver
agents-install-title = ¿Instalar las integraciones de agentes?
agents-uninstall-title = ¿Quitar las integraciones de agentes?
agents-install-detail = ballesterm editará estos ficheros (queda una copia como *.ballesterm.bak):
agents-diff-more = … { $n } líneas más (diff completo en { $path })
agents-install-yes = Instalar
agents-uninstall-yes = Quitar
agents-install-nothing = Nada que cambiar: las integraciones ya están
agents-install-done = Integraciones instaladas: { $names }
agents-uninstall-done = Integraciones quitadas: { $names }
agents-install-skipped = Omitido: { $details }
agents-install-failed = No se pudo escribir { $path }: { $error }
agents-no-hook = No se encuentra ballesterm-hook junto a la app
agents-stop-sent = Interrupción enviada a { $name }
quota-heading = Cuota de uso
quota-window-hours = { $n } h
quota-window-days = { $n } d
quota-window-week = Semana
quota-resets = ↻ { $t }
quota-reset-done = reiniciada

# Barra derecha: Puertos
ports-heading = Puertos
ports-heading-web = Puertos · { $n } servidores web
ports-looking = Buscando servidores…
ports-none = No hay servidores web en marcha
ports-show-other = › { $n } puertos más (no web)
ports-hide-other = ⌄ { $n } puertos más (no web)
ports-stopping = Deteniendo…
ports-force = Sigue activo · x para forzar
ports-stopped = Detenido :{ $port } ({ $name })
ports-hint = ↑↓ elegir · ⏎ abrir · c copiar · x parar · g ir · o otros · esc volver

# Notificaciones del sistema
notify-waiting = { $agent } te está esperando
notify-permission = { $agent } necesita tu permiso
notify-done = { $agent } ha terminado

# Actividad
activity-heading = Actividad (últimos 5 min)
activity-main = ballesterm
activity-helper = Auxiliar
activity-tabs = Pestañas
activity-tab = { $mem } · { $ptys } PTY · { $children } hijos
activity-na = —
activity-copy = Copiar diagnóstico
activity-copied = Diagnóstico copiado

# Herramientas de línea de órdenes
menu-install-cli = Instalar herramientas de línea de órdenes…
cli-done = Instalado { $names } en { $dir }
cli-path = Añade { $dir } a tu PATH
cli-skipped = Omitido: { $why }
cli-failed = No se pudo enlazar { $name }: { $error }
cli-none = No se encuentran las herramientas junto a la app

# Wiki
left-tab-tabs = Pestañas
left-tab-wiki = Wiki
wiki-root-project = Proyecto · { $name }
wiki-root-global = Global
wiki-empty = Aún no hay notas. Pulsa + para crear una.
wiki-new-note = Nueva nota
wiki-new-folder = Nueva carpeta
wiki-rename = Renombrar
wiki-trash = Mover a la Papelera
wiki-reveal = Mostrar en Finder
wiki-new-note-in = Nueva nota en { $dir }
wiki-new-folder-in = Nueva carpeta en { $dir }
wiki-rename-title = Renombrar { $name }
wiki-note-placeholder = Nombre de la nota
wiki-folder-placeholder = Nombre de la carpeta
wiki-exists = «{ $name }» ya existe
wiki-invalid-name = Nombre no válido
wiki-error = Wiki: { $error }
wiki-trashed = «{ $name }» movida a la Papelera
wiki-no-root = No hay carpeta de wiki disponible

# Panel de nota
note-missing = Nota no encontrada: { $path }
note-error = No se pudo leer la nota: { $error }
note-too-large = La nota es demasiado grande para mostrarla
note-link-missing = No se encontró ninguna nota para «{ $name }»
note-link-external = No se pudo abrir «{ $url }»
note-edit = Editar
note-read = Leer
note-unsaved = Sin guardar
note-conflict = El fichero ha cambiado en disco mientras editabas.
note-conflict-reload = Recargar
note-conflict-keep = Mantener los míos
note-insert = ▶ Insertar
note-run = ⏎ Ejecutar
note-run-all = ▶▶ Ejecutar todo
note-run-form-go = Ejecutar
note-run-progress = Ejecutando… { $done }/{ $total }
note-run-confirm = ¿Ejecutar «{ $step }»?
note-run-failed = «{ $step }» falló (salida { $code })
note-run-done = Todos los pasos terminaron
note-run-aborted = Cancelado
note-run-yes = Ejecutar
note-run-skip = Omitir
note-run-retry = Reintentar
note-run-continue = Continuar
note-run-abort = Parar
note-run-close = Cerrar
note-busy = La terminal está ocupada
note-altscreen = La terminal muestra un programa a pantalla completa
note-exited = La terminal ha terminado
note-no-integration = Ejecutar todo necesita la integración del shell en la terminal
quick-open-placeholder = Abrir nota…
quick-search-placeholder = Buscar en las notas…
quick-empty = Sin resultados
save-heading = Guardar en la wiki
save-title-placeholder = Título de la nota
save-destination = Guardar en:
save-output-off = Solo el comando
save-output-on = Comando y salida (últimas { $lines } líneas)
save-go = Guardar
save-no-root = No hay carpeta de wiki disponible
save-default-title = Comando guardado
save-done = Guardada «{ $name }»
save-failed = No se pudo guardar la nota: { $error }
block-btn-copy = ⧉ Copiar bloque
block-btn-note = ▤ Guardar como nota
wiki-create-project = + Crear wiki para { $name }
wiki-project-created = Wiki del proyecto creada en { $dir }
wiki-move-global = Mover a la wiki global
wiki-move-project = Mover a la wiki del proyecto
menu-secure-input-on = Activar teclado seguro
menu-secure-input-off = Desactivar teclado seguro
palette-placeholder = Escribe un comando, pestaña, nota o tema…
palette-kind-tab = Pestaña
palette-kind-theme = Tema
palette-theme = Tema: { $name }
act-app-quit = Salir de ballesterm
act-window-new = Nueva ventana
act-tab-new = Nueva pestaña
act-tab-close = Cerrar pestaña
act-tab-next = Pestaña siguiente
act-tab-prev = Pestaña anterior
act-tab-move-up = Mover pestaña arriba
act-tab-move-down = Mover pestaña abajo
act-tab-goto-1 = Ir a la pestaña 1
act-tab-goto-2 = Ir a la pestaña 2
act-tab-goto-3 = Ir a la pestaña 3
act-tab-goto-4 = Ir a la pestaña 4
act-tab-goto-5 = Ir a la pestaña 5
act-tab-goto-6 = Ir a la pestaña 6
act-tab-goto-7 = Ir a la pestaña 7
act-tab-goto-8 = Ir a la pestaña 8
act-tab-goto-9 = Ir a la pestaña 9
act-pane-close = Cerrar panel
act-pane-split-right = Dividir panel a la derecha
act-pane-split-down = Dividir panel hacia abajo
act-pane-focus-left = Enfocar panel izquierdo
act-pane-focus-right = Enfocar panel derecho
act-pane-focus-up = Enfocar panel superior
act-pane-focus-down = Enfocar panel inferior
act-pane-resize-left = Redimensionar panel a la izquierda
act-pane-resize-right = Redimensionar panel a la derecha
act-pane-resize-up = Redimensionar panel hacia arriba
act-pane-resize-down = Redimensionar panel hacia abajo
act-pane-zoom = Ampliar panel
act-sidebar-toggle-left = Mostrar u ocultar la barra lateral
act-sidebar-agents = Mostrar agentes
act-app-activity = Mostrar actividad
act-sidebar-ports = Mostrar puertos
act-agent-jump-waiting = Ir al agente que espera
act-sidebar-wiki = Mostrar la wiki
act-wiki-new-note = Nota nueva
act-wiki-new-folder = Carpeta nueva de la wiki
act-wiki-open = Abrir nota…
act-wiki-search = Buscar en las notas…
act-agents-install = Instalar hooks de agentes
act-agents-uninstall = Desinstalar hooks de agentes
act-font-increase = Aumentar el tamaño de letra
act-font-decrease = Reducir el tamaño de letra
act-font-reset = Restablecer el tamaño de letra
act-edit-copy = Copiar
act-edit-paste = Pegar
act-edit-select-all = Seleccionar todo
act-block-prev = Bloque anterior
act-block-next = Bloque siguiente
act-block-copy-output = Copiar la salida del bloque
act-block-copy-command = Copiar el comando del bloque
act-block-copy-both = Copiar comando y salida del bloque
act-block-rerun = Repetir bloque
act-block-toggle-fold = Plegar o desplegar bloque
act-block-share = Compartir bloque
act-block-save-to-wiki = Guardar bloque en la wiki
act-panel-clear = Limpiar panel
act-input-toggle-mode = Cambiar modo de entrada (editor / shell)
act-find-open = Buscar en el panel
act-find-next = Buscar siguiente
act-find-prev = Buscar anterior
act-find-toggle-case = Buscar: distinguir mayúsculas
act-find-toggle-regex = Buscar: expresión regular
preview-dir = Directorio
preview-image = Imagen
preview-binary = Archivo binario
preview-lines = { $n } líneas
preview-more = … y { $n } más
note-image-loading = Cargando imagen…
note-image-failed = No se pudo cargar la imagen: { $path }
note-image-remote = Imagen remota (no se descarga): { $name }
a11y-terminal = Terminal: { $title }

# Sesiones guardadas
menu-sessions = Sesiones
menu-session-save = Guardar la pestaña actual como sesión…
menu-session-delete = Eliminar sesión
menu-session-none = No hay sesiones guardadas
session-save = Guardar sesión…
session-heading = Guardar sesión
session-name-placeholder = Nombre de la sesión
session-overwrite = Ya existe una sesión con ese nombre y se sustituirá
session-go = Guardar
session-saved = Sesión «{ $name }» guardada
session-save-failed = Esta pestaña no se puede guardar como sesión
session-deleted = Sesión «{ $name }» eliminada
session-missing = La sesión «{ $name }» ya no existe
session-delete = Eliminar sesión
session-delete-confirm = ¿Eliminar la sesión «{ $name }»? No se puede deshacer.
session-delete-ok = Eliminar

# Menú Ver
menu-view = Ver
menu-panel-tabs = Abrir o cerrar pestañas
menu-panel-wiki = Abrir o cerrar la wiki
menu-panel-ports = Abrir o cerrar puertos
menu-panel-agents = Abrir o cerrar agentes
