use super::*;

impl Browser {
    pub fn set_receiver(&self, receiver: crate::Addr<Vec<u8>>) -> io::Result<()> {
        let s = self.services()?;
        let mut q = s.queue.lock().unwrap();
        if q.closed {
            return Err(disconnected());
        }
        q.channel = Some(receiver);
        Ok(())
    }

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
