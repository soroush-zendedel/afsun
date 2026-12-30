//! Exercise the native CLI as a separate process, with no physical devices.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Peer {
    child: Child,
    wire: BufReader<UnixStream>,
    root: PathBuf,
}
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Peer {
    fn new(args: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "afsun-stream-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        let dir = root.join("afsun");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(dir.join("external.sock")).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_afsun"))
            .arg("stream")
            .args(args)
            .env("XDG_RUNTIME_DIR", &root)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        Self {
            child,
            wire: BufReader::new(socket),
            root,
        }
    }
    fn request(&mut self) -> Value {
        let mut line = String::new();
        self.wire.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn send(&mut self, reply: Value) {
        writeln!(self.wire.get_mut(), "{reply}").unwrap();
    }
    fn approve(&mut self) -> Value {
        let open = self.request();
        assert_eq!(open["capability"], "text");
        self.send(json!({"v":1,"ok":true,"pending":"manual"}));
        self.send(json!({"v":1,"ok":true,"session":"grant","capabilities":["text"],"layout":open.get("layout").cloned().unwrap_or(json!("us")),"max_chars":64}));
        open
    }
    fn complete(&mut self, text: &str) {
        assert_eq!(
            self.request(),
            json!({"v":1,"op":"text","session":"grant","text":text})
        );
        self.send(json!({"v":1,"ok":true,"accepted":text.chars().count()}));
        self.send(json!({"v":1,"ok":true,"complete":text.chars().count()}));
    }
    fn finish(&mut self) {
        assert_eq!(self.request()["op"], "close");
        self.send(json!({"v":1,"ok":true,"closed":true}));
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn native_text_signals_cancel_in_flight_without_replay() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let mut peer = Peer::new(&["--start-delay", "0", "--demo"]);
        let open = peer.approve();
        assert!(open.get("device").is_none());
        let first = peer.request();
        assert_eq!(first["text"], "A little ");
        peer.send(json!({"v":1,"ok":true,"accepted":9}));
        // SAFETY: this is our own child, blocked on the completion reply.
        assert_eq!(unsafe { libc::kill(peer.child.id() as i32, signal) }, 0);
        assert_eq!(peer.request()["op"], "cancel");
        assert!(!peer.child.wait().unwrap().success());
    }
}

#[test]
fn native_text_utf8_split_across_reads_and_eof() {
    let mut peer = Peer::new(&["chosen", "--layout", "fa", "--start-delay", "0"]);
    let open = peer.approve();
    assert_eq!(open["device"], "chosen");
    assert_eq!(open["layout"], "fa");
    let mut input = peer.child.stdin.take().unwrap();
    let data = "سی".as_bytes();
    input.write_all(&data[..3]).unwrap();
    peer.complete("س");
    input.write_all(&data[3..]).unwrap();
    drop(input);
    peer.complete("ی");
    peer.finish();
}

#[test]
fn native_text_rejects_malformed_and_truncated_stdin_without_sending() {
    for (bytes, message) in [(0xff, "invalid UTF-8"), (0xd8, "incomplete UTF-8 at EOF")] {
        let mut peer = Peer::new(&["--start-delay", "0"]);
        peer.approve();
        peer.child
            .stdin
            .take()
            .unwrap()
            .write_all(&[bytes])
            .unwrap();
        assert_eq!(peer.wire.read_line(&mut String::new()).unwrap(), 0);
        assert!(!peer.child.wait().unwrap().success());
        let stderr = std::io::read_to_string(peer.child.stderr.take().unwrap()).unwrap();
        assert!(stderr.contains(message), "{stderr}");
    }
}

#[test]
fn native_text_idle_revocation_interrupts_focus_and_stdin() {
    for delay in ["30", "0"] {
        let mut peer = Peer::new(&["--start-delay", delay]);
        peer.approve();
        if delay == "0" {
            peer.child.stdin.as_mut().unwrap().write_all(b"a").unwrap();
            peer.complete("a");
        }
        peer.send(json!({"v":1,"ok":false,"error":"authorization_revoked"}));
        let mut next = String::new();
        assert_eq!(peer.wire.read_line(&mut next).unwrap(), 0);
        assert!(!peer.child.wait().unwrap().success());
        let stderr = std::io::read_to_string(peer.child.stderr.take().unwrap()).unwrap();
        assert!(stderr.contains("authorization_revoked"), "{stderr}");
    }
}

#[test]
fn native_text_direct_demo_uses_ordered_chunks() {
    let mut peer = Peer::new(&["--layout", "fa", "--demo", "--start-delay", "0"]);
    peer.approve();
    for chunk in ["سلام، ", "این یک ", "آزمایش است."] {
        peer.complete(chunk)
    }
    peer.finish();
}
