use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct RunParams {
    /// The command line, as you would type it at the shell's prompt.
    pub command: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct TypeParams {
    /// The terminal's id, as terminal_list, terminal_open and terminal_run return it.
    pub terminal: u64,
    /// The text to type. \r presses Enter.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct ReadParams {
    /// The terminal's id. terminal_list lists this thread's; get_thread of tcode_control lists another thread's.
    pub terminal: u64,
    /// How many lines to return; as many as fit when omitted.
    #[serde(default)]
    pub lines: Option<u32>,
    /// How many lines at the end to leave out, counted when the call is made; 0 when omitted.
    #[serde(default)]
    pub skip: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct CloseParams {
    /// The terminal's id, as terminal_list, terminal_open and terminal_run return it.
    pub terminal: u64,
}
