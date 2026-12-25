use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct RunParams {
    /// The command line, as typed at a shell prompt.
    pub command: String,
    /// What this thread is waiting for, in a few words; named in the message and on the row.
    #[serde(default)]
    pub label: Option<String>,
    /// Seconds after which Tcode stops the command if it is still running, and says so.
    #[serde(default)]
    pub deadline: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct TypeParams {
    /// The terminal's id, as terminal_list returns it.
    pub terminal: u64,
    /// The text to type. \r presses Enter.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct ReadParams {
    /// The terminal's id: terminal_list lists this thread's, tcode_control's get_thread another thread's.
    pub terminal: u64,
    /// How many lines to return; as many as fit when omitted.
    #[serde(default)]
    pub lines: Option<u32>,
    /// Lines at the end to leave out, counted at call time; 0 when omitted.
    #[serde(default)]
    pub skip: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct CloseParams {
    /// The terminal's id, as terminal_list returns it.
    pub terminal: u64,
}
