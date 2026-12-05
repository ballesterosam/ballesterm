//! Envío de bloques de una nota a la terminal y «Run all» (§3.7). Submódulo de `workspace`.
//!
//! La lógica de pasos es `bt_wiki::runall` (pura). Aquí solo se elige el terminal destino, se envía
//! y se escuchan los fines de comando (OSC 133;D) para avanzar.

use super::*;
use crate::note::{NoteEvent, RunCtl, RunPrompt, RunView};
use crate::terminal::RunState;
use bt_wiki::runall::{Action, RunAll, Step};

/// Un «Run all» en curso, ligado al panel de la nota que lo lanzó.
pub(super) struct RunSession {
    machine: RunAll,
    terminal: Entity<TerminalView>,
    _sub: Subscription,
}

enum Sent {
    Yes,
    Wait,
    Fail,
}

impl Workspace {
    /// Terminal destino de una nota: el último terminal enfocado de su pestaña.
    fn note_terminal(&self, note: PaneId) -> Option<Entity<TerminalView>> {
        self.tabs.iter().find(|t| t.notes.contains_key(&note)).map(|t| t.terminal().clone())
    }

    fn note_view(&self, note: PaneId) -> Option<Entity<crate::note::NoteView>> {
        self.tabs.iter().find_map(|t| t.notes.get(&note)).map(|n| n.view.clone())
    }

    /// Aviso si la terminal no admite comandos ahora; `None` si se puede enviar.
    fn run_block_reason(state: RunState) -> Option<String> {
        match state {
            RunState::Ready | RunState::NoIntegration => None,
            RunState::Busy => Some(t!("note-busy")),
            RunState::AltScreen => Some(t!("note-altscreen")),
            RunState::Exited => Some(t!("note-exited")),
        }
    }

    pub(super) fn note_exec(&mut self, note: PaneId, command: &str, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.note_terminal(note) else { return };
        if let Some(why) = Self::run_block_reason(term.read(cx).run_state()) {
            return self.show_toast(why.into(), cx);
        }
        term.update(cx, |t, cx| t.send_command(command, run, cx));
        if !run {
            window.focus(&term.focus_handle(cx));
        }
    }

    pub(super) fn start_run_all(&mut self, note: PaneId, steps: Vec<Step>, cx: &mut Context<Self>) {
        let (Some(term), Some(view)) = (self.note_terminal(note), self.note_view(note)) else { return };
        if self.runs.contains_key(&note) {
            return;
        }
        let blocked = match term.read(cx).run_state() {
            RunState::NoIntegration => Some(t!("note-no-integration")),
            s => Self::run_block_reason(s),
        };
        if let Some(why) = blocked {
            view.update(cx, |v, cx| v.set_run(Some(RunView { states: vec![], prompt: RunPrompt::Blocked(why), progress: (0, 0) }), cx));
            return;
        }
        let sub = cx.subscribe(&term, move |ws, _, ev: &TerminalEvent, cx| match ev {
            TerminalEvent::CommandFinished(code) => {
                if let Some(r) = ws.runs.get_mut(&note) {
                    r.machine.on_finished(*code);
                }
                ws.run_drive(note, cx);
            }
            TerminalEvent::Exited => ws.run_ctl_inner(note, RunCtl::Abort, cx),
            _ => {}
        });
        self.runs.insert(note, RunSession { machine: RunAll::new(steps), terminal: term, _sub: sub });
        self.run_drive(note, cx);
    }

    pub(super) fn run_ctl(&mut self, note: PaneId, ctl: RunCtl, cx: &mut Context<Self>) {
        self.run_ctl_inner(note, ctl, cx);
    }

    fn run_ctl_inner(&mut self, note: PaneId, ctl: RunCtl, cx: &mut Context<Self>) {
        let Some(r) = self.runs.get_mut(&note) else {
            // Sin ejecución viva: el botón «Cerrar» limpia el aviso final.
            if let Some(v) = self.note_view(note) {
                v.update(cx, |v, cx| v.set_run(None, cx));
            }
            return;
        };
        match ctl {
            RunCtl::Confirm(yes) => r.machine.confirm(yes),
            RunCtl::Retry => r.machine.retry(),
            RunCtl::Continue => r.machine.continue_after(),
            RunCtl::Abort => {
                let running = r.machine.states().contains(&bt_wiki::runall::StepState::Running);
                r.machine.abort();
                if running {
                    r.terminal.update(cx, |t, cx| t.interrupt(cx));
                }
            }
        }
        self.run_drive(note, cx);
    }

    /// Avanza la máquina hasta que haya que esperar al terminal o al usuario.
    fn run_drive(&mut self, note: PaneId, cx: &mut Context<Self>) {
        let Some(r) = self.runs.get_mut(&note) else { return };
        let action = r.machine.poll();
        let steps = r.machine.steps().to_vec();
        let prompt = match &action {
            Action::Send(i) => {
                let command = steps[*i].command.clone();
                self.run_send_when_ready(note, *i, command, cx);
                RunPrompt::None
            }
            Action::Wait => RunPrompt::None,
            Action::Confirm(i) => RunPrompt::Confirm(steps[*i].label.clone()),
            Action::Stopped(i, code) => RunPrompt::Stopped { label: steps[*i].label.clone(), code: *code },
            Action::Finished => RunPrompt::Finished,
            Action::Aborted => RunPrompt::Aborted,
        };
        self.run_push(note, prompt, cx);
        if matches!(action, Action::Finished | Action::Aborted) {
            self.runs.remove(&note);
        }
    }

    fn run_push(&mut self, note: PaneId, prompt: RunPrompt, cx: &mut Context<Self>) {
        let Some(view) = self.note_view(note) else {
            self.runs.remove(&note);
            return;
        };
        let snapshot = self.runs.get(&note).map(|r| RunView {
            states: r.machine.steps().iter().zip(r.machine.states()).map(|(s, st)| (s.block, *st)).collect(),
            prompt: prompt.clone(),
            progress: r.machine.progress(),
        });
        // Al terminar, la vista conserva el último estado (✓/✗ por bloque) con el aviso final.
        let snapshot = snapshot.or_else(|| Some(RunView { states: vec![], prompt, progress: (0, 0) }));
        view.update(cx, |v, cx| v.set_run(snapshot, cx));
    }

    /// El shell acepta el comando solo con el prompt listo: tras un 133;D hay unos ms hasta el
    /// siguiente prompt, así que se espera con un temporizador corto (máx. 5 s).
    fn run_send_when_ready(&mut self, note: PaneId, step: usize, command: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for _ in 0..330 {
                let sent = this.update(cx, |ws, cx| ws.try_send_step(note, &command, cx)).unwrap_or(Sent::Fail);
                match sent {
                    Sent::Yes => return,
                    Sent::Wait => cx.background_executor().timer(Duration::from_millis(15)).await,
                    Sent::Fail => break,
                }
            }
            let _ = this.update(cx, |ws, cx| {
                if let Some(r) = ws.runs.get_mut(&note) {
                    let _ = step;
                    r.machine.on_finished(Some(-1));
                }
                ws.run_drive(note, cx);
            });
        })
        .detach();
    }

    fn try_send_step(&mut self, note: PaneId, command: &str, cx: &mut Context<Self>) -> Sent {
        let Some(r) = self.runs.get(&note) else { return Sent::Yes };
        let term = r.terminal.clone();
        match term.read(cx).run_state() {
            RunState::Ready => {
                term.update(cx, |t, cx| t.send_command(command, true, cx));
                Sent::Yes
            }
            RunState::Busy => Sent::Wait,
            _ => Sent::Fail,
        }
    }

    /// Despacho de los eventos de la nota relacionados con la terminal.
    pub(super) fn note_run_event(&mut self, note: PaneId, ev: &NoteEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            NoteEvent::Exec { command, run } => self.note_exec(note, command, *run, window, cx),
            NoteEvent::RunAll(steps) => self.start_run_all(note, steps.clone(), cx),
            NoteEvent::RunCtl(ctl) => self.run_ctl(note, *ctl, cx),
            _ => {}
        }
    }
}
