pub mod backend;
pub mod config;
mod feedback;
pub mod outline;
pub mod permissions;
pub mod state;
pub mod tools;

pub use backend::frontmost_pid;

pub struct ComputerUseMcpServer {
    pub url: String,
    pub tokens: TokenRegistry,
}

pub fn smoke() -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    let roots = match backend::list_roots(&backend::RootFilters::default()) {
        Ok(roots) => roots,
        Err(error) => return format!("cu-smoke: list_roots failed: {error}\n"),
    };
    let _ = writeln!(out, "cu-smoke: {} root(s)", roots.len());
    for root in roots.iter().take(20) {
        let observed = backend::observe(
            root,
            backend::ObserveRequest {
                semantic: true,
                capture: backend::CapturePolicy::Never,
            },
        );
        let detail = match observed {
            Ok(observation) => format!(
                "{} node(s), text_sparse={}",
                observation.tree.node_count(),
                observation.text_sparse
            ),
            Err(error) => format!("observe failed: {error}"),
        };
        let _ = writeln!(
            out,
            "  [{}] {} pid={} kind={} frame={}x{} title={:?} -> {detail}",
            root.ref_id,
            root.app_name,
            root.pid,
            root.kind,
            root.frame.w as i64,
            root.frame.h as i64,
            root.title,
        );
    }
    let _ = writeln!(out, "cu-smoke: PASS");
    out
}

pub fn start(host: &mut mcp_host::Host) -> ComputerUseMcpServer {
    let url = host.url("/computer-use");
    let sessions = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let feedback = sessions.clone();
    let services = mcp_host::TokenRegistry::new(move |scope| {
        let mut sessions = feedback.lock().unwrap();
        let session = sessions
            .get(&scope)
            .and_then(std::sync::Weak::upgrade)
            .unwrap_or_else(feedback::FeedbackSession::new);
        sessions.insert(scope.clone(), std::sync::Arc::downgrade(&session));
        tools::service(session)
    });
    let tokens = TokenRegistry { services, sessions };
    host.mount(mcp_host::route("/computer-use", &tokens.services));

    log::info!("computer-use-mcp: serving at {url}");
    ComputerUseMcpServer { url, tokens }
}

#[derive(Clone)]
pub struct TokenRegistry {
    services: mcp_host::TokenRegistry<tools::Service>,
    sessions: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Weak<feedback::FeedbackSession>>,
        >,
    >,
}

impl TokenRegistry {
    pub fn register(&self, session_id: &str) -> String {
        self.services.register(session_id)
    }
    pub fn cancel(&self, session_id: &str) {
        if let Some(session) = self
            .sessions
            .lock()
            .unwrap()
            .get(session_id)
            .and_then(std::sync::Weak::upgrade)
        {
            session.cancel();
        }
    }
    pub fn suspend(&self, session_id: &str) {
        self.services.suspend(session_id);
    }

    pub fn resume(&self, session_id: &str) {
        self.services.resume(session_id);
    }

    pub fn revoke(&self, session_id: &str, token: &str) {
        if let Some(session) = self
            .sessions
            .lock()
            .unwrap()
            .remove(session_id)
            .and_then(|session| session.upgrade())
        {
            session.stop();
        }
        self.services.revoke(token);
    }
}

#[cfg(test)]
mod feedback_lifecycle_tests {
    use super::*;

    #[test]
    fn mounted_services_own_feedback_and_registrations_cancel_independently() {
        let mut host = mcp_host::Host::bind().unwrap();
        let server = start(&mut host);
        let first = server.tokens.register("first");
        let second = server.tokens.register("second");
        assert!(
            first != second,
            "sessions need distinct authorization scopes"
        );
        let session = |id: &str| {
            server.tokens.sessions.lock().unwrap()[id]
                .upgrade()
                .unwrap()
        };
        let first_run = session("first").begin(None);
        let second_run = session("second").begin(None);
        server.tokens.cancel("first");
        assert!(!first_run.is_current());
        assert!(second_run.is_current());
        let retained_handler = session("first");
        let next_turn = retained_handler.begin(None);
        assert!(next_turn.is_current(), "Stop does not disable future turns");
        server.tokens.revoke("first", &first);
        assert!(!next_turn.is_current());
        assert!(
            !retained_handler.begin(None).is_current(),
            "a retained handler cannot restart feedback after revocation"
        );
        assert!(second_run.is_current());
        drop(server);
        assert!(
            second_run.is_current(),
            "registration metadata does not own mounted service lifetime"
        );
        drop(host);
        assert!(
            !second_run.is_current(),
            "last mounted service drop invalidates delayed publications"
        );
    }

    #[test]
    fn mcp_cancellation_invalidates_pending_feedback_before_the_handler_resumes() {
        let session = feedback::FeedbackSession::new();
        let cancellation = tokio_util::sync::CancellationToken::new();
        let answered = tokio_util::sync::CancellationToken::new();
        let mut success = session.begin(Some(answered.clone()));
        let published_success = success.ticket();
        success.complete();
        drop(success);
        answered.cancel();
        assert!(
            published_success.is_current(),
            "successful actions retain their bounded tail after the response"
        );
        let cancelled = session.begin(Some(cancellation.clone()));
        let pending = cancelled.ticket();
        cancellation.cancel();
        assert!(!pending.is_current());
        assert!(
            published_success.is_current(),
            "request cancellation does not invalidate another request"
        );
    }
}
