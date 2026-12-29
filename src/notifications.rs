//! Optional, best-effort delivery through the user's freedesktop notification service.
use afsun::config::Notifications;
use std::{
    collections::HashMap,
    sync::mpsc::{self, SyncSender, TrySendError},
    thread,
    time::Duration,
};

const QUEUE_LIMIT: usize = 32;
const DBUS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub key: String,
    pub title: String,
    pub body: String,
    pub duration_ms: i32,
}

fn safe_text(value: &str, limit: usize) -> String {
    let mut out = String::new();
    for ch in value.chars().filter(|ch| !ch.is_control()).take(limit) {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn selection_notices(
    label: &str,
    before: (&str, &str, &str),
    after: (&str, &str, &str),
    settings: &Notifications,
) -> Vec<Notice> {
    if !settings.enabled {
        return Vec::new();
    }
    let mut notices = Vec::new();
    for (changed, enabled, key, body) in [
        (
            before.0 != after.0,
            settings.profile_changes,
            "profile",
            format!("Profile: {}", after.0),
        ),
        (
            before.1 != after.1,
            settings.group_changes,
            "group",
            format!("Group: {}", after.1),
        ),
        (
            before.2 != after.2,
            settings.dial_mode_changes,
            "dial",
            format!("Dial mode: {}", after.2),
        ),
    ] {
        if changed && enabled {
            notices.push(Notice {
                key: format!("{label}:{key}"),
                title: format!("Afsun — {label}"),
                body,
                duration_ms: settings.duration_ms as i32,
            });
        }
    }
    notices
}

pub trait Backend: Send + 'static {
    fn notify(&mut self, notice: &Notice, replacement: u32) -> Result<u32, String>;
}

pub struct Notifier {
    settings: Notifications,
    tx: Option<SyncSender<Notice>>,
}

impl Notifier {
    pub fn new(settings: Notifications) -> Self {
        Self::with_backend(settings, Box::new(FreedesktopBackend))
    }

    fn with_backend(settings: Notifications, mut backend: Box<dyn Backend>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Notice>(QUEUE_LIMIT);
        let worker_started = thread::Builder::new()
            .name("afsun-notifications".into())
            .spawn(move || {
                let mut replacements = HashMap::<String, u32>::new();
                while let Ok(first) = rx.recv() {
                    // Coalesce bursts: retain only the last state per device/event key.
                    let mut batch = HashMap::new();
                    batch.insert(first.key.clone(), first);
                    while let Ok(notice) = rx.recv_timeout(Duration::from_millis(100)) {
                        batch.insert(notice.key.clone(), notice);
                    }
                    for (key, notice) in batch {
                        let previous = replacements.get(&key).copied().unwrap_or(0);
                        if let Ok(id) = backend.notify(&notice, previous) {
                            replacements.insert(key, id);
                        }
                    }
                }
            })
            .is_ok();
        Self {
            settings,
            tx: worker_started.then_some(tx),
        }
    }

    pub fn update(&mut self, settings: Notifications) {
        self.settings = settings;
    }

    pub fn status(&self) -> &'static str {
        if self.settings.enabled {
            "enabled"
        } else {
            "disabled"
        }
    }

    pub fn event(&self, key: &str, title: &str, body: &str, enabled: bool) {
        if !self.settings.enabled || !enabled {
            return;
        }
        let Some(tx) = &self.tx else {
            return;
        };
        let notice = Notice {
            key: key.to_owned(),
            title: safe_text(title, 120),
            body: safe_text(body, 240),
            duration_ms: self.settings.duration_ms as i32,
        };
        match tx.try_send(notice) {
            Ok(()) | Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {}
        }
    }

    pub fn test(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Notice {
                key: "test".into(),
                title: "Afsun".into(),
                body: "Test notification".into(),
                duration_ms: self.settings.duration_ms as i32,
            });
        }
    }
}

struct FreedesktopBackend;

fn notification_owner(connection: &zbus::blocking::Connection) -> Result<String, String> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &("org.freedesktop.Notifications",),
        )
        .map_err(|error| error.to_string())?;
    reply
        .body()
        .deserialize::<String>()
        .map_err(|error| error.to_string())
}

impl Backend for FreedesktopBackend {
    fn notify(&mut self, notice: &Notice, replacement: u32) -> Result<u32, String> {
        use zbus::{blocking::connection::Builder, zvariant::OwnedValue};
        let connection = Builder::session()
            .map_err(|error| error.to_string())?
            .method_timeout(DBUS_TIMEOUT)
            .build()
            .map_err(|error| error.to_string())?;
        // Resolve an already-running service first. Addressing its unique bus
        // owner prevents D-Bus service activation as a side effect.
        let owner = notification_owner(&connection)?;
        let proxy = zbus::blocking::Proxy::new(
            &connection,
            owner,
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .map_err(|error| error.to_string())?;
        let mut hints = HashMap::<String, OwnedValue>::new();
        hints.insert("transient".into(), OwnedValue::from(true));
        let reply: u32 = proxy
            .call(
                "Notify",
                &(
                    "Afsun",
                    replacement,
                    "",
                    notice.title.as_str(),
                    notice.body.as_str(),
                    Vec::<String>::new(),
                    hints,
                    notice.duration_ms,
                ),
            )
            .map_err(|error| error.to_string())?;
        Ok(reply)
    }
}

pub fn session_bus_available() -> bool {
    use zbus::blocking::connection::Builder;
    let Ok(builder) = Builder::session() else {
        return false;
    };
    let Ok(connection) = builder.method_timeout(DBUS_TIMEOUT).build() else {
        return false;
    };
    notification_owner(&connection).is_ok()
}

pub fn settings_status(settings: &Notifications) -> String {
    let service = if session_bus_available() {
        "Available"
    } else {
        "Unavailable"
    };
    format!(
        "Notifications: {}\nSystem service: {service}\nDuration: {} ms",
        if !settings.enabled {
            "Disabled by user"
        } else if service == "Available" {
            "Enabled and available"
        } else {
            "Enabled but unavailable"
        },
        settings.duration_ms
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Mock(Arc<Mutex<Vec<(Notice, u32)>>>);
    impl Backend for Mock {
        fn notify(&mut self, notice: &Notice, replacement: u32) -> Result<u32, String> {
            self.0.lock().unwrap().push((notice.clone(), replacement));
            Ok(replacement + 1)
        }
    }

    #[test]
    fn disabled_notifications_never_enqueue() {
        let notifier = Notifier::new(Notifications::default());
        notifier.event("profile", "Afsun", "Firefox", true);
        assert_eq!(notifier.status(), "disabled");
    }

    #[test]
    fn notice_contents_are_bounded_and_do_not_accept_private_payload_fields() {
        let settings = Notifications {
            enabled: true,
            ..Notifications::default()
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let notifier = Notifier {
            settings,
            tx: Some(tx),
        };
        notifier.event("profile:id", "Afsun — Keyboard", &"x".repeat(500), true);
        assert_eq!(rx.recv().unwrap().body.len(), 240);
        assert_eq!(safe_text("<Afsun>\n", 20), "&lt;Afsun&gt;");
    }

    #[test]
    fn notifications_use_replacement_keys_and_bounded_delivery() {
        let settings = Notifications {
            enabled: true,
            ..Notifications::default()
        };
        let seen = Mock::default();
        let notifier = Notifier::with_backend(settings, Box::new(seen.clone()));
        notifier.event("dev:profile", "Afsun — Keyboard", "Firefox", true);
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while seen.0.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        notifier.event("dev:profile", "Afsun — Keyboard", "Drawing", true);
        while seen.0.lock().unwrap().len() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let values = seen.0.lock().unwrap();
        assert!(values.iter().all(|(notice, _)| notice.key == "dev:profile"));
        assert_eq!(values.len(), 2);
        assert_eq!(values[1].1, 1);
    }

    #[test]
    fn selection_notices_only_report_confirmed_changes_and_use_friendly_device_label() {
        let settings = Notifications {
            enabled: true,
            ..Notifications::default()
        };
        assert!(
            selection_notices(
                "Remote — Bluetooth",
                ("Firefox", "main", "zoom"),
                ("Firefox", "main", "zoom"),
                &settings
            )
            .is_empty()
        );
        let changed = selection_notices(
            "Remote — Bluetooth",
            ("Terminal", "main", "zoom"),
            ("Firefox", "main", "scroll"),
            &settings,
        );
        assert_eq!(changed.len(), 2);
        assert_eq!(changed[0].title, "Afsun — Remote — Bluetooth");
        assert!(
            changed
                .iter()
                .any(|notice| notice.body == "Profile: Firefox")
        );
        assert!(
            changed
                .iter()
                .any(|notice| notice.body == "Dial mode: scroll")
        );
    }

    #[test]
    fn notification_preferences_are_optional_backward_compatible_and_validated() {
        let legacy = afsun::config::Config::parse(afsun::config::DEFAULT).unwrap();
        assert!(!legacy.notifications.enabled);
        let mut next = legacy;
        next.notifications.enabled = true;
        next.notifications.duration_ms = 2500;
        let text = toml::to_string(&next).unwrap();
        let restored = afsun::config::Config::parse(&text).unwrap();
        assert_eq!(restored.notifications, next.notifications);
        let mut bad = restored;
        bad.notifications.duration_ms = 20_000;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn notification_queue_does_not_wait_for_backend() {
        struct Slow;
        impl Backend for Slow {
            fn notify(&mut self, _: &Notice, _: u32) -> Result<u32, String> {
                std::thread::sleep(Duration::from_millis(300));
                Ok(1)
            }
        }
        let settings = Notifications {
            enabled: true,
            ..Notifications::default()
        };
        let notifier = Notifier::with_backend(settings, Box::new(Slow));
        let start = std::time::Instant::now();
        for n in 0..50 {
            notifier.event(&format!("device:{n}"), "Afsun", "Profile: Firefox", true);
        }
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn dropping_notifier_does_not_join_a_slow_dbus_worker() {
        struct Slow;
        impl Backend for Slow {
            fn notify(&mut self, _: &Notice, _: u32) -> Result<u32, String> {
                std::thread::sleep(Duration::from_millis(300));
                Ok(1)
            }
        }
        let settings = Notifications {
            enabled: true,
            ..Notifications::default()
        };
        let notifier = Notifier::with_backend(settings, Box::new(Slow));
        notifier.event("profile", "Afsun", "Firefox", true);
        std::thread::sleep(Duration::from_millis(20));
        let start = std::time::Instant::now();
        drop(notifier);
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn unavailable_backend_is_retried_on_later_state_change() {
        struct Recovers(Arc<Mutex<usize>>);
        impl Backend for Recovers {
            fn notify(&mut self, _: &Notice, _: u32) -> Result<u32, String> {
                let mut count = self.0.lock().unwrap();
                *count += 1;
                if *count == 1 {
                    Err("service unavailable".into())
                } else {
                    Ok(7)
                }
            }
        }
        let attempts = Arc::new(Mutex::new(0));
        let settings = Notifications {
            enabled: true,
            ..Notifications::default()
        };
        let notifier = Notifier::with_backend(settings, Box::new(Recovers(attempts.clone())));
        notifier.event("remote:dial", "Afsun — Remote", "Dial mode: zoom", true);
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while *attempts.lock().unwrap() < 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        notifier.event("remote:dial", "Afsun — Remote", "Dial mode: scroll", true);
        while *attempts.lock().unwrap() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*attempts.lock().unwrap(), 2);
    }
}
