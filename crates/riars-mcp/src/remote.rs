//! What an agent gets on a remote server (`riars-server --remote-profile`, which
//! RIARSCast runs): the same tools without those that need hardware at the station or that
//! touch the stream, which the supervisor manages. The REST API hides the same things
//! (`riars_api::LOCAL_ONLY_ROUTES`).

use riars_core::playlist::scheduler::EventAction;
use serde_json::Value;

use crate::McpState;

/// Which tools a host offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// All of them.
    Full,
    /// Without `HIDDEN`, and without scheduled events that start or stop the stream.
    Remote,
}

/// Tools that do not exist on a remote server.
pub const HIDDEN: &[&str] = &[
    // Hardware at the station: the monitor, the microphone and the FM encoder's cards.
    "set_monitor_mute",
    "set_microphone",
    "list_mpx_devices",
    // The sound bank goes with a microphone.
    "list_cart_banks",
    "get_cart_bank",
    "fire_cart",
    "stop_carts",
    // The supervisor owns the stream.
    "stream_start",
    "stream_stop",
    "stream_status",
    // Recordings would fill the station's disk past the quota the supervisor keeps.
    "get_recording",
    "set_recording",
];

const STREAM_MANAGED: &str = "Streaming is managed by the server";

impl Profile {
    pub fn offers(self, tool: &str) -> bool {
        self == Profile::Full || !HIDDEN.contains(&tool)
    }

    /// Refuses a call this profile does not allow for its arguments.
    pub(crate) fn check(self, tool: &str, args: &Value, state: &McpState) -> Result<(), String> {
        if self == Profile::Full {
            return Ok(());
        }
        let drives_stream = match tool {
            "add_scheduled_event" => serde_json::from_value::<EventAction>(args["action"].clone()).is_ok_and(|a| a.drives_stream()),
            // Switching one off is always fine; switching a stream event on is not.
            "toggle_scheduled_event" => {
                let id = args["id"].as_str().unwrap_or_default();
                let scheduler = state.scheduler.lock().map_err(|e| e.to_string())?;
                let found = scheduler.events().iter().any(|e| e.id == id && !e.enabled && e.action.drives_stream());
                found
            }
            _ => false,
        };
        if drives_stream {
            return Err(STREAM_MANAGED.to_string());
        }
        Ok(())
    }
}
