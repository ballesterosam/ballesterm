//! Mensajes del protocolo (§6.11). Cada mensaje es un objeto JSON con la clave `t`.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneInfo {
    pub pane: String,
    pub shell_pid: u32,
    /// Hay un comando en ejecución en el panel (no solo el prompt).
    pub running: bool,
    /// Título OSC 0/2 actual (indicio de «trabajando» para agentes sin hooks).
    #[serde(default)]
    pub title: String,
}

/// Principal → auxiliar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ToHelper {
    #[serde(rename = "hello")]
    Hello { v: u32 },
    #[serde(rename = "panes")]
    Panes { panes: Vec<PaneInfo> },
    #[serde(rename = "ports.watch")]
    PortsWatch { on: bool },
    /// Ajustes del escáner de puertos (`[ports]`).
    #[serde(rename = "ports.config")]
    PortsConfig { scan_interval_ms: u32, probe_timeout_ms: u32 },
    /// Escanear ahora (tras parar un proceso).
    #[serde(rename = "ports.scan")]
    PortsScan,
    /// Adaptadores de agentes activos (`[agents] enabled`). Sin este mensaje, todos.
    #[serde(rename = "config")]
    Config { agents: Vec<String> },
    /// La sección Agentes está visible: activa el descubrimiento por árbol de procesos.
    #[serde(rename = "agents.watch")]
    AgentsWatch { on: bool },
    #[serde(rename = "signal")]
    Signal { pid: i32, sig: String },
}

/// Lo que envía `ballesterm-hook` a `hooks.sock` (una línea por conexión).
///
/// Desviación del §6.11: no lleva `event` ni `payload` estructurado; el hook no interpreta nada
/// y manda los argumentos y el stdin crudos. Cada adaptador del auxiliar los interpreta.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookMsg {
    pub agent: String,
    pub pane: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub stdin: String,
    /// Segundos Unix en que se emitió.
    #[serde(default)]
    pub ts: u64,
}

/// Un puerto TCP en escucha (§6.11).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortInfo {
    pub port: u16,
    pub pid: i32,
    pub name: String,
    #[serde(default)]
    pub cmd: String,
    #[serde(default)]
    pub cwd: String,
    /// Panel de ballesterm del que desciende el proceso (vacío = ninguno).
    #[serde(default)]
    pub pane: String,
}

/// Estado de una sesión de agente (§6.11). `state`: `working`, `waiting`, `permission`, `done`,
/// `error` o `exited`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMsg {
    pub pane: String,
    pub agent: String,
    pub session: String,
    pub state: String,
    #[serde(default)]
    pub step: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    /// Segundos Unix del último cambio y de la entrada en el estado actual.
    #[serde(default)]
    pub ts: u64,
    #[serde(default)]
    pub since: u64,
}

/// Una ventana de cuota de uso de un agente (5 h, semanal…).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    /// Identificador estable de la ventana (`five_hour`, `seven_day`, `primary`…).
    pub id: String,
    /// Porcentaje consumido, 0–100.
    pub used: f32,
    /// Segundos Unix en que se reinicia (0 = desconocido).
    #[serde(default)]
    pub resets_at: u64,
    /// Duración de la ventana en minutos (0 = desconocida).
    #[serde(default)]
    pub minutes: u32,
    /// Grupo de modelos con cuota propia dentro del mismo agente (Antigravity: «Gemini Models»…).
    /// Vacío si el agente tiene una sola cuota.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}

/// Auxiliar → principal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum FromHelper {
    #[serde(rename = "hello")]
    Hello { v: u32, pid: u32 },
    /// Hook recibido (4a lo reenvía crudo; la máquina de estados de agentes lo consume después).
    #[serde(rename = "hook")]
    Hook(HookMsg),
    /// `ballesterm open <ruta>`: abrir una ventana en esa carpeta (llega por `hooks.sock`).
    #[serde(rename = "open")]
    Open { dir: String },
    #[serde(rename = "agent")]
    Agent(AgentMsg),
    /// La sesión ya no existe (salió y pasó su tiempo de gracia, o se descartó).
    #[serde(rename = "agent.gone")]
    AgentGone { pane: String, agent: String, session: String },
    /// Servidores web y resto de puertos en escucha (una lista completa en cada cambio).
    #[serde(rename = "ports")]
    Ports { web: Vec<PortInfo>, other: Vec<PortInfo> },
    /// Cuota de uso de un agente (es de la cuenta, no de una sesión). `ts`: segundos Unix en que
    /// se leyó.
    #[serde(rename = "quota")]
    Quota { agent: String, windows: Vec<QuotaWindow>, ts: u64 },
    #[serde(rename = "signal.result")]
    SignalResult { pid: i32, ok: bool, exited: bool },
    #[serde(rename = "error")]
    Error { msg: String },
}

impl HookMsg {
    /// Objeto JSON (con `"t":"hook"`) tal como lo escribe `ballesterm-hook`.
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).expect("HookMsg serializa");
        v["t"] = "hook".into();
        v["v"] = PROTOCOL_VERSION.into();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_examples_parse() {
        let m: ToHelper = serde_json::from_str(r#"{"t":"hello","v":1}"#).unwrap();
        assert_eq!(m, ToHelper::Hello { v: 1 });
        let m: ToHelper = serde_json::from_str(r#"{"t":"panes","panes":[{"pane":"9f","shell_pid":4312,"running":true}]}"#).unwrap();
        assert_eq!(m, ToHelper::Panes { panes: vec![PaneInfo { pane: "9f".into(), shell_pid: 4312, running: true, title: String::new() }] });
        let m: ToHelper = serde_json::from_str(r#"{"t":"signal","pid":5120,"sig":"TERM"}"#).unwrap();
        assert_eq!(m, ToHelper::Signal { pid: 5120, sig: "TERM".into() });
        let m: FromHelper = serde_json::from_str(r#"{"t":"signal.result","pid":5120,"ok":true,"exited":true}"#).unwrap();
        assert_eq!(m, FromHelper::SignalResult { pid: 5120, ok: true, exited: true });
    }

    #[test]
    fn ports_messages_match_the_spec() {
        let m: FromHelper = serde_json::from_str(r#"{"t":"ports","web":[{"port":3000,"pid":5120,"name":"node","cmd":"next dev","cwd":"/Users/a/Dev/web","pane":"9f"}],"other":[{"port":5432,"pid":88,"name":"postgres"}]}"#).unwrap();
        let FromHelper::Ports { web, other } = m else { panic!() };
        assert_eq!((web[0].port, web[0].pane.as_str(), other[0].cmd.as_str()), (3000, "9f", ""));
        let c: ToHelper = serde_json::from_str(r#"{"t":"ports.config","scan_interval_ms":2000,"probe_timeout_ms":200}"#).unwrap();
        assert_eq!(c, ToHelper::PortsConfig { scan_interval_ms: 2000, probe_timeout_ms: 200 });
        assert_eq!(serde_json::from_str::<ToHelper>(r#"{"t":"ports.scan"}"#).unwrap(), ToHelper::PortsScan);
    }

    #[test]
    fn unknown_message_is_an_error_not_a_panic() {
        assert!(serde_json::from_str::<ToHelper>(r#"{"t":"nope"}"#).is_err());
        assert!(serde_json::from_str::<ToHelper>("not json").is_err());
    }

    #[test]
    fn hook_message_roundtrips_through_the_wire_format() {
        let h = HookMsg { agent: "claude".into(), pane: "9f".into(), args: vec!["a".into()], stdin: "{\"x\":1}".into(), ts: 7 };
        let line = h.to_json().to_string();
        assert!(line.contains("\"t\":\"hook\""));
        match serde_json::from_str::<FromHelper>(&line).unwrap() {
            FromHelper::Hook(back) => assert_eq!(back, h),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn hook_message_tolerates_missing_optional_fields() {
        let h: HookMsg = serde_json::from_str(r#"{"t":"hook","agent":"x","pane":"p"}"#).unwrap();
        assert_eq!(h, HookMsg { agent: "x".into(), pane: "p".into(), ..Default::default() });
    }
}
