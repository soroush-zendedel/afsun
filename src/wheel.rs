use crate::daemon;
use afsun::{Result, engine::Filter};
use evdev::{
    EventType, InputEvent, KeyCode, RelativeAxisCode as R, raw_stream::RawDevice,
    uinput::VirtualDevice,
};
use std::{
    fs,
    os::fd::AsRawFd,
    time::{Duration, SystemTime},
};

pub(crate) fn open(model: &str) -> Result<RawDevice> {
    let (vendor, product) = match model {
        "hp" => ("03f0", "094a"),
        "mosart" => ("062a", "4101"),
        _ => return Err("select hp or mosart".into()),
    };
    let mut candidates = vec![];
    for entry in fs::read_dir("/sys/class/input")? {
        let entry = entry?;
        if !entry.file_name().as_encoded_bytes().starts_with(b"event") {
            continue;
        }
        let dir = entry.path().join("device");
        let read = |name: &str| {
            fs::read_to_string(dir.join(name))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        if read("id/vendor") != vendor
            || read("id/product") != product
            || read("id/bustype") != "0003"
        {
            continue;
        }
        let rel = read("capabilities/rel");
        if u64::from_str_radix(rel.split_whitespace().last().unwrap_or("0"), 16)? & 0x103 != 0x103 {
            continue;
        }
        candidates.push(entry.file_name());
    }
    if candidates.len() != 1 {
        return Err("need exactly one matching USB mouse".into());
    }
    let file = fs::File::open(std::path::Path::new("/dev/input").join(&candidates[0]))?;
    let d = RawDevice::from_fd(file.into())?;
    let id = d.input_id();
    let keys = d.supported_keys().ok_or("missing mouse buttons")?;
    if id.bus_type().0 != 3
        || id.vendor() != u16::from_str_radix(vendor, 16)?
        || id.product() != u16::from_str_radix(product, 16)?
        || !keys.contains(KeyCode::BTN_LEFT)
        || keys.iter().any(|k| !(272..=279).contains(&k.0))
        || !d
            .supported_relative_axes()
            .is_some_and(|r| r.contains(R::REL_WHEEL))
    {
        return Err("unexpected mouse or keyboard capabilities".into());
    }
    Ok(d)
}

#[derive(Default)]
pub(crate) struct WheelFilters([Filter; 2]);
impl WheelFilters {
    pub fn accept(&mut self, code: u16, value: i32, us: u64, window: u32) -> bool {
        !matches!(code, 8 | 11) || self.0[usize::from(code == 11)].accept(us, value > 0, window)
    }
}

pub fn run(model: &str, ms: u32) -> Result<()> {
    let mut d = open(model)?;
    let mut out = VirtualDevice::builder()?
        .name("Afsun wheel")
        .with_keys(d.supported_keys().unwrap())?
        .with_relative_axes(d.supported_relative_axes().unwrap())?
        .build()?;
    daemon::signals();
    std::thread::sleep(Duration::from_millis(500));
    d.grab()?;
    let start = SystemTime::now();
    if d.get_key_state()?.iter().next().is_some() {
        return Err("release mouse buttons before startup".into());
    }
    let mut filters = WheelFilters::default();
    let mut frame: Vec<InputEvent> = vec![];
    eprintln!("Filtering {model} wheel at {ms} ms. Ctrl-C stops.");
    while !daemon::stopping() {
        let mut p = libc::pollfd {
            fd: d.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: d owns the descriptor and p lives throughout poll.
        let r = unsafe { libc::poll(&mut p, 1, 200) };
        if r == 0 {
            continue;
        }
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e.into());
        }
        if p.revents != libc::POLLIN {
            return Err("mouse disconnected".into());
        }
        for ev in d.fetch_events()? {
            if ev.timestamp() < start {
                continue;
            }
            match ev.event_type() {
                EventType::SYNCHRONIZATION if ev.code() == 3 => {
                    return Err("mouse events lost".into());
                }
                EventType::SYNCHRONIZATION if ev.code() == 0 => {
                    if !frame.is_empty() {
                        out.emit(&frame)?;
                        frame.clear()
                    }
                }
                EventType::RELATIVE => {
                    let code = ev.code();
                    if !filters.accept(
                        code,
                        ev.value(),
                        ev.timestamp().duration_since(start)?.as_micros() as u64,
                        ms,
                    ) {
                        continue;
                    }
                    frame.push(ev)
                }
                EventType::KEY => frame.push(ev),
                _ => (),
            }
        }
    }
    Ok(())
}
