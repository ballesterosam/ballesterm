//! Instalador de integraciones (§6.9): enseña el diff de cada fichero de configuración del
//! agente antes de tocarlo, es idempotente (las entradas se reconocen por `ballesterm-hook`) y
//! se puede deshacer. Las transformaciones son funciones puras sobre el texto.

use crate::Agent;
use serde_json::{json, Map, Value};
use std::io;
use std::path::{Path, PathBuf};

/// Marca que identifica nuestras entradas dentro de los ficheros del usuario.
pub const MARK: &str = "ballesterm-hook";
const PLUGIN_MARK: &str = "ballesterm-managed";
const CODEX_BEGIN: &str = "# >>> ballesterm (managed) >>>";
const CODEX_END: &str = "# <<< ballesterm <<<";

/// Agentes con integración instalable. Grok y el genérico no tienen configuración que tocar.
pub const INSTALLABLE: [Agent; 4] = [Agent::Claude, Agent::Codex, Agent::OpenCode, Agent::Antigravity];

pub fn config_path(agent: Agent, home: &Path) -> Option<PathBuf> {
    Some(match agent {
        Agent::Claude => home.join(".claude/settings.json"),
        Agent::Codex => home.join(".codex/config.toml"),
        Agent::OpenCode => home.join(".config/opencode/plugin/ballesterm.js"),
        Agent::Antigravity => home.join(".gemini/config/hooks.json"),
        Agent::Grok | Agent::Generic => return None,
    })
}

/// Qué se haría con un fichero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub agent: Agent,
    pub path: PathBuf,
    /// Contenido actual (`None` = no existe) y el que quedaría (`None` = se borra).
    pub before: Option<String>,
    pub after: Option<String>,
    /// Si no se puede aplicar sin tocar cosas del usuario, el motivo.
    pub conflict: Option<String>,
}

impl Plan {
    pub fn changed(&self) -> bool {
        self.conflict.is_none() && self.before != self.after
    }

    /// Diff unificado para mostrar al usuario.
    pub fn diff(&self) -> String {
        let (a, b) = (self.before.as_deref().unwrap_or(""), self.after.as_deref().unwrap_or(""));
        let name = self.path.display().to_string();
        similar::TextDiff::from_lines(a, b).unified_diff().context_radius(2).header(&format!("a/{name}"), &format!("b/{name}")).to_string()
    }
}

/// Entrada de shell que lanza el hook sin ensuciar la salida del agente ni fallar nunca.
pub fn hook_command(hook: &Path, agent: Agent) -> String {
    let path = hook.display().to_string().replace('\'', r"'\''");
    format!("'{path}' {} 2>/dev/null || true", agent.id())
}

/// Status line de Claude Code: reenvía su JSON (con `rate_limits`) para la cuota de uso. No
/// imprime nada, así que la línea queda vacía.
pub fn claude_status_command(hook: &Path) -> String {
    let path = hook.display().to_string().replace('\'', r"'\''");
    format!("'{path}' {} 2>/dev/null || true", crate::quota::CLAUDE_STATUS)
}

/// Calcula el plan de instalar (`install = true`) o desinstalar la integración de un agente.
pub fn plan(agent: Agent, home: &Path, hook: &Path, install: bool) -> io::Result<Plan> {
    let path = config_path(agent, home).ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "este agente no tiene integración instalable"))?;
    let before = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let text = before.as_deref().unwrap_or("");
    let cmd = hook_command(hook, agent);
    let result: Result<Option<String>, String> = match (agent, install) {
        (Agent::Claude, true) => claude_install(text, &cmd, &claude_status_command(hook)).map(Some),
        (Agent::Claude, false) => claude_uninstall(text).map(Some),
        (Agent::Antigravity, true) => antigravity_install(text, &cmd).map(Some),
        (Agent::Antigravity, false) => antigravity_uninstall(text).map(Some),
        (Agent::Codex, true) => codex_install(text, hook).map(Some),
        (Agent::Codex, false) => Ok(Some(codex_uninstall(text))),
        (Agent::OpenCode, true) => match &before {
            Some(t) if !t.contains(PLUGIN_MARK) => Err("ya existe un plugin ballesterm.js que no es nuestro".into()),
            _ => Ok(Some(opencode_plugin(hook))),
        },
        (Agent::OpenCode, false) => match &before {
            Some(t) if !t.contains(PLUGIN_MARK) => Err("ballesterm.js no es nuestro: no se borra".into()),
            _ => Ok(None),
        },
        _ => unreachable!("config_path ya filtró los demás"),
    };
    Ok(match result {
        Ok(after) => {
            // Desinstalar algo que no existe no debe crear un fichero.
            let after = if !install && before.is_none() { None } else { after };
            Plan { agent, path, before, after, conflict: None }
        }
        Err(conflict) => Plan { agent, path, after: before.clone(), before, conflict: Some(conflict) },
    })
}

/// Escribe el plan: copia de seguridad la primera vez (`<fichero>.ballesterm.bak`), escritura
/// atómica y los permisos originales.
pub fn apply(plan: &Plan) -> io::Result<()> {
    if let Some(c) = &plan.conflict {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, c.clone()));
    }
    if plan.before == plan.after {
        return Ok(());
    }
    let Some(after) = &plan.after else {
        return match std::fs::remove_file(&plan.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if let Some(dir) = plan.path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if plan.before.is_some() {
        let mut bak = plan.path.clone().into_os_string();
        bak.push(".ballesterm.bak");
        if !Path::new(&bak).exists() {
            std::fs::copy(&plan.path, &bak)?;
        }
    }
    let mut tmp = plan.path.clone().into_os_string();
    tmp.push(".ballesterm.tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, after)?;
    if let Ok(meta) = std::fs::metadata(&plan.path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, &plan.path)
}

// ---- JSON (Claude Code y Antigravity) -----------------------------------------------------

fn parse_object(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("el fichero no es un objeto JSON".into()),
        Err(e) => Err(format!("el fichero no es JSON válido ({e}); arréglalo a mano antes de instalar")),
    }
}

fn render(m: Map<String, Value>) -> String {
    let mut s = serde_json::to_string_pretty(&Value::Object(m)).expect("JSON serializable");
    s.push('\n');
    s
}

fn is_ours(handler: &Value) -> bool {
    handler.get("command").and_then(Value::as_str).is_some_and(|c| c.contains(MARK))
}

/// Eventos de Claude Code y si su entrada necesita `matcher`.
const CLAUDE_EVENTS: [(&str, bool); 6] =
    [("SessionStart", false), ("UserPromptSubmit", false), ("PreToolUse", true), ("Notification", false), ("Stop", false), ("SessionEnd", false)];

/// Añade los hooks y, si el usuario no tiene ya una status line propia, la nuestra (de ella sale
/// la cuota de uso). Una status line del usuario no se toca: solo se pierde la cuota.
pub fn claude_install(text: &str, command: &str, status_command: &str) -> Result<String, String> {
    let mut root = parse_object(text)?;
    match root.get("statusLine") {
        None => {
            root.insert("statusLine".into(), json!({ "type": "command", "command": status_command, "padding": 0 }));
        }
        Some(s) if is_ours(s) => root["statusLine"]["command"] = json!(status_command),
        Some(_) => {}
    }
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let hooks = hooks.as_object_mut().ok_or("«hooks» no es un objeto")?;
    for (event, matcher) in CLAUDE_EVENTS {
        let entries = hooks.entry(event).or_insert_with(|| Value::Array(Vec::new()));
        let entries = entries.as_array_mut().ok_or_else(|| format!("«hooks.{event}» no es una lista"))?;
        let mut found = false;
        for h in entries.iter_mut().filter_map(|e| e.get_mut("hooks")).filter_map(Value::as_array_mut).flatten() {
            if is_ours(h) {
                h["command"] = json!(command);
                found = true;
            }
        }
        if !found {
            let mut entry = Map::new();
            if matcher {
                entry.insert("matcher".into(), json!("*"));
            }
            entry.insert("hooks".into(), json!([{ "type": "command", "command": command }]));
            entries.push(Value::Object(entry));
        }
    }
    Ok(render(root))
}

pub fn claude_uninstall(text: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Ok(text.to_string());
    }
    let mut root = parse_object(text)?;
    if root.get("statusLine").is_some_and(is_ours) {
        root.remove("statusLine");
    }
    if let Some(Value::Object(hooks)) = root.get_mut("hooks") {
        for entries in hooks.values_mut().filter_map(Value::as_array_mut) {
            for e in entries.iter_mut() {
                if let Some(list) = e.get_mut("hooks").and_then(Value::as_array_mut) {
                    list.retain(|h| !is_ours(h));
                }
            }
            entries.retain(|e| e.get("hooks").and_then(Value::as_array).is_none_or(|l| !l.is_empty()));
        }
        hooks.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
        if hooks.is_empty() {
            root.remove("hooks");
        }
    }
    Ok(render(root))
}

pub fn antigravity_install(text: &str, command: &str) -> Result<String, String> {
    let mut root = parse_object(text)?;
    let handler = json!({ "type": "command", "command": command, "timeout": 5 });
    root.insert(
        "ballesterm".into(),
        json!({
            "enabled": true,
            "SessionStart": [handler],
            "PreInvocation": [handler],
            "PostInvocation": [handler],
            "PreToolUse": [{ "matcher": ".*", "hooks": [handler] }],
            "Stop": [handler],
        }),
    );
    Ok(render(root))
}

pub fn antigravity_uninstall(text: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Ok(text.to_string());
    }
    let mut root = parse_object(text)?;
    root.remove("ballesterm");
    Ok(render(root))
}

// ---- TOML (Codex) ---------------------------------------------------------------------------

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn strip_codex_block(text: &str) -> String {
    let mut out = Vec::new();
    let mut skipping = false;
    for line in text.lines() {
        if line.trim() == CODEX_BEGIN {
            skipping = true;
        } else if skipping && line.trim() == CODEX_END {
            skipping = false;
        } else if !skipping {
            out.push(line);
        }
    }
    let mut s = out.join("\n");
    if !s.is_empty() && text.ends_with('\n') {
        s.push('\n');
    }
    s
}

pub fn codex_install(text: &str, hook: &Path) -> Result<String, String> {
    let rest = strip_codex_block(text);
    // Una clave `notify` previa del usuario (antes de la primera tabla) chocaría: TOML no admite
    // claves repetidas. No se toca; se avisa.
    for line in rest.lines() {
        let l = line.trim_start();
        if l.starts_with('[') {
            break;
        }
        if l.strip_prefix("notify").is_some_and(|r| r.trim_start().starts_with('=')) {
            return Err("ya tienes una clave `notify` en config.toml; integra `ballesterm-hook codex` a mano".into());
        }
    }
    let block = format!("{CODEX_BEGIN}\nnotify = [{}, {}]\n{CODEX_END}\n", toml_str(&hook.display().to_string()), toml_str("codex"));
    Ok(if rest.trim().is_empty() { block } else { format!("{block}\n{}", rest.trim_start_matches('\n')) })
}

pub fn codex_uninstall(text: &str) -> String {
    let had = text.contains(CODEX_BEGIN);
    let s = strip_codex_block(text);
    // Quita la línea en blanco que separaba el bloque del resto.
    if had { s.strip_prefix('\n').map(str::to_owned).unwrap_or(s) } else { s }
}

// ---- Plugin de OpenCode -------------------------------------------------------------------

/// Plugin que avisa al hook en los eventos de sesión (OpenCode lo ejecuta con Bun).
pub fn opencode_plugin(hook: &Path) -> String {
    let path = serde_json::to_string(&hook.display().to_string()).expect("string serializable");
    format!(
        r#"// {PLUGIN_MARK}: lo genera ballesterm ("Install agent integrations"); no lo edites.
const HOOK = {path};
const send = (...args) => {{
  try {{
    Bun.spawn([HOOK, "opencode", ...args.map((a) => String(a ?? ""))], {{ stdout: "ignore", stderr: "ignore", stdin: "ignore" }});
  }} catch (_) {{}}
}};

export const BallestermPlugin = async () => ({{
  event: async ({{ event }}) => {{
    const p = event.properties ?? {{}};
    const sid = p.sessionID ?? p.info?.id ?? "";
    switch (event.type) {{
      case "session.created": return send("created", sid);
      case "session.deleted": return send("deleted", sid);
      case "session.idle": return send("idle", sid);
      case "session.error": return send("error", sid, p.error?.name ?? "error");
      case "permission.updated":
      case "permission.asked": return send("permission", sid, p.title ?? p.type ?? "permission");
      case "session.status": if (p.status?.type === "busy") return send("working", sid);
    }}
  }},
  "tool.execute.before": async (input) => send("working", input.sessionID, input.tool),
}});
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: &str = "'/Apps/ballesterm-hook' claude 2>/dev/null || true";
    const SCMD: &str = "'/Apps/ballesterm-hook' claude-status 2>/dev/null || true";

    #[test]
    fn claude_statusline_is_added_kept_if_foreign_and_removed_on_uninstall() {
        assert_eq!(claude_status_command(Path::new("/Apps/ballesterm-hook")), SCMD);
        let j = v(&claude_install("{}", CMD, SCMD).unwrap());
        assert_eq!(j["statusLine"]["command"], SCMD);
        assert_eq!(j["statusLine"]["type"], "command");
        // La del usuario no se toca, ni al instalar ni al desinstalar.
        let mine = r#"{"statusLine":{"type":"command","command":"~/bin/status.sh"}}"#;
        let out = claude_install(mine, CMD, SCMD).unwrap();
        assert_eq!(v(&out)["statusLine"]["command"], "~/bin/status.sh");
        assert_eq!(v(&claude_uninstall(&out).unwrap()), v(mine));
        // La nuestra se actualiza si se movió la app.
        let once = claude_install("{}", CMD, SCMD).unwrap();
        let moved = claude_install(&once, CMD, "'/New/ballesterm-hook' claude-status 2>/dev/null || true").unwrap();
        assert!(v(&moved)["statusLine"]["command"].as_str().unwrap().contains("/New/"));
    }

    fn v(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn claude_install_into_empty_file_adds_all_six_events() {
        let out = claude_install("", CMD, SCMD).unwrap();
        let j = v(&out);
        for (ev, matcher) in CLAUDE_EVENTS {
            let e = &j["hooks"][ev][0];
            assert_eq!(e["hooks"][0]["command"], CMD, "{ev}");
            assert_eq!(e.get("matcher").is_some(), matcher, "{ev}");
        }
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn claude_install_is_idempotent_and_updates_the_path() {
        let once = claude_install("", CMD, SCMD).unwrap();
        assert_eq!(claude_install(&once, CMD, SCMD).unwrap(), once);
        let moved = "'/New/ballesterm-hook' claude 2>/dev/null || true";
        let twice = claude_install(&once, moved, "'/New/ballesterm-hook' claude-status 2>/dev/null || true").unwrap();
        assert!(!twice.contains("/Apps/"));
        assert_eq!(v(&twice)["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn claude_install_preserves_user_settings_and_key_order() {
        let src = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [ { "hooks": [ { "type": "command", "command": "afplay /x.aiff" } ] } ]
  },
  "env": { "A": "1" }
}"#;
        let out = claude_install(src, CMD, SCMD).unwrap();
        let j = v(&out);
        assert_eq!(j["model"], "opus");
        assert_eq!(j["env"]["A"], "1");
        assert_eq!(j["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(j["hooks"]["Stop"][0]["hooks"][0]["command"], "afplay /x.aiff");
        assert!(out.find("\"model\"").unwrap() < out.find("\"hooks\"").unwrap());
        assert!(out.find("\"hooks\"").unwrap() < out.find("\"env\"").unwrap());
    }

    #[test]
    fn claude_uninstall_removes_only_ours_and_restores_the_original() {
        let src = r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"afplay /x.aiff"}]}]}}"#;
        let installed = claude_install(src, CMD, SCMD).unwrap();
        let back = claude_uninstall(&installed).unwrap();
        assert_eq!(v(&back), v(src));
        // Sin nada más suyo, no deja ni `hooks` vacío.
        let only = claude_install("{}", CMD, SCMD).unwrap();
        assert_eq!(v(&claude_uninstall(&only).unwrap()), v("{}"));
        assert_eq!(claude_uninstall("").unwrap(), "");
    }

    #[test]
    fn claude_rejects_unusable_files_without_touching_them() {
        assert!(claude_install("not json", CMD, SCMD).is_err());
        assert!(claude_install("[1]", CMD, SCMD).is_err());
        assert!(claude_install(r#"{"hooks": 3}"#, CMD, SCMD).is_err());
        assert!(claude_install(r#"{"hooks": {"Stop": 3}}"#, CMD, SCMD).is_err());
    }

    #[test]
    fn antigravity_roundtrip() {
        let cmd = "'/A/ballesterm-hook' antigravity 2>/dev/null || true";
        let out = antigravity_install(r#"{"mine":{"enabled":true}}"#, cmd).unwrap();
        let j = v(&out);
        assert_eq!(j["ballesterm"]["Stop"][0]["command"], cmd);
        assert_eq!(j["ballesterm"]["PreToolUse"][0]["hooks"][0]["command"], cmd);
        assert_eq!(j["mine"]["enabled"], true);
        assert_eq!(antigravity_install(&out, cmd).unwrap(), out, "idempotente");
        assert_eq!(v(&antigravity_uninstall(&out).unwrap()), v(r#"{"mine":{"enabled":true}}"#));
    }

    #[test]
    fn codex_block_is_inserted_on_top_and_removed_cleanly() {
        let hook = Path::new("/Apps/ballesterm-hook");
        let src = "model = \"o3\"\n\n[tui]\nx = 1\n";
        let out = codex_install(src, hook).unwrap();
        assert!(out.starts_with(CODEX_BEGIN));
        assert!(out.contains("notify = [\"/Apps/ballesterm-hook\", \"codex\"]"));
        assert_eq!(codex_install(&out, hook).unwrap(), out, "idempotente");
        assert_eq!(codex_uninstall(&out), src);
        let fresh = codex_install("", hook).unwrap();
        assert_eq!(codex_uninstall(&fresh), "");
        assert_eq!(codex_uninstall(src), src, "sin bloque no cambia nada");
    }

    #[test]
    fn codex_refuses_to_clobber_an_existing_notify() {
        let hook = Path::new("/h");
        assert!(codex_install("notify = [\"x\"]\n", hook).is_err());
        assert!(codex_install("notify=[\"x\"]\n", hook).is_err());
        // Una clave `notify` dentro de una tabla no es la de primer nivel.
        assert!(codex_install("[other]\nnotify = 1\n", hook).is_ok());
        // Una clave con prefijo parecido tampoco.
        assert!(codex_install("notify_extra = 1\n", hook).is_ok());
    }

    #[test]
    fn codex_path_is_escaped() {
        let out = codex_install("", Path::new("/a \"b\"/h")).unwrap();
        assert!(out.contains(r#""/a \"b\"/h""#));
    }

    #[test]
    fn opencode_plugin_is_marked_and_quotes_the_path() {
        let js = opencode_plugin(Path::new("/Apps/my app/ballesterm-hook"));
        assert!(js.contains(PLUGIN_MARK));
        assert!(js.contains(r#"const HOOK = "/Apps/my app/ballesterm-hook";"#));
        assert!(js.contains("session.idle"));
    }

    #[test]
    fn hook_command_quotes_single_quotes() {
        let c = hook_command(Path::new("/it's/h"), Agent::Claude);
        assert_eq!(c, r"'/it'\''s/h' claude 2>/dev/null || true");
        assert!(c.contains(MARK) || c.ends_with("|| true"));
    }

    fn tmp_home(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bti-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn plan_apply_roundtrip_on_disk_with_backup() {
        let home = tmp_home("rt");
        let hook = Path::new("/Apps/ballesterm-hook");
        let path = config_path(Agent::Claude, &home).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{\"model\":\"opus\"}\n").unwrap();

        let p = plan(Agent::Claude, &home, hook, true).unwrap();
        assert!(p.changed());
        assert!(p.diff().contains("+++ b/") && p.diff().contains("ballesterm-hook"));
        apply(&p).unwrap();
        let bak = std::fs::read_to_string(format!("{}.ballesterm.bak", path.display())).unwrap();
        assert_eq!(bak, "{\"model\":\"opus\"}\n");
        // Segunda vez: sin cambios.
        assert!(!plan(Agent::Claude, &home, hook, true).unwrap().changed());

        let un = plan(Agent::Claude, &home, hook, false).unwrap();
        assert!(un.changed());
        apply(&un).unwrap();
        assert_eq!(v(&std::fs::read_to_string(&path).unwrap()), v("{\"model\":\"opus\"}"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn opencode_plugin_install_uninstall_and_foreign_file() {
        let home = tmp_home("oc");
        let hook = Path::new("/Apps/ballesterm-hook");
        let p = plan(Agent::OpenCode, &home, hook, true).unwrap();
        assert!(p.before.is_none() && p.changed());
        apply(&p).unwrap();
        assert!(p.path.exists());
        let un = plan(Agent::OpenCode, &home, hook, false).unwrap();
        apply(&un).unwrap();
        assert!(!p.path.exists());
        // Un fichero que no es nuestro no se pisa ni se borra.
        std::fs::create_dir_all(p.path.parent().unwrap()).unwrap();
        std::fs::write(&p.path, "// mío\n").unwrap();
        let clash = plan(Agent::OpenCode, &home, hook, true).unwrap();
        assert!(clash.conflict.is_some() && !clash.changed());
        assert!(apply(&clash).is_err());
        assert!(plan(Agent::OpenCode, &home, hook, false).unwrap().conflict.is_some());
        assert_eq!(std::fs::read_to_string(&p.path).unwrap(), "// mío\n");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn uninstalling_what_was_never_installed_creates_nothing() {
        let home = tmp_home("none");
        let hook = Path::new("/h");
        for a in INSTALLABLE {
            let p = plan(a, &home, hook, false).unwrap();
            assert!(!p.changed(), "{a:?}");
            apply(&p).unwrap();
            assert!(!p.path.exists(), "{a:?}");
        }
        assert!(plan(Agent::Grok, &home, hook, true).is_err());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn invalid_json_is_reported_as_a_conflict() {
        let home = tmp_home("bad");
        let path = config_path(Agent::Claude, &home).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ nope").unwrap();
        let p = plan(Agent::Claude, &home, Path::new("/h"), true).unwrap();
        assert!(p.conflict.is_some());
        assert!(apply(&p).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ nope");
        let _ = std::fs::remove_dir_all(home);
    }
}
