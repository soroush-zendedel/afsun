use super::*;
use afsun::{
    hardware::inventory::{Control, Input},
    streaming::Pace,
};

impl Harness {
    fn settings(&mut self) -> &mut Settings {
        self.cfg.streaming.entry(self.id.clone()).or_default()
    }

    fn text_session(&mut self) -> String {
        self.settings().default_device = true;
        let pending = self.request(json!({"v":1,"op":"open","capability":"text"}));
        let code = pending["pending"].as_str().unwrap();
        assert_eq!(self.trace.borrow().created, self.trace.borrow().destroyed);
        assert!(self.server.approve(&self.cfg, &self.id, "bad").is_err());
        self.server.approve(&self.cfg, &self.id, code).unwrap();
        let reply = self.read();
        assert_eq!(reply["capabilities"], json!(["text"]));
        assert!(reply.get("features").is_none());
        assert_eq!(reply["max_chars"], MAX_CHARS);
        reply["session"].as_str().unwrap().into()
    }
    fn chunk(&mut self, id: &str, text: &str) -> Value {
        self.request(json!({"v":1,"op":"text","session":id,"text":text}))
    }
    fn tick(&mut self) {
        let fds = self.server.polls();
        self.server.service(&self.cfg, &fds);
    }
    fn due(&self) -> Instant {
        self.server.binding().unwrap().stream.as_ref().unwrap().due
    }
}

#[test]
fn persisted_default_requires_enrollment_and_never_falls_back() {
    let mut h = Harness::new(false);
    let path = h.tree.0.join("config.toml");
    let open = json!({"v":1,"op":"open","capability":"text"});
    assert_eq!(h.request(open.clone())["error"], "no_default_device");
    for options in [
        &["default", "on"][..],
        &["layout", "fa"],
        &["natural", "12", "20", "100", "200"],
    ] {
        let mut args = vec!["streaming", &h.id];
        args.extend(options);
        devices::command_at(&h.cfg, &args, &path, &h.tree.0).unwrap();
        h.cfg = Config::load(&path).unwrap();
    }
    assert!(h.settings().default_device);
    assert_eq!(h.settings().layout, Layout::Fa);
    usb(&h.tree, "other", "event3", "second");
    let other = h
        .tree
        .scan()
        .devices
        .iter()
        .filter_map(devices::id)
        .find(|id| *id != h.id)
        .unwrap();
    devices::command_at(&h.cfg, &["external-enable", &other], &path, &h.tree.0).unwrap();
    h.cfg = Config::load(&path).unwrap();
    fs::remove_dir_all(h.tree.0.join("class/input/event1")).unwrap();
    h.socket = Harness::connect(&h.tree);
    Harness::pump(&mut h.server, &h.cfg);
    assert_eq!(h.request(open)["error"], "device_unavailable");
    assert_eq!(h.trace.borrow().created, 0);
    devices::command_at(&h.cfg, &["external-disable", &h.id], &path, &h.tree.0).unwrap();
    assert!(Config::load(&path).unwrap().streaming.is_empty());
}

#[test]
fn english_literal_native_order_and_credit() {
    let mut h = Harness::new(false);
    let session = h.text_session();
    let caps = h.request(json!({"v":1,"op":"capabilities","session":session}));
    assert_eq!(caps["layout"], "us");
    assert_eq!(caps["pace"]["mode"], "native");
    assert_eq!(caps["max_in_flight"], 1);
    let mut text = "Ctrl+C".to_owned();
    text.push_str(&"x".repeat(MAX_CHARS - text.len()));
    assert_eq!(h.chunk(&session, &text)["accepted"], MAX_CHARS);
    assert!(h.trace.borrow().events.is_empty());
    h.tick();
    let status = h.server.status(&h.cfg, None);
    assert_eq!(status[0].pending_chars, MAX_CHARS - 8);
    assert!(!serde_json::to_string(&status).unwrap().contains("Ctrl+C"));
    for _ in 1..8 {
        h.tick()
    }
    assert_eq!(h.read()["complete"], MAX_CHARS);
    let trace = h.trace.borrow();
    assert_eq!(trace.events.len(), 2 * MAX_CHARS + 6);
    assert_eq!(
        &trace.events[..4],
        &[
            Event::Key(KeyCode::KEY_LEFTSHIFT, true),
            Event::Key(KeyCode::KEY_C, true),
            Event::Key(KeyCode::KEY_C, false),
            Event::Key(KeyCode::KEY_LEFTSHIFT, false)
        ]
    );
    assert!(
        !trace
            .events
            .contains(&Event::Key(KeyCode::KEY_LEFTCTRL, true))
    );
    drop(trace);
    assert_eq!(h.request(json!({"v":1,"op":"close"}))["closed"], true);
    assert_eq!(h.trace.borrow().destroyed, 1);
}

#[test]
fn layout_levels_variants_and_explicit_controls() {
    let mut s = Settings::default();
    for c in ' '..='~' {
        assert!(s.keys(c).is_some(), "{c}")
    }
    s.layout = Layout::Fa;
    for (c, codes) in [
        ('س', vec![31]),
        ('پ', vec![50]),
        ('ژ', vec![42, 46]),
        ('؟', vec![42, 53]),
        ('،', vec![42, 8]),
        ('ی', vec![32]),
        ('ي', vec![42, 32]),
        ('ک', vec![39]),
        ('ك', vec![42, 44]),
        ('\u{200c}', vec![42, 48]),
        ('۱', vec![2]),
        ('1', vec![42, 100, 2]),
        ('ى', vec![100, 32]),
    ] {
        assert_eq!(
            s.keys(c),
            Some(codes.into_iter().map(KeyCode).collect()),
            "{c}"
        );
    }
    for c in ['١', 'A', '\n', '\t', '\r'] {
        assert!(s.keys(c).is_none())
    }
    s.newline = true;
    s.tab = true;
    assert_eq!(s.keys('\n'), Some(vec![KeyCode::KEY_ENTER]));
    assert_eq!(s.keys('\t'), Some(vec![KeyCode::KEY_TAB]));
}

#[test]
fn persian_override_fragmented_utf8_and_modifier_release() {
    let mut h = Harness::new(false);
    let pending =
        h.request(json!({"v":1,"op":"open","device":h.id,"capability":"text","layout":"fa"}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(grant["layout"], "fa");
    let request = format!(
        "{}\n",
        json!({"v":1,"op":"text","session":grant["session"],"text":"ب1"})
    );
    let split = request.find('ب').unwrap() + 1;
    for part in [&request.as_bytes()[..split], &request.as_bytes()[split..]] {
        h.socket.get_mut().write_all(part).unwrap();
        Harness::pump(&mut h.server, &h.cfg);
        assert!(h.trace.borrow().events.is_empty());
    }
    assert_eq!(h.read()["accepted"], 2);
    h.tick();
    assert_eq!(h.read()["complete"], 2);
    let codes = [
        (33, true),
        (33, false),
        (42, true),
        (100, true),
        (2, true),
        (2, false),
        (100, false),
        (42, false),
    ];
    assert_eq!(
        h.trace.borrow().events,
        codes.map(|(code, down)| Event::Key(KeyCode(code), down))
    );
}

#[test]
fn invalid_chunks_are_atomic_and_grants_are_disjoint() {
    for (text, err) in [
        ("safe🙂", "unsupported_character"),
        ("safe\n", "newline_denied"),
        ("safe\t", "tab_denied"),
        ("", "invalid_chunk_size"),
        (&"a".repeat(65), "invalid_chunk_size"),
    ] {
        let mut h = Harness::new(false);
        let id = h.text_session();
        assert_eq!(h.chunk(&id, text)["error"], err);
        h.tick();
        assert!(h.trace.borrow().events.is_empty());
    }
    let mut h = Harness::new(false);
    let id = h.authorize();
    assert_eq!(h.chunk(&id, "hi")["error"], "invalid_operation");
    let mut h = Harness::new(false);
    let id = h.text_session();
    assert_eq!(
        h.request(json!({"v":1,"op":"tap","session":id,"key":"A"}))["error"],
        "capability_denied"
    );
    let mut h = Harness::new(false);
    let pending = h.request(json!({"v":1,"op":"open","device":h.id,"capability":"text"}));
    assert_eq!(
        h.chunk(pending["pending"].as_str().unwrap(), "hi")["error"],
        "unauthorized"
    );
}

#[test]
fn no_pipelining_or_replay_after_reconnect() {
    let mut h = Harness::new(false);
    let id = h.text_session();
    assert_eq!(h.chunk(&id, "one")["accepted"], 3);
    assert_eq!(h.chunk(&id, "two")["error"], "queue_full");
    assert!(h.trace.borrow().events.is_empty());
    h.socket = Harness::connect(&h.tree);
    Harness::pump(&mut h.server, &h.cfg);
    let old = h.text_session();
    h.chunk(&old, "cancel me");
    fs::remove_dir_all(h.tree.0.join("class/input/event1")).unwrap();
    usb(&h.tree, "usb", "event4", "first");
    h.tick();
    assert_eq!(h.read()["error"], REVOKED);
    assert!(h.server.client.is_none());
    h.socket = Harness::connect(&h.tree);
    Harness::pump(&mut h.server, &h.cfg);
    assert_ne!(old, h.text_session());
    assert_eq!(h.chunk(&old, "late")["error"], "stale_session");
    assert!(h.trace.borrow().events.is_empty());
}

#[test]
fn deadlines_and_live_speed_never_replay() {
    let pace = Pace::Natural {
        cps: 10,
        variation: 20,
        word_ms: 30,
        sentence_ms: 120,
    };
    assert_eq!(pace.interval('a', 0), Duration::from_millis(80));
    assert_eq!(pace.interval(' ', 40), Duration::from_millis(150));
    assert_eq!(pace.interval('؟', 20), Duration::from_millis(220));
    assert!(Pace::Fixed { cps: 0 }.validate().is_err());
    let mut h = Harness::new(false);
    h.settings().pace = Pace::Fixed { cps: 1 };
    let id = h.text_session();
    h.chunk(&id, "ab");
    h.tick();
    let due = h.due();
    h.server
        .advance(&h.cfg, due - Duration::from_nanos(1))
        .unwrap();
    assert_eq!(h.trace.borrow().events.len(), 2);
    h.server.advance(&h.cfg, due).unwrap();
    assert_eq!(h.read()["complete"], 2);
    h.chunk(&id, "c");
    h.tick();
    assert_eq!(h.trace.borrow().events.len(), 4);
    h.settings().pace = Pace::Native;
    h.server.configure(&h.cfg, true);
    h.tick();
    assert_eq!(h.read()["complete"], 1);
}

#[test]
fn live_speed_change_applies_at_next_character_boundary_and_preserves_order() {
    let mut h = Harness::new(false);
    h.settings().pace = Pace::Fixed { cps: 1 };
    let id = h.text_session();
    h.chunk(&id, "abc");

    h.server.advance(&h.cfg, Instant::now()).unwrap();
    assert_eq!(
        h.server.rhythm_action("speed_up"),
        Some(("Afsun — Typing speed", "2 chars/s · Fixed".into()))
    );
    let status = h.server.status(&h.cfg, None);
    assert_eq!(status[0].effective_pace, Some(Pace::Fixed { cps: 2 }));
    assert!(status[0].pace_temporary);

    h.server.advance(&h.cfg, Instant::now()).unwrap();
    let due = h.due();
    h.server.advance(&h.cfg, due).unwrap();
    assert_eq!(h.read()["complete"], 3);
    let keys = h
        .trace
        .borrow()
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Key(key, true) => Some(*key),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(keys, [KeyCode::KEY_A, KeyCode::KEY_B, KeyCode::KEY_C]);
}

#[test]
fn only_designated_presses_cancel_idle_or_paced_stream() {
    for idle in [false, true] {
        let mut h = Harness::new(false);
        h.cfg.devices.as_mut().unwrap()[0].enabled = true;
        h.settings().stop_on_press = true;
        h.settings().pace = Pace::Fixed { cps: 1 };
        let id = h.text_session();
        if !idle {
            h.chunk(&id, "HELLO");
            h.tick();
        }
        h.server.physical(
            "mouse",
            &[
                Input::PointerFrame(vec![]),
                Input::Press(Control::Button(272)),
            ],
        );
        h.server
            .physical("personal", &[Input::Press(Control::Key(30))]);
        h.server.lost("other");
        h.server
            .physical(&h.id, &[Input::Release(Control::Key(30))]);
        assert!(h.server.binding().is_some());
        h.server.physical(&h.id, &[Input::Press(Control::Key(30))]);
        assert_eq!(h.read()["error"], "physical_input");
        h.tick();
        assert_eq!(h.trace.borrow().destroyed, 1);
        assert_eq!(h.trace.borrow().events.len(), if idle { 0 } else { 4 });
    }
}

#[test]
fn rhythm_cancel_uses_session_cleanup_and_stops_paced_output() {
    let mut h = Harness::new(false);
    h.settings().pace = Pace::Fixed { cps: 1 };
    let id = h.text_session();
    h.chunk(&id, "ABCDEFGH");
    h.tick();
    h.server.advance(&h.cfg, Instant::now()).unwrap();
    assert_eq!(h.trace.borrow().events.len(), 4);
    assert_eq!(
        h.server.rhythm_action("cancel"),
        Some((
            "Afsun — Stream cancelled",
            "External text session ended".into()
        ))
    );
    assert_eq!(h.read()["error"], "stream_cancelled");
    h.tick();
    assert_eq!(h.trace.borrow().events.len(), 4);
    assert_eq!(h.trace.borrow().destroyed, 1);
}

#[test]
fn lost_press_source_cancels_before_first_key_and_default_is_opt_in() {
    let mut h = Harness::new(false);
    assert!(!h.settings().stop_on_press);
    h.cfg.devices.as_mut().unwrap()[0].enabled = true;
    h.settings().stop_on_press = true;
    let id = h.text_session();
    assert_eq!(h.server.managed_guard(), Some(h.id.as_str()));
    assert_eq!(h.chunk(&id, "stop")["accepted"], 4);
    h.server.monitor_lost();
    h.tick();
    assert_eq!(h.read()["error"], "press_monitor_unavailable");
    assert_eq!(h.trace.borrow().destroyed, 1);
    assert!(h.trace.borrow().events.is_empty());
}

#[test]
fn stream_shutdown_exit_revoke_cancel_and_device_loss() {
    for paused in [false, true] {
        for cause in ["shutdown", "exit", "revoke", "cancel", "loss", "policy"] {
            let mut h = Harness::new(false);
            let id = h.text_session();
            h.chunk(&id, "ABCDEFGHcancelled");
            h.tick();
            if paused {
                h.server
                    .client
                    .as_mut()
                    .unwrap()
                    .binding
                    .as_mut()
                    .unwrap()
                    .stream
                    .as_mut()
                    .unwrap()
                    .pause_resume = true;
                h.server.rhythm_action("pause").unwrap();
                assert_eq!(h.read()["state"], "paused");
            }
            match cause {
                "shutdown" => h.server.shutdown(),
                "exit" => {
                    h.socket
                        .get_mut()
                        .shutdown(std::net::Shutdown::Both)
                        .unwrap();
                    Harness::pump(&mut h.server, &h.cfg);
                }
                "revoke" => {
                    h.server.revoke(&h.id).unwrap();
                }
                "cancel" => assert_eq!(h.request(json!({"v":1,"op":"cancel"}))["closed"], true),
                "policy" => {
                    h.settings().newline = true;
                    h.server.configure(&h.cfg, true);
                }
                _ => {
                    fs::remove_dir_all(h.tree.0.join("class/input/event1")).unwrap();
                    h.server.check(&h.cfg, Some(&h.tree.scan()));
                    h.tick();
                }
            }
            if !matches!(cause, "cancel" | "exit") {
                assert_eq!(h.read()["error"], REVOKED)
            }
            h.tick();
            assert_eq!(h.trace.borrow().events.len(), 32);
            assert_eq!(h.trace.borrow().destroyed, 1);
        }
    }
}

#[test]
fn failed_chord_releases_all_attempted_keys() {
    let mut h = Harness::new(false);
    let log = h.trace.clone();
    h.server.create = Box::new(move || {
        let mock = Mock(log.clone());
        Ok(Box::new(move |events| {
            mock.send(events)?;
            if events == [Event::Key(KeyCode::KEY_A, true)] {
                return Err(io::Error::other("mock failure"));
            }
            Ok(())
        }))
    });
    let id = h.text_session();
    h.chunk(&id, "AB");
    h.tick();
    assert_eq!(h.read()["error"], UNAVAILABLE);
    assert_eq!(
        h.trace.borrow().events,
        [
            Event::Key(KeyCode::KEY_LEFTSHIFT, true),
            Event::Key(KeyCode::KEY_A, true),
            Event::Key(KeyCode::KEY_A, false),
            Event::Key(KeyCode::KEY_LEFTSHIFT, false)
        ]
    );
    assert_eq!(h.trace.borrow().destroyed, 1);
}

#[test]
fn text_budget_defers_one_chunk_without_spending_keyboard_requests() {
    let mut h = Harness::new(false);
    let id = h.text_session();
    let remaining = h.server.remaining;
    for _ in 0..3 {
        h.chunk(&id, "x");
        h.tick();
        assert_eq!(h.read()["complete"], 1);
    }
    assert!(h.server.remaining >= remaining);
    let mut stream = Stream::new(&h.cfg, &h.id, None);
    let now = Instant::now();
    for _ in 0..CHUNKS_PER_SECOND {
        stream.accept("a", now).unwrap();
        assert!(stream.due <= now);
        stream.queue.clear();
    }
    stream.accept("a", now).unwrap();
    assert!(stream.due > now);
}

#[test]
fn native_mock_measurements() {
    // The full timing sample is opt-in. Regular CI still exercises one
    // complete maximum-sized request and cancellation over a Unix socket.
    let measure = std::env::var_os("AFSUN_MEASURE_STREAM").is_some();
    for cps in [0, 20, 100] {
        if cps != 0 && !measure {
            continue;
        }
        let mut h = Harness::new(false);
        if cps != 0 {
            h.settings().pace = Pace::Fixed { cps }
        }
        let id = h.text_session();
        let rounds = if measure && cps == 0 { 769 } else { 1 };
        let chunk = "aB".repeat(MAX_CHARS / 2);
        let timestamp = Rc::new(std::cell::Cell::new(None));
        let capture = timestamp.clone();
        let grant = h
            .server
            .client
            .as_mut()
            .unwrap()
            .binding
            .as_mut()
            .unwrap()
            .grant
            .as_mut()
            .unwrap();
        let mut emit = std::mem::replace(&mut grant.emit, Box::new(|_| unreachable!()));
        grant.emit = Box::new(move |events| {
            if capture.get().is_none() {
                capture.set(Some(Instant::now()));
            }
            emit(events)
        });
        let mut accepted = vec![];
        let mut first = vec![];
        let cpu = || {
            let mut t = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: t is writable for one timespec.
            assert_eq!(
                unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) },
                0
            );
            t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
        };
        let cpu_start = cpu();
        let start = Instant::now();
        for _ in 0..rounds {
            timestamp.set(None);
            let at = Instant::now();
            assert_eq!(h.chunk(&id, &chunk)["accepted"], MAX_CHARS);
            accepted.push(at.elapsed());
            while !h
                .server
                .binding()
                .unwrap()
                .stream
                .as_ref()
                .unwrap()
                .queue
                .is_empty()
            {
                let mut fds = h.server.polls();
                let timeout = h.server.timeout(200);
                // SAFETY: poll array and all live fds are owned by this harness.
                assert!(unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } >= 0);
                h.server.service(&h.cfg, &fds);
            }
            first.push(timestamp.get().unwrap().duration_since(at));
            assert_eq!(h.read()["complete"], MAX_CHARS);
        }
        let elapsed = start.elapsed().as_secs_f64();
        let usage = (cpu() - cpu_start) * 100.0 / elapsed;
        accepted.sort();
        first.sort();
        assert_eq!(h.trace.borrow().events.len(), rounds * MAX_CHARS * 3);
        h.chunk(&id, "cancel");
        let at = Instant::now();
        assert_eq!(h.request(json!({"v":1,"op":"cancel"}))["closed"], true);
        let cancel = at.elapsed();
        println!(
            "mock {cps} cps setting: {:.1} chars/s {:.1} key events/s CPU {:.2}% median accept {:?} first key {:?} cancel {:?}",
            (rounds * MAX_CHARS) as f64 / elapsed,
            h.trace.borrow().events.len() as f64 / elapsed,
            usage,
            accepted[rounds / 2],
            first[rounds / 2],
            cancel
        );
    }
}

#[test]
fn direct_rust_producer_and_server_share_completion_and_idle_cancellation() {
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    // Replace the harness's raw test peer with the actual public client.
    h.socket
        .get_mut()
        .shutdown(std::net::Shutdown::Both)
        .unwrap();
    Harness::pump(&mut h.server, &h.cfg);
    let path = h.tree.0.join("external.sock");
    let (tx, rx) = mpsc::sync_channel(1);
    let producer = thread::spawn(move || {
        let mut client = afsun::text_client::TextClient::connect(&path, None).unwrap();
        client
            .open(None, None, |code| tx.send(code.to_owned()).unwrap())
            .unwrap();
        for word in ["Hello", " world"] {
            client.type_and_wait(word).unwrap()
        }
        tx.send("finished".into()).unwrap();
        let err = client
            .wait(None, Some(Instant::now() + Duration::from_secs(2)))
            .unwrap_err();
        assert_eq!(err.to_string(), REVOKED);
    });
    Harness::pump(&mut h.server, &h.cfg);
    Harness::pump(&mut h.server, &h.cfg);
    let code = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    h.server.approve(&h.cfg, &h.id, &code).unwrap();
    for _ in 0..2 {
        Harness::pump(&mut h.server, &h.cfg);
        h.tick();
    }
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "finished");
    h.server.revoke(&h.id).unwrap();
    producer.join().unwrap();
    assert_eq!(h.trace.borrow().events.len(), 24);
    assert_eq!(h.trace.borrow().destroyed, 1);
}

#[test]
fn bluetooth_link_loss_cancels_pending_text_without_a_client_write() {
    let mut h = Harness::new(true);
    let pending = h.request(json!({"v":1,"op":"open","capability":"text","device":h.id}));
    let link = h
        .server
        .client
        .as_mut()
        .unwrap()
        .binding
        .as_mut()
        .unwrap()
        .link
        .as_mut()
        .unwrap();
    link.confirmed = Some(link.updates.recv_timeout(Duration::from_secs(1)).unwrap());
    let (tx, rx) = mpsc::sync_channel(1);
    link.updates = rx;
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(
        h.chunk(grant["session"].as_str().unwrap(), "never")["accepted"],
        5
    );
    drop(tx);
    h.tick();
    assert_eq!(h.read()["error"], REVOKED);
    assert!(h.trace.borrow().events.is_empty());
    assert_eq!(h.trace.borrow().destroyed, 1);
}

#[test]
fn negotiated_pause_retains_credit_order_and_pace() {
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    h.settings().pace = Pace::Fixed { cps: 1 };
    let pending =
        h.request(json!({"v":1,"op":"open","capability":"text","features":["pause_resume"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(grant["features"], json!(["pause_resume"]));
    let id = grant["session"].as_str().unwrap();
    assert_eq!(h.chunk(id, "abc")["accepted"], 3);
    h.tick();
    h.server.rhythm_action("pause").unwrap();
    assert_eq!(h.read()["state"], "paused");
    assert!(h.server.rhythm_action("pause").is_none());
    let count = h.trace.borrow().events.len();
    h.server
        .advance(&h.cfg, Instant::now() + Duration::from_secs(3600))
        .unwrap();
    assert_eq!(h.trace.borrow().events.len(), count);
    assert_eq!(h.server.timeout(1000), 1000);
    let status = h.request(json!({"v":1,"op":"capabilities","session":id}));
    assert_eq!(status["state"], "paused");
    h.server.rhythm_action("speed_up").unwrap();
    h.server.rhythm_action("resume").unwrap();
    assert_eq!(h.read()["state"], "running");
    assert!(h.server.rhythm_action("resume").is_none());
    h.tick();
    assert_eq!(h.server.status(&h.cfg, None)[0].pending_chars, 1);
    h.server.advance(&h.cfg, h.due()).unwrap();
    assert_eq!(h.read()["complete"], 3);
    let keys: Vec<_> = h
        .trace
        .borrow()
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Key(k, true) => Some(*k),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [KeyCode::KEY_A, KeyCode::KEY_B, KeyCode::KEY_C]);
    h.server.rhythm_action("toggle_pause").unwrap();
    assert_eq!(h.read()["state"], "paused");
    assert_eq!(h.chunk(id, "d")["accepted"], 1);
    h.tick();
    assert_eq!(h.server.status(&h.cfg, None)[0].pending_chars, 1);
    h.server.rhythm_action("cancel").unwrap();
    assert_eq!(h.read()["error"], "stream_cancelled");
    assert!(h.server.rhythm_action("resume").is_none());
}

#[test]
fn legacy_pause_is_unavailable_and_stream_keeps_running() {
    let mut h = Harness::new(false);
    let id = h.text_session();
    assert_eq!(
        h.server.rhythm_action("pause").unwrap().0,
        "Afsun — Pause unavailable"
    );
    h.chunk(&id, "a");
    h.tick();
    assert_eq!(h.read()["complete"], 1);
}

#[test]
fn producer_controls_require_negotiation_and_work_while_paused() {
    let mut h = Harness::new(false);
    assert!(h.server.rhythm_action("tolerance_up").is_none());
    h.settings().default_device = true;
    let pending = h.request(json!({"v":1,"op":"open","capability":"text","features":["pause_resume","producer_controls"]}));
    assert!(
        pending.get("pending").is_some(),
        "unexpected open reply: {pending}"
    );
    assert!(h.server.rhythm_action("tolerance_up").is_none());
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(
        grant["features"],
        json!(["pause_resume", "producer_controls"])
    );
    h.server.rhythm_action("pause").unwrap();
    assert_eq!(h.read()["event"], "session_state");
    assert!(h.server.rhythm_action("tolerance_up").is_none());
    let event = h.read();
    assert_eq!(event["event"], "producer_control");
    assert_eq!(
        event["control"],
        json!({"type":"inference_tolerance","direction":"up"})
    );
    assert!(h.server.binding().unwrap().stream.as_ref().unwrap().paused);
    h.server.rhythm_action("cancel").unwrap();
    assert_eq!(h.read()["error"], "stream_cancelled");
}

#[test]
fn producer_control_burst_is_bounded_and_legacy_receives_none() {
    let mut h = Harness::new(false);
    let id = h.text_session();
    assert!(
        h.server
            .rhythm_action("tolerance_down")
            .unwrap()
            .0
            .contains("unavailable")
    );
    h.server.rhythm_action("cancel").unwrap();
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending =
        h.request(json!({"v":1,"op":"open","capability":"text","features":["producer_controls"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(grant["features"], json!(["producer_controls"]));
    for _ in 0..8 {
        assert!(h.server.rhythm_action("tolerance_down").is_none());
        assert_eq!(h.read()["event"], "producer_control");
    }
    let limited = h.server.rhythm_action("tolerance_down").unwrap();
    assert!(limited.0.contains("limited"));
    assert!(h.server.binding().is_some());
    h.server.rhythm_action("cancel").unwrap();
    assert_eq!(h.read()["error"], "stream_cancelled");
    assert_ne!(id, grant["session"].as_str().unwrap());
}

#[test]
fn producer_status_feedback_is_negotiated_authorized_and_coalesced() {
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending =
        h.request(json!({"v":1,"op":"open","capability":"text","features":["producer_status"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(grant["features"], json!(["producer_status"]));
    let session = grant["session"].as_str().unwrap();
    let first = h.request(json!({"v":1,"op":"producer_status","session":session,
        "tolerance":0.6917,"uncertainty":0.6917,"generation":42,"state":"generating"}));
    assert_eq!(first["accepted"], true);
    assert_eq!(
        h.server.feedback_notice.as_ref().unwrap().1,
        "69%\nUncertainty: 69.17%\nGenerating"
    );
    let second = h.request(json!({"v":1,"op":"producer_status","session":session,
        "tolerance":0.7,"state":"paused"}));
    assert_eq!(second["accepted"], true);
    assert_eq!(h.server.feedback_notice.as_ref().unwrap().1, "70%\nPaused");
    let status = &h.server.status(&h.cfg, Some(&h.id))[0];
    assert_eq!(status.inference_tolerance, Some(0.7));
    assert_eq!(status.inference_uncertainty, None);
    assert_eq!(status.inference_generation, None);
    assert_eq!(status.producer_state.as_deref(), Some("paused"));
    h.server.rhythm_action("cancel");
    assert!(h.server.feedback_notice.is_none());
    let status = &h.server.status(&h.cfg, Some(&h.id))[0];
    assert_eq!(status.inference_tolerance, None);

    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending =
        h.request(json!({"v":1,"op":"open","capability":"text","features":["producer_status"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let session = h.read()["session"].as_str().unwrap().to_owned();
    h.request(json!({"v":1,"op":"producer_status","session":session,"tolerance":0.5}));
    assert!(h.server.feedback_notice.is_some());
    h.server.revoke(&h.id).unwrap();
    assert!(h.server.feedback_notice.is_none());
    assert_eq!(
        h.server.status(&h.cfg, Some(&h.id))[0].inference_tolerance,
        None
    );
}

#[test]
fn producer_status_rejects_unnegotiated_wrong_session_and_malformed_values() {
    let mut h = Harness::new(false);
    let session = h.text_session();
    let result = h.request(json!({"v":1,"op":"producer_status","session":session,"tolerance":0.7}));
    assert_eq!(result["error"], "producer_status_not_negotiated");

    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending =
        h.request(json!({"v":1,"op":"open","capability":"text","features":["producer_status"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let _session = h.read()["session"].as_str().unwrap().to_owned();
    let result = h.request(json!({"v":1,"op":"producer_status","session":"wrong","tolerance":0.7}));
    assert_eq!(result["error"], "stale_session");
    assert!(h.server.feedback_notice.is_none());

    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending =
        h.request(json!({"v":1,"op":"open","capability":"text","features":["producer_status"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let session = h.read()["session"].as_str().unwrap().to_owned();
    let result = h.request(json!({"v":1,"op":"producer_status","session":session,"tolerance":1.01,"uncertainty":-0.1,"state":"working"}));
    assert_eq!(result["error"], "invalid_producer_status");
    assert!(h.server.feedback_notice.is_none());
}

#[test]
fn manual_step_uses_single_fresh_ready_id_and_status_is_strict() {
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending = h.request(json!({"v":1,"op":"open","capability":"text","features":["pause_resume","producer_controls","producer_status","manual_step_v1"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(
        grant["features"],
        json!([
            "pause_resume",
            "producer_controls",
            "producer_status",
            "manual_step_v1"
        ])
    );
    let session = grant["session"].as_str().unwrap();
    let status = json!({"v":1,"op":"producer_status","session":session,"tolerance":0.66,"state":"paused","manual":{"phase":"waiting","committed":6,"ready_id":7}});
    assert_eq!(h.request(status.clone())["accepted"], true);
    assert!(h.server.rhythm_action("token_step").is_none());
    assert_eq!(
        h.read()["control"],
        json!({"type":"token_step","ready_id":7})
    );
    assert!(h.server.rhythm_action("token_step").is_none());
    // Repeated snapshots are idempotent and cannot restore the spent opportunity.
    h.request(status);
    assert!(h.server.rhythm_action("token_step").is_none());
    let malformed = h.request(json!({"v":1,"op":"producer_status","session":session,"tolerance":0.66,"manual":{"phase":"waiting","committed":6,"ready_id":null,"unexpected":true}}));
    assert_eq!(malformed["error"], "invalid_request");
}

#[test]
fn manual_status_requires_full_negotiation_and_tolerance_opt_in() {
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending = h.request(json!({"v":1,"op":"open","capability":"text","features":["producer_controls","producer_status","manual_step_v1"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let grant = h.read();
    assert_eq!(
        grant["features"],
        json!(["producer_controls", "producer_status"])
    );
    let session = grant["session"].as_str().unwrap();
    let rejected = h.request(json!({"v":1,"op":"producer_status","session":session,"tolerance":0.5,"manual":{"phase":"idle","committed":0}}));
    assert_eq!(rejected["error"], "manual_step_not_negotiated");
}

#[test]
fn manual_pause_requires_new_readiness_and_tolerance_is_opt_in() {
    let mut h = Harness::new(false);
    h.settings().default_device = true;
    let pending = h.request(json!({"v":1,"op":"open","capability":"text","features":["pause_resume","producer_controls","producer_status","manual_step_v1"]}));
    h.server
        .approve(&h.cfg, &h.id, pending["pending"].as_str().unwrap())
        .unwrap();
    let session = h.read()["session"].as_str().unwrap().to_owned();
    let status = |ready_id, tolerance_enabled| json!({"v":1,"op":"producer_status","session":session,"tolerance":0.5,"manual":{"phase":"waiting","committed":0,"ready_id":ready_id,"tolerance_enabled":tolerance_enabled}});
    h.request(status(1, false));
    h.server.rhythm_action("tolerance_up");
    assert!(h.server.rhythm_action("token_step").is_none());
    assert_eq!(h.read()["control"]["type"], "token_step");
    h.server.rhythm_action("pause");
    let _ = h.read();
    h.server.rhythm_action("resume");
    let _ = h.read();
    h.request(status(1, true));
    assert!(h.server.rhythm_action("token_step").is_none());
    h.request(status(2, true));
    h.server.rhythm_action("tolerance_up");
    assert_eq!(h.read()["control"]["type"], "inference_tolerance");
    assert!(h.server.rhythm_action("token_step").is_none());
    assert_eq!(h.read()["control"]["ready_id"], 2);
    for _ in 0..5 {
        assert!(h.server.rhythm_action("tolerance_down").is_none());
        assert_eq!(h.read()["control"]["type"], "inference_tolerance");
    }
    assert!(
        h.server
            .rhythm_action("tolerance_down")
            .unwrap()
            .0
            .contains("limited")
    );
}
