//! Máquina de estados de «Run all» (§3.7): puro, sin GPUI ni terminal.
//!
//! La interfaz la mueve con eventos (`poll`, `confirm`, `on_finished`, `retry`, `continue_after`,
//! `abort`) y ejecuta lo que pide. Pasos con `skip` no entran; los `confirm` piden permiso; se
//! para en el primer código de salida distinto de 0.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Índice del bloque ejecutable en la nota (`ExecBlock::index`).
    pub block: usize,
    pub label: String,
    pub command: String,
    pub confirm: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Running,
    Done,
    Failed(i32),
    Skipped,
}

/// Lo que la interfaz debe hacer ahora.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Enviar el comando del paso `i` a la terminal.
    Send(usize),
    /// Preguntar si se ejecuta el paso `i` (`confirm`).
    Confirm(usize),
    /// Esperando a que termine el paso en curso.
    Wait,
    /// Parado por el fallo del paso `i` con ese código.
    Stopped(usize, i32),
    /// Todo hecho.
    Finished,
    /// Cancelado por el usuario.
    Aborted,
}

#[derive(Clone, Debug)]
pub struct RunAll {
    steps: Vec<Step>,
    states: Vec<StepState>,
    /// Paso para el que ya se concedió la confirmación.
    confirmed: Option<usize>,
    aborted: bool,
}

impl RunAll {
    pub fn new(steps: Vec<Step>) -> Self {
        let states = vec![StepState::Pending; steps.len()];
        Self { steps, states, confirmed: None, aborted: false }
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub fn states(&self) -> &[StepState] {
        &self.states
    }

    pub fn state_of_block(&self, block: usize) -> Option<StepState> {
        self.steps.iter().position(|s| s.block == block).map(|i| self.states[i])
    }

    fn running(&self) -> Option<usize> {
        self.states.iter().position(|s| *s == StepState::Running)
    }

    fn failed(&self) -> Option<(usize, i32)> {
        self.states.iter().enumerate().find_map(|(i, s)| if let StepState::Failed(c) = s { Some((i, *c)) } else { None })
    }

    /// Siguiente acción. Al devolver `Send(i)` el paso pasa a «en curso».
    pub fn poll(&mut self) -> Action {
        if self.aborted {
            return Action::Aborted;
        }
        if let Some((i, c)) = self.failed() {
            return Action::Stopped(i, c);
        }
        if self.running().is_some() {
            return Action::Wait;
        }
        let Some(i) = self.states.iter().position(|s| *s == StepState::Pending) else { return Action::Finished };
        if self.steps[i].confirm && self.confirmed != Some(i) {
            return Action::Confirm(i);
        }
        self.states[i] = StepState::Running;
        self.confirmed = None;
        Action::Send(i)
    }

    /// Respuesta a `Confirm`: sí = se ejecuta; no = se omite el paso y se sigue.
    pub fn confirm(&mut self, accept: bool) {
        let Some(i) = self.states.iter().position(|s| *s == StepState::Pending) else { return };
        if accept {
            self.confirmed = Some(i);
        } else {
            self.states[i] = StepState::Skipped;
        }
    }

    /// El comando en curso terminó (OSC 133;D). `None` (shell sin código) cuenta como éxito.
    pub fn on_finished(&mut self, code: Option<i32>) {
        let Some(i) = self.running() else { return };
        self.states[i] = match code.unwrap_or(0) {
            0 => StepState::Done,
            c => StepState::Failed(c),
        };
    }

    /// Reintentar el paso fallido.
    pub fn retry(&mut self) {
        if let Some((i, _)) = self.failed() {
            self.states[i] = StepState::Pending;
            self.confirmed = self.steps[i].confirm.then_some(i);
        }
    }

    /// Dar por bueno el paso fallido y seguir con el siguiente.
    pub fn continue_after(&mut self) {
        if let Some((i, _)) = self.failed() {
            self.states[i] = StepState::Skipped;
        }
    }

    /// Cancelar: lo pendiente queda sin ejecutar; un paso en curso se deja correr.
    pub fn abort(&mut self) {
        self.aborted = true;
    }

    pub fn is_over(&self) -> bool {
        self.aborted || (self.running().is_none() && self.failed().is_none() && !self.states.contains(&StepState::Pending))
    }

    /// (completados, total) para el indicador de progreso.
    pub fn progress(&self) -> (usize, usize) {
        (self.states.iter().filter(|s| matches!(s, StepState::Done | StepState::Skipped)).count(), self.steps.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(confirm: &[bool]) -> RunAll {
        RunAll::new(confirm.iter().enumerate().map(|(i, c)| Step { block: i, label: format!("s{i}"), command: format!("c{i}"), confirm: *c }).collect())
    }

    #[test]
    fn runs_in_order_and_finishes() {
        let mut r = steps(&[false, false]);
        assert_eq!(r.poll(), Action::Send(0));
        assert_eq!(r.poll(), Action::Wait);
        r.on_finished(Some(0));
        assert_eq!(r.poll(), Action::Send(1));
        r.on_finished(None);
        assert_eq!(r.poll(), Action::Finished);
        assert!(r.is_over());
        assert_eq!(r.progress(), (2, 2));
    }

    #[test]
    fn stops_at_first_failure_then_retry_or_continue() {
        let mut r = steps(&[false, false, false]);
        assert_eq!(r.poll(), Action::Send(0));
        r.on_finished(Some(2));
        assert_eq!(r.poll(), Action::Stopped(0, 2));
        assert_eq!(r.poll(), Action::Stopped(0, 2), "no avanza sola");
        r.retry();
        assert_eq!(r.poll(), Action::Send(0));
        r.on_finished(Some(1));
        r.continue_after();
        assert_eq!(r.poll(), Action::Send(1));
        assert_eq!(r.state_of_block(0), Some(StepState::Skipped));
    }

    #[test]
    fn confirm_asks_and_can_skip() {
        let mut r = steps(&[true, false]);
        assert_eq!(r.poll(), Action::Confirm(0));
        assert_eq!(r.poll(), Action::Confirm(0), "pregunta hasta que se responda");
        r.confirm(false);
        assert_eq!(r.poll(), Action::Send(1));
        r.on_finished(Some(0));
        assert_eq!(r.poll(), Action::Finished);
        assert_eq!(r.state_of_block(0), Some(StepState::Skipped));

        let mut r = steps(&[true]);
        assert_eq!(r.poll(), Action::Confirm(0));
        r.confirm(true);
        assert_eq!(r.poll(), Action::Send(0));
    }

    #[test]
    fn abort_and_stray_events() {
        let mut r = steps(&[false, false]);
        r.on_finished(Some(1)); // sin paso en curso: se ignora
        assert_eq!(r.poll(), Action::Send(0));
        r.abort();
        assert_eq!(r.poll(), Action::Aborted);
        assert!(r.is_over());
        assert_eq!(steps(&[]).poll(), Action::Finished);
    }
}
