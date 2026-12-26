//! Recording what goes on air (`riars_stream::record`): read the state and switch it on or
//! off. The folder is never set here. A remote server has no recorder (`remote::HIDDEN`).

use serde_json::{json, Value};

use crate::tools::{text_result, ToolDef};
use crate::McpState;

const TOOL_NAMES: &[&str] = &["get_recording", "set_recording"];

pub fn tool_defs() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "get_recording",
            description: "Get the recording of what goes on air (the logger): whether it is on, the MP3 bitrate, how many days files are kept (0 = forever), the folder, and the state: the file being written (one per hour of local time), since when, its size and the last error (such as no room on the disk).",
            input_schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: "set_recording",
            description: "Switch the recording of what goes on air on or off, or change its bitrate or the days files are kept. Leave out what should stay as it is. It stays on across restarts. Ask the operator before switching it off: it is often kept for legal reasons.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean" },
                    "bitrate": { "type": "integer", "enum": [64, 96, 128, 160, 192, 256, 320], "description": "MP3 kbps; 128 takes about 1 MB a minute" },
                    "keep_days": { "type": "integer", "minimum": 0, "maximum": 3650, "description": "Older files are deleted; 0 keeps them all" }
                }
            }),
        },
    ]
}

pub fn handle(name: &str, args: &Value, state: &McpState) -> Option<Result<Value, String>> {
    if !TOOL_NAMES.contains(&name) {
        return None;
    }
    Some(dispatch(name, args, state))
}

fn number(args: &Value, key: &str) -> Result<Option<u32>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).map(Some).ok_or_else(|| format!("{key} must be a whole number")),
    }
}

fn dispatch(name: &str, args: &Value, state: &McpState) -> Result<Value, String> {
    let recorder = state.recorder.as_ref().ok_or("Recording is not available: there is no audio output")?;
    let info = match name {
        "get_recording" => recorder.info(),
        "set_recording" => {
            let enabled = match args.get("enabled") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_bool().ok_or("enabled must be true or false")?),
            };
            let (bitrate, keep_days) = (number(args, "bitrate")?, number(args, "keep_days")?);
            let library = state.library.lock().map_err(|e| e.to_string())?;
            recorder.update(&library, |config| {
                if let Some(enabled) = enabled {
                    config.enabled = enabled;
                }
                if let Some(bitrate) = bitrate {
                    config.bitrate = bitrate;
                }
                if let Some(keep_days) = keep_days {
                    config.keep_days = keep_days;
                }
            })?
        }
        _ => return Err(format!("Unknown recording tool: {name}")),
    };
    Ok(text_result(&json!(info).to_string()))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use riars_core::automation::Automation;
    use riars_core::session::SessionSaver;
    use riars_core::{AudioEngine, MediaLibrary, Scheduler};

    use super::*;

    #[test]
    fn an_agent_reads_and_switches_the_recording() {
        let dir = std::env::temp_dir().join(format!("riars-mcp-recording-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut engine = AudioEngine::new_headless().unwrap();
        let tap = engine.take_stream_tap().unwrap();
        let state = McpState {
            engine: Arc::new(Mutex::new(engine)),
            library: Arc::new(Mutex::new(MediaLibrary::open(":memory:").unwrap())),
            scheduler: Arc::new(Mutex::new(Scheduler::new())),
            stream: None,
            recorder: Some(Arc::new(riars_stream::record::Recorder::new(tap, dir.join("settings.json"), dir.join("rec")))),
            rds: Arc::new(riars_rds::RdsService::new(None)),
            schedule_path: dir.join("schedule.json"),
            session: Arc::new(Mutex::new(SessionSaver::new(dir.join("session.json")))),
            automation: Arc::new(Mutex::new(Automation::new())),
            on_change: None,
        };
        let call = |name: &str, args: Value| -> Result<Value, String> {
            let result = handle(name, &args, &state).unwrap()?;
            Ok(serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap())
        };
        assert_eq!(call("get_recording", json!({})).unwrap()["config"]["enabled"], false);
        assert!(call("set_recording", json!({ "bitrate": 100 })).is_err());
        assert!(call("set_recording", json!({ "enabled": "yes" })).is_err());
        assert!(call("set_recording", json!({ "keep_days": -1 })).is_err());
        let body = call("set_recording", json!({ "enabled": true, "keep_days": 90 })).unwrap();
        assert_eq!((body["config"]["enabled"].as_bool(), body["config"]["keep_days"].as_u64()), (Some(true), Some(90)));
        assert_eq!(body["config"]["bitrate"], 128, "what was left out stays");
        call("set_recording", json!({ "enabled": false })).unwrap();
        assert!(handle("get_status", &json!({}), &state).is_none());
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }
}
