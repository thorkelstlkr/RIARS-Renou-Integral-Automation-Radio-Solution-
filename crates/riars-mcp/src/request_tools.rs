//! Song requests from the listeners (docs/riarscast-4a.md): the rules, those waiting, and
//! accepting or turning down each one.

use riars_core::automation::requests::RequestConfig;
use serde_json::{json, Value};

use crate::tools::{text_result, ToolDef};
use crate::McpState;

const TOOL_NAMES: &[&str] = &["get_song_requests", "set_song_request_config", "answer_song_request"];

pub fn tool_defs() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "get_song_requests",
            description: "Get the listeners' song requests waiting to play, in order, and the rules for them. The titles come from the station's own library.",
            input_schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: "set_song_request_config",
            description: "Replace the rules for the listeners' song requests. Read them with get_song_requests first, change what you need and send the whole object back. enabled; categories: ids of the categories that may be asked for (empty for every song that is in no category of jingles, spots or programmes); approve: someone accepts each one before it plays; max_waiting 1-100; gap_minutes 0-240 between two requests on air; song_minutes and artist_minutes 0-1440 since the song or its artist last played.",
            input_schema: json!({
                "type": "object",
                "properties": { "config": { "type": "object", "description": "The whole rules, as get_song_requests returns them" } },
                "required": ["config"]
            }),
        },
        ToolDef {
            name: "answer_song_request",
            description: "Accept a waiting song request, so that it plays in its turn, or turn it down, which removes it.",
            input_schema: json!({
                "type": "object",
                "properties": { "id": { "type": "integer" }, "accept": { "type": "boolean" } },
                "required": ["id", "accept"]
            }),
        },
    ]
}

pub fn handle(name: &str, args: &Value, state: &McpState) -> Option<Result<Value, String>> {
    TOOL_NAMES.contains(&name).then(|| dispatch(name, args, state))
}

fn dispatch(name: &str, args: &Value, state: &McpState) -> Result<Value, String> {
    let mut library = state.library.lock().map_err(|e| e.to_string())?;
    match name {
        "set_song_request_config" => {
            let config: RequestConfig =
                serde_json::from_value(args.get("config").cloned().unwrap_or(Value::Null)).map_err(|e| format!("Bad config: {e}"))?;
            library.save_request_config(&config)?;
        }
        "answer_song_request" => {
            let id = args["id"].as_i64().ok_or("Missing id")?;
            let accept = args["accept"].as_bool().ok_or("Missing accept")?;
            let found = if accept { library.approve_request(id)? } else { library.remove_request(id)? };
            if !found {
                return Err(format!("No request {id}"));
            }
        }
        _ => {}
    }
    let body = json!({ "config": library.request_config()?, "requests": library.song_requests()? });
    Ok(text_result(&body.to_string()))
}
