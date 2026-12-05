//! Escaneo del árbol de procesos de los paneles (E/S con libproc). La interpretación está en
//! `engine`.

use crate::engine::ScanResult;
use bt_agents::detect;
use bt_platform::proc;
use std::collections::HashMap;

const MAX_DEPTH: usize = 6;
const MAX_NODES: usize = 64;
const RUNTIMES: &[&str] = &["node", "bun", "deno", "python", "python3", "npx", "bunx"];

pub fn scan_panes(panes: &[(String, u32)]) -> HashMap<String, ScanResult> {
    panes.iter().map(|(id, shell)| (id.clone(), scan_pane(*shell as i32))).collect()
}

fn scan_pane(shell_pid: i32) -> ScanResult {
    let kids = proc::descendants(shell_pid, MAX_DEPTH, MAX_NODES);
    let mut r = ScanResult { busy: !kids.is_empty(), ..Default::default() };
    for pid in kids {
        let comm = proc::name(pid).unwrap_or_default();
        let exe = proc::exe_path(pid).map(|p| p.display().to_string()).unwrap_or_default();
        // El argv solo se pide para intérpretes: es la llamada más cara.
        let agent = detect::classify(&comm, &exe, &[]).or_else(|| {
            let runtime = RUNTIMES.contains(&comm.as_str()) || RUNTIMES.iter().any(|r| exe.ends_with(&format!("/{r}")));
            runtime.then(|| detect::classify(&comm, &exe, &proc::argv(pid))).flatten()
        });
        if let Some(a) = agent
            && !r.agents.contains(&a)
        {
            r.agents.push(a);
            if r.cwd.is_empty() {
                r.cwd = proc::cwd(pid).map(|p| p.display().to_string()).unwrap_or_default();
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    // La clasificación de agentes está probada en `bt_agents::detect`; aquí, la E/S: ocupado/libre
    // y que los procesos corrientes no se confundan con un agente.
    #[test]
    fn busy_and_idle_panes() {
        let mut shell = Command::new("/bin/sh").arg("-c").arg("/bin/sleep 5 & wait").stdout(Stdio::null()).spawn().unwrap();
        let mut r = ScanResult::default();
        for _ in 0..100 {
            r = scan_pane(shell.id() as i32);
            if r.busy {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(r.busy, "el shell tiene un hijo");
        assert!(r.agents.is_empty(), "sleep no es un agente: {:?}", r.agents);
        let mut idle = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        assert!(!scan_pane(idle.id() as i32).busy, "sin hijos no está ocupado");
        assert!(!scan_pane(-1).busy);
        let _ = idle.kill();
        let _ = idle.wait();
        let _ = shell.kill();
        let _ = shell.wait();
    }
}
