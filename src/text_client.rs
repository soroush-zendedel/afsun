//! Synchronous, one-credit external text client. No administrative IPC.
use crate::{
    Result,
    streaming::{Layout, MAX_CHARS},
};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    path::Path,
    time::{Duration, Instant},
};

pub struct TextClient {
    socket: UnixStream,
    buffer: Vec<u8>,
    session: String,
    cancel_fd: RawFd,
}

impl AsRawFd for TextClient {
    fn as_raw_fd(&self) -> RawFd {
        self.socket.as_raw_fd()
    }
}

impl TextClient {
    /// The optional cancellation descriptor must remain live for this client.
    pub fn connect(path: &Path, cancel: Option<RawFd>) -> Result<Self> {
        let socket = UnixStream::connect(path)?;
        socket.set_write_timeout(Some(Duration::from_millis(500)))?;
        Ok(Self {
            socket,
            buffer: vec![],
            session: String::new(),
            cancel_fd: cancel.unwrap_or(-1),
        })
    }

    fn send(&mut self, data: Value) -> Result<()> {
        self.socket.write_all(format!("{data}\n").as_bytes())?;
        Ok(())
    }

    // Poll the socket even during focus delay and idle stdin. Cancellation
    // terminates this connection, including any outstanding chunk.
    fn ready(&mut self, input: Option<RawFd>, until: Option<Instant>) -> Result<bool> {
        loop {
            let fd = |fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let mut fds = [
                fd(self.cancel_fd),
                fd(self.as_raw_fd()),
                fd(input.unwrap_or(-1)),
            ];
            let queued = self.buffer.contains(&b'\n');
            let timeout = if queued {
                0
            } else {
                until.map_or(-1, |t| {
                    t.saturating_duration_since(Instant::now())
                        .as_micros()
                        .div_ceil(1000)
                        .min(i32::MAX as u128) as i32
                })
            };
            // SAFETY: all three poll slots are writable for the call.
            if unsafe { libc::poll(fds.as_mut_ptr(), 3, timeout) } < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err.into());
            }
            if fds[0].revents != 0 {
                self.cancel();
                return Err("stream cancelled".into());
            }
            if queued || fds[1].revents != 0 {
                return Ok(true);
            }
            if fds[2].revents != 0 || until.is_some_and(|t| Instant::now() >= t) {
                return Ok(false);
            }
        }
    }

    fn receive(&mut self, timeout: u64) -> Result<Value> {
        let until = Instant::now() + Duration::from_secs(timeout);
        loop {
            if !self.ready(None, Some(until))? {
                return Err("external reply timeout".into());
            }
            if let Some(i) = self.buffer.iter().position(|&b| b == b'\n') {
                let line = self.buffer.drain(..=i).collect::<Vec<_>>();
                let reply: Value = serde_json::from_slice(&line)?;
                if reply["v"] != 1 || reply["ok"] != true {
                    return Err(reply["error"]
                        .as_str()
                        .unwrap_or("invalid external reply")
                        .to_owned()
                        .into());
                }
                return Ok(reply);
            }
            let mut bytes = [0; 2048];
            let limit = bytes.len() - self.buffer.len();
            if limit == 0 {
                return Err("oversized external reply".into());
            }
            let n = self.socket.read(&mut bytes[..limit])?;
            if n == 0 {
                return Err("external session disconnected".into());
            }
            self.buffer.extend_from_slice(&bytes[..n]);
        }
    }

    pub fn open(
        &mut self,
        device: Option<&str>,
        layout: Option<Layout>,
        approval: impl FnOnce(&str),
    ) -> Result<Value> {
        let mut msg = json!({"v":1,"op":"open","capability":"text"});
        if let Some(id) = device {
            msg["device"] = json!(id)
        }
        if let Some(layout) = layout {
            msg["layout"] = json!(layout)
        }
        self.send(msg)?;
        let pending = self.receive(5)?;
        approval(pending["pending"].as_str().ok_or("approval code missing")?);
        let grant = self.receive(65)?;
        if grant["capabilities"] != json!(["text"]) || grant["max_chars"] != MAX_CHARS {
            return Err("unexpected text grant".into());
        }
        self.session = grant["session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("no session")?
            .into();
        Ok(grant)
    }

    /// Wait for input readiness or a deadline, propagating unsolicited errors.
    pub fn wait(&mut self, input: Option<RawFd>, until: Option<Instant>) -> Result<()> {
        if self.ready(input, until)? {
            self.receive(2)?;
            return Err("unexpected external message".into());
        }
        Ok(())
    }

    pub fn type_and_wait(&mut self, text: &str) -> Result<()> {
        let n = text.chars().count();
        if self.session.is_empty() || !(1..=MAX_CHARS).contains(&n) {
            return Err("need a grant and 1–64 characters".into());
        }
        self.wait(None, Some(Instant::now()))?;
        self.send(json!({"v":1,"op":"text","session":self.session,"text":text}))?;
        if self.receive(5)?["accepted"] != n {
            return Err("invalid acceptance count".into());
        }
        // Maximum delay per character is 1.5 s + 5 s, including the
        // previous chunk's final pause. Allow time for scheduling.
        if self.receive(7 * n as u64 + 10)?["complete"] != n {
            return Err("invalid completion count".into());
        }
        Ok(())
    }

    pub fn cancel(&mut self) {
        let _ = self.send(json!({"v":1,"op":"cancel"}));
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        self.session.clear();
    }

    pub fn finish(mut self) -> Result<()> {
        self.send(json!({"v":1,"op":"close"}))?;
        if self.receive(2)?["closed"] != true {
            return Err("missing close acknowledgement".into());
        }
        Ok(())
    }
}
