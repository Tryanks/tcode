use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

impl Session {
    /// Accept the first binary message of an already authorized WebSocket.
    /// The wake callback may run on any thread. Have it notify the UI
    /// thread to call [Self::wake]. It must not block or reenter the UI.
    /// Send the initial [Self::take_messages] before waiting for more input.
    pub fn accept(
        hello: &[u8],
        title: &str,
        build: impl FnOnce(&mut Ui),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::accept_with(hello, title, |ui, _| build(ui), wake)
    }

    /// Like [Self::accept], with a weak address for this page's services.
    pub fn accept_with(
        hello: &[u8],
        title: &str,
        build: impl FnOnce(&mut Ui, Browser),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::accept_with_fonts(hello, title, &[], build, wake)
    }

    /// Begin a session with matching font data on both ends. The application
    /// serves each trusted URL relative to the page. The browser waits for
    /// these faces before applying the first frame.
    pub fn accept_with_fonts(
        hello: &[u8],
        title: &str,
        fonts: &[(crate::Typeface, String)],
        build: impl FnOnce(&mut Ui, Browser),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        if fonts.len() > u16::MAX as usize
            || fonts.iter().any(|(f, url)| {
                url.is_empty()
                    || url.encode_utf16().count() > u16::MAX.into()
                    || f.family().encode_utf16().count() > u16::MAX.into()
            })
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let Input::Hello(size, scale, features, language) = parse(hello)? else {
            return Err(invalid());
        };
        catch_unwind(AssertUnwindSafe(|| {
            let wake = Arc::new(wake);
            let services = browser::Services::new(wake.clone());
            let system = crate::PortableFonts::for_page(&language, fonts);
            let mut app = App::with_text_system(system, |_| {});
            if features & 2 != 0 {
                app.set_editing_convention(crate::EditingConvention::Apple);
            }
            app.set_language(language);
            app.update_window(|info| {
                info.preferences = preferences(features);
                info.size = size;
                info.scale = scale;
            });
            app.mount(|ui| build(ui, services.address()));
            app.set_waker(move || wake());
            Self::new(app, title, (size, features), services, fonts)
        }))
        .map_err(|_| io::Error::other("page construction panicked"))
    }

    /// Process the next binary message. An error ends the session.
    pub fn receive(&mut self, message: &[u8]) -> io::Result<()> {
        self.enter(|s| {
            if !s.dispatch(parse(message)?)? {
                s.ended = true;
            }
            Ok(())
        })
    }

    /// Process a batch after a wake callback. The client controls animation
    /// and presentation, so receiving work never requires a visible tab.
    /// Check [Self::is_closed] and drain any final messages afterwards.
    pub fn wake(&mut self) {
        if self.ended {
            return;
        }
        // A failed callback closes this page via enter, just like receive.
        let _ = self.enter(|s| {
            s.app.flush();
            s.apply_requests();
            s.schedule();
            Ok(())
        });
    }

    /// Run a host action between messages. This can also install a custom
    /// text system immediately after accepting the page.
    pub fn update<R>(&mut self, action: impl FnOnce(&mut App) -> R) -> io::Result<R> {
        self.enter(|s| {
            s.app.flush();
            let result = action(&mut s.app);
            s.app.flush();
            s.apply_requests();
            s.schedule();
            Ok(result)
        })
    }

    /// Send every returned buffer as a separate binary message in order.
    /// Drain after accept, receive, update and wake, including a final close.
    pub fn take_messages(&mut self) -> Vec<Vec<u8>> {
        self.services.drain(&mut self.dom.messages);
        self.dom.messages.drain(..).map(|m| m.0).collect()
    }

    pub fn is_closed(&self) -> bool {
        self.ended
    }

    fn enter<R>(&mut self, run: impl FnOnce(&mut Self) -> io::Result<R>) -> io::Result<R> {
        if self.ended {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let result = catch_unwind(AssertUnwindSafe(|| run(self))).unwrap_or_else(|_| {
            self.app.mark_failed();
            Err(io::Error::other("page callback panicked"))
        });
        if result.is_err() {
            self.ended = true;
            self.dom.messages.clear();
        }
        if self.ended {
            self.services.close();
        }
        result
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.services.close();
    }
}

fn parse(message: &[u8]) -> io::Result<Input> {
    if message.len() > MAX_MESSAGE_BYTES {
        return Err(invalid());
    }
    Input::parse(message)
}
