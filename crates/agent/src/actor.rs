use smol::channel::{Receiver, RecvError, Sender};
use smol::future;

use crate::{AgentEvent, SessionCommand};

pub(crate) trait EventSenderExt {
    async fn emit(&self, event: AgentEvent);

    async fn emit_all(&self, events: impl IntoIterator<Item = AgentEvent>) {
        for event in events {
            self.emit(event).await;
        }
    }

    async fn warn(&self, message: impl Into<String>) {
        self.emit(AgentEvent::Warning {
            message: message.into(),
        })
        .await;
    }

    async fn error(&self, message: impl Into<String>, fatal: bool) {
        self.emit(AgentEvent::Error {
            message: message.into(),
            fatal,
        })
        .await;
    }
}

impl EventSenderExt for Sender<AgentEvent> {
    async fn emit(&self, event: AgentEvent) {
        let _ = self.send(event).await;
    }
}

pub(crate) enum TransportOutcome {
    Continue,
    Closed(String),
    Fatal(String),
}

pub(crate) trait SessionActor {
    type TransportItem;

    fn transport(&self) -> &Receiver<Self::TransportItem>;
    fn events(&self) -> &Sender<AgentEvent>;
    fn clock(&self) -> &crate::Clock;
    fn command_failure_reason(&self) -> &'static str;

    async fn handle_command(&mut self, command: SessionCommand) -> Result<(), String>;
    async fn handle_transport(
        &mut self,
        item: Result<Self::TransportItem, RecvError>,
    ) -> TransportOutcome;
    fn wake_at(&self) -> Option<std::time::Instant> {
        None
    }
    async fn wake(&mut self) -> Result<(), String> {
        Ok(())
    }
    async fn settle_shutdown(&mut self) {}
    async fn suspend(&mut self) -> smol::Task<()>;
    async fn teardown(self, reason: Option<String>) -> Option<String>;
}

pub(crate) async fn run<A: SessionActor>(mut actor: A, commands: &Receiver<SessionCommand>) {
    enum Input<T> {
        Command(Result<SessionCommand, RecvError>),
        Transport(Result<T, RecvError>),
        Wake,
        Exited,
    }

    let mut suspended: Option<smol::Task<()>> = None;
    let mut transport_closed = false;
    let reason = loop {
        let timer = actor.wake_at().map(|at| actor.clock().timer_at(at));
        let transport = actor.transport();
        let exited = suspended.as_mut();
        let input = future::race(
            async { Input::Command(commands.recv().await) },
            future::race(
                async {
                    match (transport_closed, exited) {
                        (false, _) => Input::Transport(transport.recv().await),
                        (true, Some(exited)) => {
                            exited.await;
                            Input::Exited
                        }
                        (true, None) => std::future::pending().await,
                    }
                },
                async {
                    match timer {
                        Some(timer) => timer.await,
                        None => std::future::pending::<()>().await,
                    }
                    Input::Wake
                },
            ),
        )
        .await;

        match input {
            Input::Wake => {
                if let Err(message) = actor.wake().await {
                    actor.events().error(message.clone(), true).await;
                    break Some(message);
                }
            }
            Input::Exited => break None,
            Input::Command(Ok(SessionCommand::Shutdown)) | Input::Command(Err(_)) => {
                actor.settle_shutdown().await;
                break None;
            }
            Input::Command(Ok(SessionCommand::Suspend)) => {
                if suspended.is_none() {
                    suspended = Some(actor.suspend().await);
                }
            }
            Input::Command(Ok(_)) if suspended.is_some() => {}
            Input::Command(Ok(command)) => {
                if let Err(message) = actor.handle_command(command).await {
                    actor.events().error(message, true).await;
                    break Some(actor.command_failure_reason().into());
                }
            }
            Input::Transport(item) => match actor.handle_transport(item).await {
                TransportOutcome::Continue => {}
                TransportOutcome::Closed(_) | TransportOutcome::Fatal(_) if suspended.is_some() => {
                    transport_closed = true;
                }
                TransportOutcome::Closed(reason) => break Some(reason),
                TransportOutcome::Fatal(message) => {
                    actor.events().error(message.clone(), true).await;
                    break Some(message);
                }
            },
        }
    };

    let events = actor.events().clone();
    let reason = actor.teardown(reason).await;
    let _ = events.send(AgentEvent::SessionClosed { reason }).await;
}
