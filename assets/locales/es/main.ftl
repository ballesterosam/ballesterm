# Cadenas de la interfaz (español). Los ids deben coincidir con en/main.ftl.
app-name = ballesterm

tab-new = Nueva pestaña
tab-close = Cerrar pestaña
tab-close-others = Cerrar las demás
tab-rename = Renombrar
tab-duplicate = Duplicar
tab-move-to-window = Mover a ventana nueva
tabs-heading = PESTAÑAS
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
