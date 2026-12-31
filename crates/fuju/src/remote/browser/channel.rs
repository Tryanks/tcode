//! Binary messages between a trusted application script and its UI.
//! No application payload is interpreted as a clipboard or file operation.
use super::*;

impl Browser {
    /// Set the receiver for this page's application messages. The receiver
    /// is weak and belongs to its UI scope. Senders supply untrusted bytes.
    pub fn set_receiver(&self, receiver: crate::Addr<Vec<u8>>) -> io::Result<()> {
        let s = self.services()?;
        let mut q = s.queue.lock().unwrap();
        if q.closed {
            return Err(disconnected());
        }
        q.channel = Some(receiver);
        Ok(())
    }

    /// Send opaque bytes to the application's 'fuju:message' listener.
    /// A payload must be smaller than [crate::remote::MAX_MESSAGE_BYTES].
    /// The undrained application queue is limited to 4 MiB per connection.
    pub fn post(&self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() >= crate::remote::MAX_MESSAGE_BYTES {
            return Err(bad_input());
        }
        let s = self.services()?;
        {
            let mut q = s.queue.lock().unwrap();
            if q.closed {
                return Err(disconnected());
            }
            if q.posted + 1 + bytes.len() > 4 * 1024 * 1024 || q.out.len() >= 4096 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let mut msg = Bytes(Vec::with_capacity(bytes.len() + 1));
            msg.byte(128);
            msg.0.extend_from_slice(bytes);
            q.posted += msg.0.len();
            q.out.push(msg);
        }
        (s.wake)();
        Ok(())
    }
}

impl Services {
    pub fn deliver(&self, data: Vec<u8>) {
        let receiver = self.queue.lock().unwrap().channel.clone();
        if let Some(receiver) = receiver {
            let _ = receiver.send(data);
        }
    }
}
