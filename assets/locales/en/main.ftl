# Interface strings (English). Keep ids identical in es/main.ftl.
app-name = ballesterm

tab-new = New tab
tab-close = Close tab
tab-close-others = Close other tabs
tab-rename = Rename
tab-duplicate = Duplicate
tab-move-to-window = Move to new window
tab-default-title = shell

pane-split-right = Split right
pane-split-down = Split down
pane-close = Close pane
pane-zoom = Toggle zoom

process-exited = [Process exited { $code }] · ⏎ to restart · ⌘W to close

confirm-close-running = A process is still running. Close anyway?
confirm-quit-running = There are processes still running. Quit anyway?
confirm-ok = Close
confirm-cancel = Cancel

config-error = Configuration error: { $message }
config-reloaded = Configuration reloaded
theme-error = Theme error: { $message }

menu-about = About ballesterm
menu-quit = Quit ballesterm
menu-edit = Edit
menu-copy = Copy
menu-paste = Paste
menu-select-all = Select All
menu-shell = Shell
menu-new-window = New window
menu-close = Close

time-now = just now
time-minutes = { $n } min ago
time-hours = { $n } h ago
time-days = { $n } d ago

# Bloques
block-exit = ✗ exit { $code }
block-collapsed = ▸ { $lines } lines hidden

# Historial
history-import-title = Import your shell history?
history-import-detail = Found history from { $shells }. Import it once into ballesterm so ↑ and ⌃R can find it.
history-import-yes = Import
history-import-no = Not now

# Editor de entrada
history-search-title = Search history
history-search-empty = No matches
history-search-hint = ↑↓ choose · ⏎ insert · esc close
complete-hint = Tab/⇧Tab/↑↓ choose · ⏎ insert · esc close

# Búsqueda en el panel
find-placeholder = Find
find-none = No results
find-count = { $current } of { $total }
find-invalid = Invalid regex
find-case = Aa
find-regex = .*

# Barra derecha: Agentes
agents-heading = Agents
agents-heading-working = Agents · { $n } working
agents-heading-waiting = Agents · { $n } waiting
agents-empty = No agents running
agents-install-link = Install agent integrations…
agents-uninstall-link = Remove integrations
agents-helper-down = Helper restarting…
agents-state-working = Working
agents-state-waiting = Waiting for your message
agents-state-permission = Needs permission
agents-state-done = Done
agents-state-error = Error
agents-state-exited = Exited
agents-stop = Stop
agents-go = Go to session
agents-hint = ↑↓ select · ⏎ go · s stop · esc back
agents-install-title = Install agent integrations?
agents-uninstall-title = Remove agent integrations?
agents-install-detail = ballesterm will edit these files (a backup is kept as *.ballesterm.bak):
agents-diff-more = … { $n } more lines (full diff in { $path })
agents-install-yes = Install
agents-uninstall-yes = Remove
agents-install-nothing = Nothing to change: integrations are already in place
agents-install-done = Integrations installed: { $names }
agents-uninstall-done = Integrations removed: { $names }
agents-install-skipped = Skipped: { $details }
agents-install-failed = Could not write { $path }: { $error }
agents-no-hook = ballesterm-hook not found next to the app
agents-stop-sent = Interrupt sent to { $name }

# Barra derecha: Puertos
ports-heading = Ports
ports-heading-web = Ports · { $n } web servers
ports-looking = Looking for servers…
ports-none = No web servers running
ports-show-other = › { $n } more ports (not web)
ports-hide-other = ⌄ { $n } more ports (not web)
ports-stopping = Stopping…
ports-force = Still running · x to force quit
ports-stopped = Stopped :{ $port } ({ $name })
ports-hint = ↑↓ select · ⏎ open · c copy · x stop · g go · o other · esc back

# Notificaciones del sistema
notify-waiting = { $agent } is waiting for you
notify-permission = { $agent } needs your permission
notify-done = { $agent } has finished

# Actividad
activity-heading = Activity (last 5 min)
activity-main = ballesterm
activity-helper = Helper
activity-tabs = Tabs
activity-tab = { $mem } · { $ptys } PTY · { $children } child
activity-na = —
activity-copy = Copy diagnostics
activity-copied = Diagnostics copied

# Herramientas de línea de órdenes
menu-install-cli = Install command line tools…
cli-done = Installed { $names } in { $dir }
cli-path = Add { $dir } to your PATH
cli-skipped = Skipped: { $why }
cli-failed = Could not link { $name }: { $error }
cli-none = Command line tools not found next to the app

# Wiki
left-tab-tabs = Tabs
left-tab-wiki = Wiki
wiki-root-project = Project · { $name }
wiki-root-global = Global
wiki-empty = No notes yet. Press + to create one.
wiki-new-note = New note
wiki-new-folder = New folder
wiki-rename = Rename
wiki-trash = Move to Trash
wiki-reveal = Reveal in Finder
wiki-new-note-in = New note in { $dir }
wiki-new-folder-in = New folder in { $dir }
wiki-rename-title = Rename { $name }
wiki-note-placeholder = Note name
wiki-folder-placeholder = Folder name
wiki-exists = “{ $name }” already exists
wiki-invalid-name = Invalid name
wiki-error = Wiki: { $error }
wiki-trashed = Moved “{ $name }” to the Trash
wiki-no-root = No wiki folder available

# Note panel
note-missing = Note not found: { $path }
note-error = Could not read the note: { $error }
note-too-large = The note is too large to display
note-link-missing = No note found for “{ $name }”
note-link-external = Could not open “{ $url }”
note-edit = Edit
note-read = Read
note-unsaved = Unsaved
note-conflict = The file changed on disk while you were editing.
note-conflict-reload = Reload
note-conflict-keep = Keep mine
note-insert = ▶ Insert
note-run = ⏎ Run
note-run-all = ▶▶ Run all
note-run-form-go = Run
note-run-progress = Running… { $done }/{ $total }
note-run-confirm = Run “{ $step }”?
note-run-failed = “{ $step }” failed (exit { $code })
note-run-done = All steps finished
note-run-aborted = Cancelled
note-run-yes = Run
note-run-skip = Skip
note-run-retry = Retry
note-run-continue = Continue
note-run-abort = Stop
note-run-close = Close
note-busy = The terminal is busy
note-altscreen = The terminal is showing a full-screen program
note-exited = The terminal has exited
note-no-integration = Run all needs shell integration in the terminal
quick-open-placeholder = Open note…
quick-search-placeholder = Search in notes…
quick-empty = No results
save-heading = Save to wiki
save-title-placeholder = Note title
save-destination = Save in:
save-output-off = Command only
save-output-on = Command and output (last { $lines } lines)
save-go = Save
save-no-root = No wiki folder available
save-default-title = Saved command
save-done = Saved “{ $name }”
save-failed = Could not save the note: { $error }
block-btn-copy = ⧉ Copy block
block-btn-note = ▤ Save as note
wiki-create-project = + Create wiki for { $name }
wiki-project-created = Project wiki created at { $dir }
wiki-move-global = Move to the global wiki
wiki-move-project = Move to the project wiki
menu-secure-input-on = Enable Secure Keyboard Entry
menu-secure-input-off = Disable Secure Keyboard Entry
