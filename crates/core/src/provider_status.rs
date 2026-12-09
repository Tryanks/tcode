crate::serde_types! {
    pub enum ProviderStatusKind @copy @eq { Ready, Warning, Error }
    pub enum AuthStatus @copy @eq { Authenticated, Unauthenticated, Unknown }
    pub enum ProviderProbeDiagnostic @copy @eq { MissingCli, FailedCli, Unauthenticated, IndeterminateAuth, SharedCredentials, MissingApiKey }
    pub struct ProviderAuth @eq { status: AuthStatus, label: Option<String>, email: Option<String> }
    pub struct ProviderSnapshot @default @eq {
        checked_at: Option<u64>,
        installed: bool,
        version: Option<String>,
        status: Option<ProviderStatusKind>,
        auth: Option<ProviderAuth>,
        diagnostic: Option<ProviderProbeDiagnostic>,
        message: Option<String>,
        checking: bool,
        = login: Option<ProviderLogin>,
        = binary: Option<String>,
        ? supported_from: Option<String>,
    }
    pub enum ProviderLogin @eq @tag("type", "content") {
        Starting,
        AwaitingCode { url: Option<String> },
        AwaitingDevice { url: Option<String>, code: String },
        Finishing,
        Failed { message: String },
    }
}
