//! Adaptadores: traducen lo que manda `ballesterm-hook` de cada agente a una actualización de
//! estado (§6.9). Cada uno es una función aislada; el auxiliar solo llama a los activados.

use crate::{Agent, State};
use bt_ipc::HookMsg;
use serde_json::Value;

/// Cambio de una sesión. `None` = sin cambio de ese campo; `step: Some("")` lo borra.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub session: String,
    pub state: Option<State>,
    pub step: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
}

const STEP_MAX: usize = 120;

pub fn truncate(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub fn parse(agent: Agent, hook: &HookMsg) -> Option<Update> {
    match agent {
        Agent::Claude => claude(hook),
        Agent::Codex => codex(hook),
        Agent::OpenCode => opencode(hook),
        Agent::Antigravity => antigravity(hook),
        Agent::Grok | Agent::Generic => generic(agent, hook),
    }
}

/// Resumen de la herramienta que va a usar Claude Code: `Read README.md`, `Bash cargo test`…
fn tool_step(name: &str, input: Option<&Value>) -> String {
    let detail = input.and_then(|i| {
        ["file_path", "path", "command", "pattern", "url", "query", "description", "prompt"].iter().find_map(|k| text(i, k).map(str::to_owned))
    });
    match detail {
        Some(d) => truncate(&format!("{name} {d}"), STEP_MAX),
        None => name.to_string(),
    }
}

fn claude(h: &HookMsg) -> Option<Update> {
    let v: Value = serde_json::from_str(&h.stdin).ok()?;
    let event = text(&v, "hook_event_name")?;
    let mut u = Update { session: text(&v, "session_id").unwrap_or("claude").to_string(), cwd: text(&v, "cwd").map(str::to_owned), ..Default::default() };
    match event {
        "SessionStart" => u.state = Some(State::Waiting),
        "UserPromptSubmit" => {
            u.state = Some(State::Working);
            u.step = Some(String::new());
            u.title = text(&v, "prompt").map(|p| truncate(p, 60));
        }
        "PreToolUse" => {
            u.state = Some(State::Working);
            u.step = Some(tool_step(text(&v, "tool_name").unwrap_or("tool"), v.get("tool_input")));
        }
        "Notification" => {
            let msg = text(&v, "message").unwrap_or("");
            let kind = text(&v, "notification_type").unwrap_or("");
            if kind == "permission_prompt" || msg.to_ascii_lowercase().contains("permission") {
                u.state = Some(State::NeedsPermission);
                u.step = Some(truncate(msg, STEP_MAX));
            } else {
                u.state = Some(State::Waiting);
                u.step = Some(String::new());
            }
        }
        "Stop" => {
            u.state = Some(State::Done);
            u.step = Some(String::new());
        }
        "SessionEnd" => u.state = Some(State::Exited),
        _ => return None,
    }
    Some(u)
}

/// Codex llama a `notify` con el JSON como último argumento al terminar un turno.
fn codex(h: &HookMsg) -> Option<Update> {
    let v: Value = serde_json::from_str(h.args.last()?).ok()?;
    if text(&v, "type")? != "agent-turn-complete" {
        return None;
    }
    let title = v.get("input-messages").and_then(Value::as_array).and_then(|a| a.last()).and_then(Value::as_str).map(|s| truncate(s, 60));
    Some(Update {
        session: text(&v, "thread-id").or_else(|| text(&v, "session-id")).unwrap_or("codex").to_string(),
        state: Some(State::Done),
        step: Some(String::new()),
        title,
        cwd: text(&v, "cwd").map(str::to_owned),
    })
}

/// El plugin de OpenCode llama a `ballesterm-hook opencode <evento> <sesión> [texto]`.
fn opencode(h: &HookMsg) -> Option<Update> {
    let event = h.args.first()?.as_str();
    let mut u = Update { session: h.args.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| "opencode".into()), ..Default::default() };
    let detail = h.args.get(2).map(|s| truncate(s, STEP_MAX)).unwrap_or_default();
    match event {
        "created" => u.state = Some(State::Waiting),
        "working" => {
            u.state = Some(State::Working);
            u.step = Some(detail);
        }
        "idle" => {
            u.state = Some(State::Done);
            u.step = Some(String::new());
        }
        "permission" => {
            u.state = Some(State::NeedsPermission);
            u.step = Some(detail);
        }
        "error" => {
            u.state = Some(State::Error);
            u.step = Some(detail);
        }
        "deleted" => u.state = Some(State::Exited),
        _ => return None,
    }
    Some(u)
}

/// Hooks de Antigravity (`~/.gemini/config/hooks.json`): JSON por stdin con `hookEventName`,
/// `conversationId`, `cwd`, `toolCall.name`, `lastUserInput`, y en `Stop` `error`/`terminationReason`.
fn antigravity(h: &HookMsg) -> Option<Update> {
    let v: Value = serde_json::from_str(&h.stdin).ok()?;
    let event = text(&v, "hookEventName")?;
    let mut u = Update {
        session: text(&v, "conversationId").unwrap_or("antigravity").to_string(),
        cwd: text(&v, "cwd").map(str::to_owned),
        title: text(&v, "lastUserInput").map(|s| truncate(s, 60)),
        ..Default::default()
    };
    match event {
        "SessionStart" => u.state = Some(State::Waiting),
        "PreInvocation" | "PostInvocation" => u.state = Some(State::Working),
        "PreToolUse" | "PostToolUse" => {
            u.state = Some(State::Working);
            let name = v.pointer("/toolCall/name").and_then(Value::as_str).unwrap_or("tool");
            u.step = Some(tool_step(name, v.pointer("/toolCall/args")));
        }
        "Stop" => {
            let failed = v.get("error").is_some_and(|e| !e.is_null() && e.as_str() != Some(""));
            u.state = Some(if failed { State::Error } else { State::Done });
            u.step = Some(if failed { truncate(&v["error"].as_str().map(str::to_owned).unwrap_or_else(|| v["error"].to_string()), STEP_MAX) } else { String::new() });
        }
        _ => return None,
    }
    Some(u)
}

/// `ballesterm-hook generic --state working|waiting|permission|done|error|exited
/// [--message "…"] [--title "…"] [--session id]` (también para Grok).
fn generic(agent: Agent, h: &HookMsg) -> Option<Update> {
    let (mut state, mut message, mut title, mut session) = (None, None, None, None);
    let mut it = h.args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) => (f, Some(v.to_string())),
            None => (a.as_str(), None),
        };
        if !matches!(flag, "--state" | "--message" | "--title" | "--session") {
            continue;
        }
        let Some(value) = inline.or_else(|| it.next().cloned()) else { break };
        match flag {
            "--state" => state = State::from_id(&value),
            "--message" => message = Some(value),
            "--title" => title = Some(value),
            _ => session = Some(value),
        }
    }
    let state = state?;
    Some(Update {
        session: session.unwrap_or_else(|| agent.id().to_string()),
        state: Some(state),
        step: Some(message.map(|m| truncate(&m, STEP_MAX)).unwrap_or_default()),
        title: title.map(|t| truncate(&t, 60)),
        cwd: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hook(agent: &str, args: &[&str], stdin: &str) -> HookMsg {
        HookMsg { agent: agent.into(), pane: "p".into(), args: args.iter().map(|s| s.to_string()).collect(), stdin: stdin.into(), ts: 0 }
    }

    fn claude_ev(json: &str) -> Option<Update> {
        parse(Agent::Claude, &hook("claude", &[], json))
    }

    #[test]
    fn claude_event_mapping() {
        let u = claude_ev(r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1","cwd":"/a/b","prompt":"Refactor auth"}"#).unwrap();
        assert_eq!((u.session.as_str(), u.state, u.title.as_deref(), u.cwd.as_deref()), ("s1", Some(State::Working), Some("Refactor auth"), Some("/a/b")));
        let u = claude_ev(r#"{"hook_event_name":"PreToolUse","session_id":"s1","tool_name":"Read","tool_input":{"file_path":"README.md"}}"#).unwrap();
        assert_eq!((u.state, u.step.as_deref()), (Some(State::Working), Some("Read README.md")));
        let u = claude_ev(r#"{"hook_event_name":"PreToolUse","session_id":"s1","tool_name":"Bash","tool_input":{"command":"cargo test","description":"x"}}"#).unwrap();
        assert_eq!(u.step.as_deref(), Some("Bash cargo test"));
        let u = claude_ev(r#"{"hook_event_name":"Notification","session_id":"s1","message":"Claude needs your permission to use Bash"}"#).unwrap();
        assert_eq!(u.state, Some(State::NeedsPermission));
        let u = claude_ev(r#"{"hook_event_name":"Notification","session_id":"s1","notification_type":"permission_prompt","message":"x"}"#).unwrap();
        assert_eq!(u.state, Some(State::NeedsPermission));
        let u = claude_ev(r#"{"hook_event_name":"Notification","session_id":"s1","message":"Claude is waiting for your input"}"#).unwrap();
        assert_eq!(u.state, Some(State::Waiting));
        assert_eq!(claude_ev(r#"{"hook_event_name":"Stop","session_id":"s1"}"#).unwrap().state, Some(State::Done));
        assert_eq!(claude_ev(r#"{"hook_event_name":"SessionStart","session_id":"s1"}"#).unwrap().state, Some(State::Waiting));
        assert_eq!(claude_ev(r#"{"hook_event_name":"SessionEnd","session_id":"s1"}"#).unwrap().state, Some(State::Exited));
    }

    #[test]
    fn claude_ignores_garbage_and_unknown_events() {
        assert!(claude_ev("").is_none());
        assert!(claude_ev("not json").is_none());
        assert!(claude_ev(r#"{"hook_event_name":"PreCompact"}"#).is_none());
        assert!(claude_ev(r#"{"session_id":"x"}"#).is_none());
    }

    #[test]
    fn long_steps_are_truncated_on_one_line() {
        let long = "x ".repeat(200);
        let u = claude_ev(&format!(r#"{{"hook_event_name":"PreToolUse","session_id":"s","tool_name":"Bash","tool_input":{{"command":"{long}"}}}}"#)).unwrap();
        let step = u.step.unwrap();
        assert_eq!(step.chars().count(), STEP_MAX);
        assert!(step.ends_with('…') && !step.contains('\n'));
    }

    #[test]
    fn codex_turn_complete() {
        let json = r#"{"type":"agent-turn-complete","thread-id":"t-9","cwd":"/p","input-messages":["a","fix the bug"],"last-assistant-message":"done"}"#;
        let u = parse(Agent::Codex, &hook("codex", &[json], "")).unwrap();
        assert_eq!((u.session.as_str(), u.state, u.title.as_deref(), u.cwd.as_deref()), ("t-9", Some(State::Done), Some("fix the bug"), Some("/p")));
        assert!(parse(Agent::Codex, &hook("codex", &[r#"{"type":"other"}"#], "")).is_none());
        assert!(parse(Agent::Codex, &hook("codex", &["nope"], "")).is_none());
        assert!(parse(Agent::Codex, &hook("codex", &[], "")).is_none());
    }

    #[test]
    fn opencode_events() {
        let ev = |a: &[&str]| parse(Agent::OpenCode, &hook("opencode", a, ""));
        assert_eq!(ev(&["created", "s1"]).unwrap().state, Some(State::Waiting));
        let u = ev(&["working", "s1", "bash: ls"]).unwrap();
        assert_eq!((u.state, u.step.as_deref(), u.session.as_str()), (Some(State::Working), Some("bash: ls"), "s1"));
        assert_eq!(ev(&["idle", "s1"]).unwrap().state, Some(State::Done));
        assert_eq!(ev(&["permission", "s1", "edit file"]).unwrap().state, Some(State::NeedsPermission));
        assert_eq!(ev(&["error", "s1", "boom"]).unwrap().state, Some(State::Error));
        assert_eq!(ev(&["deleted", "s1"]).unwrap().state, Some(State::Exited));
        assert!(ev(&["weird"]).is_none());
        assert!(ev(&[]).is_none());
        assert_eq!(ev(&["created"]).unwrap().session, "opencode");
    }

    #[test]
    fn antigravity_events() {
        let ev = |j: &str| parse(Agent::Antigravity, &hook("antigravity", &[], j));
        let u = ev(r#"{"hookEventName":"PreToolUse","conversationId":"c1","cwd":"/w","toolCall":{"name":"run_command","args":{"command":"ls -la"}},"lastUserInput":"list files"}"#).unwrap();
        assert_eq!((u.session.as_str(), u.state, u.step.as_deref(), u.title.as_deref()), ("c1", Some(State::Working), Some("run_command ls -la"), Some("list files")));
        assert_eq!(ev(r#"{"hookEventName":"PreInvocation","conversationId":"c1"}"#).unwrap().state, Some(State::Working));
        assert_eq!(ev(r#"{"hookEventName":"SessionStart","conversationId":"c1"}"#).unwrap().state, Some(State::Waiting));
        assert_eq!(ev(r#"{"hookEventName":"Stop","conversationId":"c1","fullyIdle":true}"#).unwrap().state, Some(State::Done));
        let u = ev(r#"{"hookEventName":"Stop","conversationId":"c1","error":"model overloaded"}"#).unwrap();
        assert_eq!((u.state, u.step.as_deref()), (Some(State::Error), Some("model overloaded")));
        assert!(ev(r#"{"hookEventName":"Other"}"#).is_none());
        assert!(ev("").is_none());
    }

    #[test]
    fn generic_flags() {
        let ev = |a: &[&str]| parse(Agent::Generic, &hook("generic", a, ""));
        let u = ev(&["--state", "working", "--message", "building", "--title", "My job", "--session", "j1"]).unwrap();
        assert_eq!((u.session.as_str(), u.state, u.step.as_deref(), u.title.as_deref()), ("j1", Some(State::Working), Some("building"), Some("My job")));
        let u = ev(&["--state=done"]).unwrap();
        assert_eq!((u.session.as_str(), u.state), ("generic", Some(State::Done)));
        assert_eq!(ev(&["--state", "permission"]).unwrap().state, Some(State::NeedsPermission));
        assert!(ev(&["--state", "bogus"]).is_none());
        assert!(ev(&["--message", "x"]).is_none());
        assert!(ev(&["--state"]).is_none());
        // Grok usa el mismo formato y su propia clave de sesión.
        let g = parse(Agent::Grok, &hook("grok", &["--state", "waiting"], "")).unwrap();
        assert_eq!(g.session, "grok");
    }
}
