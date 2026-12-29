//! Interactive, device-scoped binding workflow. Hardware observation is
//! requested from the daemon so it never opens a competing input session.
use crate::{cli, daemon};
use afsun::Result;
use afsun::hardware::inventory::{Control, Input, Pointer};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

const CAPTURE_SECONDS: u64 = 45;

type WizardDevice = daemon::ManagedDeviceState;

/// Extract one source-side configurable control. Pointer motion is never a
/// binding candidate; high-resolution wheel data takes precedence within a
/// frame so conventional/high-resolution companion events are learned once.
pub(crate) fn capture_candidate(input: &Input) -> Option<String> {
    match input {
        Input::Press(Control::Key(code)) => Some(key_name(*code)),
        Input::Press(Control::Button(11)) => Some("DIAL_PRESS".into()),
        Input::Press(Control::Button(code @ 1..=10)) => Some(format!("K{code}")),
        Input::Press(Control::Button(code)) => Some(format!("{:?}", evdev::KeyCode(*code))),
        Input::Turn(Control::Dial, direction) if *direction != 0 => {
            Some(if *direction > 0 { "+" } else { "-" }.into())
        }
        Input::TurnAt(Control::Dial, direction, _) if *direction != 0 => {
            Some(if *direction > 0 { "+" } else { "-" }.into())
        }
        Input::PointerFrame(frame) => {
            if let Some(Pointer::Button { code, down: true }) = frame
                .iter()
                .find(|p| matches!(p, Pointer::Button { down: true, .. }))
            {
                return Some(format!("{:?}", evdev::KeyCode(*code)));
            }
            frame
                .iter()
                .filter_map(|p| match p {
                    Pointer::Wheel { code, value, .. } if *value != 0 => Some((*code, *value)),
                    _ => None,
                })
                .max_by_key(|(code, _)| u8::from(matches!(code, 11 | 12)))
                .map(|(code, value)| afsun::engine::mouse::direction(code, value).to_owned())
        }
        Input::Press(_)
        | Input::Release(_)
        | Input::Repeat(_)
        | Input::Turn(_, _)
        | Input::TurnAt(_, _, _) => None,
    }
}

pub(crate) fn pointer_motion_only(input: Input) -> Option<Input> {
    match input {
        Input::PointerFrame(frame) => {
            let motion: Vec<_> = frame
                .into_iter()
                .filter(|item| matches!(item, Pointer::Motion { .. }))
                .collect();
            Some(Input::PointerFrame(motion))
        }
        _ => None,
    }
}

pub(crate) fn route_capture_batch(inputs: Vec<Input>) -> (Option<String>, Vec<Input>) {
    let mut candidate = None;
    let mut motion = Vec::new();
    for input in inputs {
        if candidate.is_none() {
            candidate = capture_candidate(&input);
        }
        if let Some(Input::PointerFrame(frame)) = pointer_motion_only(input)
            && frame
                .iter()
                .any(|pointer| matches!(pointer, Pointer::Motion { .. }))
        {
            motion.push(Input::PointerFrame(frame));
        }
    }
    (candidate, motion)
}

fn key_name(code: u16) -> String {
    format!("{:?}", evdev::KeyCode(code))
}

pub(crate) fn friendly_control(control: &str) -> String {
    control
        .strip_prefix("KEY_")
        .map_or_else(|| control.to_owned(), |name| format!("{name} (KEY_{name})"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalKey {
    Up,
    Down,
    Enter,
    Escape,
    CtrlC,
    Backspace,
    Tab,
    Char(char),
    Other,
}

const ESCAPE_DELAY: Duration = Duration::from_millis(200);
const SEQUENCE_LIMIT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug)]
enum EscapeState {
    Ground,
    Escape(Instant),
    Sequence { started: Instant, count: u8 },
}

#[derive(Debug)]
struct EscapeDecoder(EscapeState);

impl Default for EscapeDecoder {
    fn default() -> Self {
        Self(EscapeState::Ground)
    }
}

impl EscapeDecoder {
    fn feed(&mut self, byte: u8, now: Instant) -> Option<TerminalKey> {
        match self.0 {
            EscapeState::Ground => match byte {
                0x1b => {
                    self.0 = EscapeState::Escape(now);
                    None
                }
                b'\r' | b'\n' => Some(TerminalKey::Enter),
                b'\t' => Some(TerminalKey::Tab),
                0x03 => Some(TerminalKey::CtrlC),
                0x7f | 0x08 => Some(TerminalKey::Backspace),
                0x20..=0x7e => Some(TerminalKey::Char(byte as char)),
                _ => Some(TerminalKey::Other),
            },
            EscapeState::Escape(_) => match byte {
                b'[' => {
                    self.0 = EscapeState::Sequence {
                        started: now,
                        count: 0,
                    };
                    None
                }
                b'O' => {
                    self.0 = EscapeState::Sequence {
                        started: now,
                        count: 0,
                    };
                    None
                }
                _ => {
                    self.0 = EscapeState::Ground;
                    Some(TerminalKey::Other)
                }
            },
            EscapeState::Sequence { started, count } => {
                if (0x40..=0x7e).contains(&byte) {
                    self.0 = EscapeState::Ground;
                    match byte {
                        b'A' => Some(TerminalKey::Up),
                        b'B' => Some(TerminalKey::Down),
                        _ => Some(TerminalKey::Other),
                    }
                } else if (0x20..=0x3f).contains(&byte) && count < 16 {
                    self.0 = EscapeState::Sequence {
                        started,
                        count: count + 1,
                    };
                    None
                } else {
                    self.0 = EscapeState::Ground;
                    Some(TerminalKey::Other)
                }
            }
        }
    }

    fn remaining(&self, now: Instant) -> Option<Duration> {
        match self.0 {
            EscapeState::Ground => None,
            EscapeState::Escape(started) => Some(ESCAPE_DELAY.saturating_sub(now - started)),
            EscapeState::Sequence { started, .. } => {
                Some(SEQUENCE_LIMIT.saturating_sub(now - started))
            }
        }
    }

    fn expire(&mut self, now: Instant) -> Option<TerminalKey> {
        match self.0 {
            EscapeState::Escape(started) if now - started >= ESCAPE_DELAY => {
                self.0 = EscapeState::Ground;
                Some(TerminalKey::Escape)
            }
            EscapeState::Sequence { started, .. } if now - started >= SEQUENCE_LIMIT => {
                self.0 = EscapeState::Ground;
                Some(TerminalKey::Other)
            }
            _ => None,
        }
    }
}

pub(crate) struct TerminalInput {
    fd: libc::c_int,
    decoder: EscapeDecoder,
}

impl TerminalInput {
    pub(crate) fn new(fd: libc::c_int) -> Self {
        Self {
            fd,
            decoder: EscapeDecoder::default(),
        }
    }

    pub(crate) fn next(&mut self, timeout: Duration) -> io::Result<Option<TerminalKey>> {
        let overall_started = Instant::now();
        loop {
            if daemon::stopping() {
                return Ok(Some(TerminalKey::CtrlC));
            }
            let now = Instant::now();
            if let Some(key) = self.decoder.expire(now) {
                return Ok(Some(key));
            }
            let overall_left = timeout.saturating_sub(now - overall_started);
            if overall_left.is_zero() {
                return Ok(None);
            }
            let wait = self
                .decoder
                .remaining(now)
                .map_or(overall_left, |left| left.min(overall_left));
            let millis = wait.as_millis().saturating_add(1).min(i32::MAX as u128) as i32;
            let mut ready = libc::pollfd {
                fd: self.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: ready is a valid, writable poll descriptor for the held terminal fd.
            let result = unsafe { libc::poll(&mut ready, 1, millis) };
            if result < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    if daemon::stopping() {
                        return Ok(Some(TerminalKey::CtrlC));
                    }
                    continue;
                }
                return Err(error);
            }
            if result == 0 {
                continue;
            }
            if daemon::stopping() {
                return Ok(Some(TerminalKey::CtrlC));
            }
            let mut byte = 0u8;
            // SAFETY: byte points to one writable byte and fd is kept open by stdin/PTY.
            let count = unsafe { libc::read(self.fd, (&mut byte as *mut u8).cast(), 1) };
            if count < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if count == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if let Some(key) = self.decoder.feed(byte, Instant::now()) {
                return Ok(Some(key));
            }
        }
    }
}

pub(crate) struct RawTerminal {
    fd: libc::c_int,
    original: libc::termios,
}
impl RawTerminal {
    pub(crate) fn enter() -> io::Result<Self> {
        Self::enter_fd(io::stdin().as_raw_fd())
    }

    fn enter_fd(fd: libc::c_int) -> io::Result<Self> {
        // SAFETY: termios is initialized by tcgetattr before it is read.
        let mut original = unsafe { std::mem::zeroed::<libc::termios>() };
        if unsafe { libc::tcgetattr(fd, &mut original) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = original;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd, original })
    }
}
impl Drop for RawTerminal {
    fn drop(&mut self) {
        // SAFETY: this restores the termios value saved by enter().
        unsafe { libc::tcsetattr(self.fd, libc::TCSANOW, &self.original) };
    }
}

fn selector_needs_redraw(
    last_size: (u16, u16),
    current_size: (u16, u16),
    last_selection: Option<usize>,
    selected: usize,
) -> bool {
    last_selection != Some(selected) || last_size != current_size
}

fn capture_eligible(device: &WizardDevice) -> bool {
    device.state == "connected"
}

fn choose_device(devices: &[WizardDevice]) -> io::Result<Option<usize>> {
    if devices.is_empty() {
        println!(
            "No saved devices are available. Enroll a supported device explicitly, then start the daemon."
        );
        return Ok(None);
    }
    let _terminal = RawTerminal::enter()?;
    let fd = io::stdin().as_raw_fd();
    let mut input = TerminalInput::new(fd);
    let mut selected = 0;
    let mut last_size = terminal_size(fd)?;
    let mut last_selection = None;
    loop {
        let current_size = terminal_size(fd)?;
        if selector_needs_redraw(last_size, current_size, last_selection, selected) {
            last_size = current_size;
            last_selection = Some(selected);
            print!(
                "\x1b[2J\x1b[HAFSUN · select a saved device\n\n↑/↓ move · Enter select · Esc cancel\n\n"
            );
            let visible = usize::from(last_size.0.max(1)).saturating_sub(6);
            let start = selected.saturating_sub(visible.saturating_sub(1));
            let end = (start + visible).min(devices.len());
            for (index, device) in devices.iter().enumerate().take(end).skip(start) {
                let marker = if index == selected { "›" } else { " " };
                println!(
                    "{marker} {}  · {} · {} · profile {} · {}",
                    device.name,
                    device.transport,
                    device.state,
                    device.profile,
                    device.capabilities
                );
            }
            io::stdout().flush()?;
        }
        match input.next(Duration::from_millis(250))? {
            Some(TerminalKey::CtrlC | TerminalKey::Escape) => return Ok(None),
            Some(TerminalKey::Enter) => return Ok(Some(selected)),
            Some(TerminalKey::Up) if selected > 0 => selected -= 1,
            Some(TerminalKey::Down) if selected + 1 < devices.len() => selected += 1,
            Some(_) | None => {}
        }
    }
}

fn terminal_size(fd: libc::c_int) -> io::Result<(u16, u16)> {
    let mut size = std::mem::MaybeUninit::<libc::winsize>::zeroed();
    // SAFETY: TIOCGWINSZ writes a winsize to the provided valid pointer.
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, size.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: ioctl succeeded and initialized the winsize.
    let size = unsafe { size.assume_init() };
    Ok((size.ws_row, size.ws_col))
}

pub(crate) fn line(prompt: &str) -> io::Result<Option<String>> {
    let _terminal = RawTerminal::enter()?;
    let mut input = TerminalInput::new(io::stdin().as_raw_fd());
    print!("{prompt}");
    io::stdout().flush()?;
    let mut value = String::new();
    loop {
        match input.next(Duration::from_millis(200))? {
            Some(TerminalKey::Escape | TerminalKey::CtrlC) => {
                println!();
                return Ok(None);
            }
            Some(TerminalKey::Enter) => {
                println!();
                return Ok(Some(value));
            }
            Some(TerminalKey::Backspace) => {
                if value.pop().is_some() {
                    print!("\x08 \x08");
                    io::stdout().flush()?;
                }
            }
            Some(TerminalKey::Char(character)) => {
                value.push(character);
                print!("{character}");
                io::stdout().flush()?;
            }
            Some(TerminalKey::Up | TerminalKey::Down | TerminalKey::Tab | TerminalKey::Other)
            | None => {}
        }
    }
}

fn parse_yes_no(answer: &str) -> Option<bool> {
    match answer.to_ascii_lowercase().as_str() {
        "y" | "yes" => Some(true),
        "" | "n" | "no" => Some(false),
        _ => None,
    }
}

pub(crate) fn yes_no(prompt: &str) -> io::Result<Option<bool>> {
    loop {
        let Some(answer) = line(prompt)? else {
            return Ok(None);
        };
        if let Some(result) = parse_yes_no(&answer) {
            return Ok(Some(result));
        }
        println!("Enter y or n, or press Escape to cancel.");
    }
}

fn binding_scope_prompt() -> io::Result<Option<&'static str>> {
    let default = 1;
    loop {
        println!("\nBinding scope (default {default}):");
        println!("  1. Viewed profile on this device (recommended)");
        println!("  2. All profiles on this device");
        println!("  3. Shared profile/group (affects inheriting devices)");
        let Some(value) = line("Scope: ")? else {
            return Ok(None);
        };
        match value.trim() {
            "1" => return Ok(Some("profile")),
            "2" => return Ok(Some("device")),
            "3" => return Ok(Some("shared")),
            "" => {
                return Ok(Some(match default {
                    1 => "profile",
                    2 => "device",
                    _ => "shared",
                }));
            }
            _ => println!("Choose 1, 2, or 3, or press Escape to cancel."),
        }
    }
}

fn action_prompt(control: &str, transport: &str) -> io::Result<Option<String>> {
    action_prompt_with(control, transport, line)
}

fn action_prompt_with(
    control: &str,
    transport: &str,
    mut read_line: impl FnMut(&str) -> io::Result<Option<String>>,
) -> io::Result<Option<String>> {
    let has_dial = supports_dial_actions(transport);
    loop {
        println!("\nChoose an action for {control}:");
        println!("  1. Keyboard key or shortcut (for example Ctrl+Shift+S)");
        println!("  2. Mouse button (for example Mouse.LeftClick or BTN_SIDE)");
        println!("  3. Wheel action (Mouse.ScrollUp/Down/Left/Right or a shortcut)");
        println!("  4. Internal action");
        println!("  5. Explicitly disable this control");
        println!("  6. Remove this override and inherit from the profile");
        println!("  7. Create or edit a cycle for this control");
        println!("  8. Create or edit a sequential macro");
        println!("  9. Execute a command or script");
        println!("  10. Cancel");
        let Some(choice) = read_line("Choice: ")? else {
            return Ok(None);
        };
        let action = match choice.as_str() {
            "1" => match read_line("Key or shortcut: ")? {
                Some(value) => value,
                None => return Ok(None),
            },
            "2" => match read_line("Mouse button action: ")? {
                Some(value) => value,
                None => return Ok(None),
            },
            "3" => match read_line("Wheel action or shortcut: ")? {
                Some(value) => value,
                None => return Ok(None),
            },
            "4" => {
                println!(
                    "  {}",
                    afsun::engine::internal_action_names(has_dial).join(" · ")
                );
                match read_line("Internal action: ")? {
                    Some(value) => value,
                    None => return Ok(None),
                }
            }
            "5" => "disabled".into(),
            "6" => return Ok(Some("<inherit>".into())),
            "7" => return Ok(Some("<cycle-editor>".into())),
            "8" => return Ok(Some("<macro-editor>".into())),
            "9" => match command_action_prompt(&mut read_line)? {
                Some(action) => action,
                None => continue,
            },
            "10" => return Ok(None),
            _ => {
                println!("Choose an option from 1 to 10, or press Escape to cancel.");
                continue;
            }
        };
        if action.is_empty() {
            println!("Enter an action, or press Escape to cancel.");
            continue;
        }
        if let Err(error) = validate_action_for_transport(&action, transport) {
            println!("Invalid action: {error}. Try again, or press Escape to cancel.");
            continue;
        }
        return Ok(Some(action));
    }
}

fn command_action_prompt(
    read_line: &mut impl FnMut(&str) -> io::Result<Option<String>>,
) -> io::Result<Option<String>> {
    loop {
        let definitions = match crate::activity::list() {
            Ok(definitions) => definitions,
            Err(error) => {
                println!("Command store unavailable: {error}");
                return Ok(None);
            }
        };
        println!("\nExecute a command or script:");
        for (index, definition) in definitions.iter().enumerate() {
            println!(
                "  {}. {} ({:?})",
                index + 1,
                definition.name,
                definition.kind
            );
        }
        let create_index = definitions.len() + 1;
        let inspect_index = definitions.len() + 2;
        println!("  {create_index}. Create a command");
        println!("  {inspect_index}. Inspect or test an existing command");
        println!("  0. Cancel");
        let Some(choice) = read_line("Choice: ")? else {
            return Ok(None);
        };
        let Ok(number) = choice.trim().parse::<usize>() else {
            println!("Enter a listed number.");
            continue;
        };
        if number == 0 {
            return Ok(None);
        }
        if (1..=definitions.len()).contains(&number) {
            let name = &definitions[number - 1].name;
            return Ok(Some(format!("bash:{name}")));
        }
        if number == create_index {
            let Some(name) = read_line("New command name: ")? else {
                return Ok(None);
            };
            println!(
                "Type: 1 shell command, 2 Bash script, 3 Python script, 4 executable with arguments"
            );
            let Some(kind) = read_line("Type: ")? else {
                return Ok(None);
            };
            let kind = match kind.trim() {
                "1" => crate::activity::CommandKind::Shell,
                "2" => crate::activity::CommandKind::Bash,
                "3" => crate::activity::CommandKind::Python,
                "4" => crate::activity::CommandKind::Program,
                _ => {
                    println!("Choose 1, 2, 3, or 4.");
                    continue;
                }
            };
            match crate::activity::edit(name.trim(), kind, None) {
                Ok(()) => return Ok(Some(format!("bash:{}", name.trim()))),
                Err(error) => {
                    println!("Command not saved: {error}");
                    continue;
                }
            }
        }
        if number == inspect_index {
            let Some(name) = read_line("Command name to inspect/test: ")? else {
                return Ok(None);
            };
            match crate::activity::definition(name.trim()) {
                Ok(definition) => {
                    println!(
                        "\n{} ({:?})\n{}",
                        definition.name, definition.kind, definition.body
                    );
                    let Some(test) = read_line("Run this command once as your user? [y/N]: ")?
                    else {
                        return Ok(None);
                    };
                    if matches!(test.trim(), "y" | "Y" | "yes" | "YES") {
                        match crate::activity::Commands::run_once(&definition.name) {
                            Ok(()) => println!("Command completed successfully."),
                            Err(error) => println!("Command failed: {error}"),
                        }
                    }
                }
                Err(error) => println!("Cannot inspect command: {error}"),
            }
            continue;
        }
        println!("Choose one of the listed numbers, or 0 to cancel.");
    }
}

fn validate_action_for_transport(action: &str, transport: &str) -> std::result::Result<(), String> {
    if action.starts_with("bash:") {
        let name = action.strip_prefix("bash:").unwrap_or_default();
        if !afsun::engine::command_name(name) {
            return Err("invalid named command".into());
        }
        return Ok(());
    }
    afsun::engine::action(action).map_err(|error| error.to_string())?;
    if afsun::engine::internal_action_requires_dial(action) && !supports_dial_actions(transport) {
        return Err("dial actions require a shortcut remote".into());
    }
    Ok(())
}

fn supports_dial_actions(transport: &str) -> bool {
    matches!(transport, "USB" | "Bluetooth")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RepeatChoice {
    Keep,
    Inherit,
    Disable,
    Enable(u32, u32),
}

struct BindingInspection<'a> {
    action: &'a str,
    source: &'a str,
    profile: &'a str,
    repeat_enabled: bool,
    delay: u32,
    interval: u32,
    repeat_source: &'a str,
    cycle_actions: Vec<String>,
    cycle_source: &'a str,
    cycle_fallback: &'a str,
    cycle_repeat_mode: &'a str,
    cycle_repeat_delay: u32,
    cycle_repeat_interval: u32,
    cycle_repeat_source: &'a str,
    group: &'a str,
}

fn parse_repeat_fields(reply: &str) -> BindingInspection<'_> {
    let fields = reply.split('\t').collect::<Vec<_>>();
    BindingInspection {
        action: fields.first().copied().unwrap_or("unknown"),
        source: fields.get(1).copied().unwrap_or("unknown"),
        profile: fields.get(2).copied().unwrap_or("unknown"),
        repeat_enabled: fields.get(3).copied() == Some("enabled"),
        delay: fields.get(4).and_then(|v| v.parse().ok()).unwrap_or(300),
        interval: fields.get(5).and_then(|v| v.parse().ok()).unwrap_or(100),
        repeat_source: fields.get(6).copied().unwrap_or("application default"),
        cycle_actions: fields
            .get(7)
            .copied()
            .unwrap_or("")
            .split('\u{1f}')
            .filter(|action| !action.is_empty())
            .map(str::to_owned)
            .collect(),
        cycle_source: fields.get(8).copied().unwrap_or("none"),
        cycle_fallback: fields.get(9).copied().unwrap_or("Unbound"),
        cycle_repeat_mode: fields.get(10).copied().unwrap_or("native"),
        cycle_repeat_delay: fields.get(11).and_then(|v| v.parse().ok()).unwrap_or(300),
        cycle_repeat_interval: fields.get(12).and_then(|v| v.parse().ok()).unwrap_or(100),
        cycle_repeat_source: fields.get(13).copied().unwrap_or("application default"),
        group: fields.get(14).copied().unwrap_or("unknown"),
    }
}

fn parse_timing_value(
    input: &str,
    default: u32,
    min: u32,
    max: u32,
) -> std::result::Result<u32, String> {
    let value = if input.trim().is_empty() {
        default
    } else {
        input
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("enter a whole number from {min} to {max}"))?
    };
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(format!("value must be from {min} to {max}"))
    }
}

fn timing_value(label: &str, default: u32, min: u32, max: u32) -> io::Result<Option<u32>> {
    loop {
        let Some(value) = line(&format!("{label} [{default}]: "))? else {
            return Ok(None);
        };
        match parse_timing_value(&value, default, min, max) {
            Ok(value) => return Ok(Some(value)),
            Err(message) => {
                println!("{message}.");
            }
        }
    }
}

fn repeat_prompt(
    control: &str,
    action: &str,
    inherited_action: Option<&str>,
    current: bool,
    delay: u32,
    interval: u32,
) -> io::Result<Option<RepeatChoice>> {
    if !afsun::config::repeatable_control(control) {
        println!("Repeat is not available for {control}; its current policy is preserved.");
        return Ok(Some(RepeatChoice::Keep));
    }
    let selected_action = inherited_action
        .or_else(|| (action != "inherit" && action != "disabled").then_some(action));
    let eligibility = afsun::config::validate_repeat(
        control,
        afsun::config::RepeatPolicy::enabled(delay, interval),
        selected_action,
    );
    if eligibility.is_err() && !current {
        println!(
            "Repeat is unavailable for this action; the existing disabled/inherited policy will be kept."
        );
        return Ok(Some(RepeatChoice::Keep));
    }
    loop {
        println!("\nRepeat behavior:");
        if eligibility.is_ok() {
            println!(
                "  1. Keep current setting{}",
                if current {
                    format!(" (enabled: {delay} ms delay, {interval} ms interval)")
                } else {
                    "".into()
                }
            );
            println!("  2. Inherit from profile");
            println!("  3. Disable custom repeat");
            println!("  4. Repeat while held");
        } else {
            println!("The selected action is incompatible with the current repeat setting.");
            println!("  1. Inherit from profile");
            println!("  2. Disable custom repeat");
            println!("  3. Cancel and leave configuration unchanged");
        }
        let Some(choice) = line(if eligibility.is_ok() {
            "Choice [1]: "
        } else {
            "Resolve repeat conflict: "
        })?
        else {
            return Ok(None);
        };
        let choice = if choice.trim().is_empty() && eligibility.is_ok() {
            "1"
        } else {
            choice.trim()
        };
        if eligibility.is_err() {
            match choice {
                "1" => return Ok(Some(RepeatChoice::Inherit)),
                "2" => return Ok(Some(RepeatChoice::Disable)),
                "3" => return Ok(None),
                _ => {
                    println!("Choose 1–3, or press Escape to cancel.");
                    continue;
                }
            }
        }
        match choice {
            "1" => {
                if current {
                    let policy = afsun::config::RepeatPolicy::enabled(delay, interval);
                    if let Err(error) = afsun::config::validate_repeat(
                        control,
                        policy,
                        inherited_action.or_else(|| {
                            (action != "inherit" && action != "disabled").then_some(action)
                        }),
                    ) {
                        println!(
                            "The current repeat setting conflicts with this action: {error}. Choose inherit/disable or choose a repeatable action."
                        );
                        continue;
                    }
                }
                return Ok(Some(RepeatChoice::Keep));
            }
            "2" => return Ok(Some(RepeatChoice::Inherit)),
            "3" => return Ok(Some(RepeatChoice::Disable)),
            "4" => {
                let Some(new_delay) = timing_value(
                    "Initial delay in milliseconds (before repetition begins)",
                    if current { delay } else { 300 },
                    0,
                    60_000,
                )?
                else {
                    return Ok(None);
                };
                let Some(new_interval) = timing_value(
                    "Repeat interval in milliseconds (between executions)",
                    if current { interval } else { 100 },
                    1,
                    60_000,
                )?
                else {
                    return Ok(None);
                };
                let policy = afsun::config::RepeatPolicy::enabled(new_delay, new_interval);
                match afsun::config::validate_repeat(control, policy, selected_action) {
                    Ok(()) => return Ok(Some(RepeatChoice::Enable(new_delay, new_interval))),
                    Err(error) => println!(
                        "Cannot repeat this control/action: {error}. Choose another action or disable/inherit repeat."
                    ),
                }
            }
            _ => println!("Choose 1–4, or press Escape to cancel."),
        }
    }
}

fn capture(device: &WizardDevice) -> Result<String> {
    let _terminal = RawTerminal::enter()?;
    let reply = daemon::client(&format!("wizard capture {}", device.id))?;
    let token = reply
        .strip_prefix("capture ")
        .ok_or_else(|| format!("unexpected capture response: {reply}"))?
        .to_owned();
    println!(
        "Capture started for {}. Only this device's configurable controls are suppressed; mouse motion is passed through. Press or rotate one control. Escape or Ctrl+C cancels; timeout is {CAPTURE_SECONDS}s.",
        device.name
    );
    let start = Instant::now();
    let mut terminal = TerminalInput::new(io::stdin().as_raw_fd());
    loop {
        if daemon::stopping() {
            let _ = daemon::client(&format!("wizard cancel {token}"));
            return Err("wizard cancelled".into());
        }
        if matches!(
            terminal.next(Duration::from_millis(100))?,
            Some(TerminalKey::Escape | TerminalKey::CtrlC)
        ) {
            let _ = daemon::client(&format!("wizard cancel {token}"));
            return Err("wizard capture cancelled".into());
        }
        let status = daemon::client(&format!("wizard poll {token}"))?;
        if let Some(control) = status.strip_prefix("detected ") {
            daemon::client(&format!("wizard done {token}"))?;
            return Ok(control.trim().to_owned());
        }
        if status == "waiting" {
            let left = Duration::from_secs(CAPTURE_SECONDS)
                .saturating_sub(start.elapsed())
                .as_secs();
            print!("\rListening… {left:02}s remaining");
            io::stdout().flush()?;
        } else {
            let _ = daemon::client(&format!("wizard cancel {token}"));
            return Err(status.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

enum CycleProposal {
    Replace(Vec<String>),
    Disable,
    Inherit,
}

enum CycleRepeatChoice {
    Keep,
    Inherit,
    Set(afsun::config::CycleRepeatPolicy),
}

fn cycle_repeat_prompt(
    control: &str,
    actions: &[String],
    current: &str,
    delay: u32,
    interval: u32,
    source: &str,
) -> io::Result<Option<CycleRepeatChoice>> {
    loop {
        println!("\nCycle activation mode: current={current} · {source}");
        println!("  1. Keep current setting");
        println!("  2. Inherit from profile");
        println!("  3. Native Repeat (existing behavior)");
        println!("  4. No Repeat (one action per press)");
        println!("  5. Cycle Repeat (advance while held)");
        let Some(choice) = line("Choice [1]: ")? else {
            return Ok(None);
        };
        match choice.trim() {
            "" | "1" => return Ok(Some(CycleRepeatChoice::Keep)),
            "2" => return Ok(Some(CycleRepeatChoice::Inherit)),
            "3" => {
                return Ok(Some(CycleRepeatChoice::Set(
                    afsun::config::CycleRepeatPolicy::default(),
                )));
            }
            "4" => {
                return Ok(Some(CycleRepeatChoice::Set(
                    afsun::config::CycleRepeatPolicy {
                        mode: afsun::config::CycleRepeatMode::None,
                        ..Default::default()
                    },
                )));
            }
            "5" => {
                if !afsun::config::repeatable_control(control) {
                    println!(
                        "Cycle Repeat is unavailable for {control}; wheels and dial turns are discrete controls."
                    );
                    continue;
                }
                let Some(new_delay) = timing_value(
                    "Initial delay in milliseconds",
                    if current == "cycle" { delay } else { 300 },
                    0,
                    60_000,
                )?
                else {
                    return Ok(None);
                };
                let Some(new_interval) = timing_value(
                    "Repeat interval in milliseconds",
                    if current == "cycle" { interval } else { 100 },
                    1,
                    60_000,
                )?
                else {
                    return Ok(None);
                };
                let policy = afsun::config::CycleRepeatPolicy::cycle(new_delay, new_interval);
                match afsun::config::validate_cycle_repeat(control, policy, actions) {
                    Ok(()) => return Ok(Some(CycleRepeatChoice::Set(policy))),
                    Err(error) => println!("Cycle Repeat is unavailable: {error}"),
                }
            }
            _ => println!("Choose 1–5, or press Escape to cancel."),
        }
    }
}

fn remove_cycle_action(
    actions: &[String],
    one_based: usize,
) -> std::result::Result<Vec<String>, &'static str> {
    let Some(index) = one_based.checked_sub(1) else {
        return Err("cycle action indexes start at 1");
    };
    if index >= actions.len() {
        return Err("cycle action index is out of range");
    }
    if actions.len() <= 2 {
        return Err("removing this action would leave fewer than two cycle actions");
    }
    let mut updated = actions.to_vec();
    updated.remove(index);
    Ok(updated)
}

fn cycle_action_input(label: &str) -> io::Result<Option<String>> {
    loop {
        let Some(value) = line(label)? else {
            return Ok(None);
        };
        if value.starts_with("bash:") {
            println!("The wizard does not accept command actions in cycles.");
            continue;
        }
        match afsun::engine::action(&value) {
            Ok(_) => return Ok(Some(value)),
            Err(error) => println!("Invalid action: {error}"),
        }
    }
}

fn cycle_editor(
    control: &str,
    current: &[String],
    current_action: &str,
    cycle_source: &str,
) -> io::Result<Option<CycleProposal>> {
    let mut actions = current.to_vec();
    let had_cycle = !current.is_empty();
    let seeded_from_binding = actions.is_empty()
        && !matches!(
            current_action,
            "Unbound" | "Native passthrough" | "disabled" | "Cycle (0 actions)"
        );
    if seeded_from_binding {
        actions.push(current_action.to_owned());
    }
    loop {
        println!("\nCycle for {control} · current source: {cycle_source}");
        if actions.is_empty() {
            println!("  No proposed actions yet.");
        } else {
            if seeded_from_binding && !had_cycle {
                println!("  Draft only: seeded from the current binding; no cycle is saved yet.");
            }
            for (index, action) in actions.iter().enumerate() {
                println!("  {}. {action}", index + 1);
            }
        }
        println!("1. Add action   2. Edit action   3. Reorder   4. Remove action");
        println!("5. Review and save cycle   6. Remove cycle (disable for this device)");
        println!("7. Remove device override (inherit profile cycle)   8. Cancel");
        let Some(choice) = line("Choice: ")? else {
            return Ok(None);
        };
        match choice.trim() {
            "1" => {
                if actions.len() == 32 {
                    println!("Cycles are limited to 32 actions.");
                    continue;
                }
                if let Some(action) = cycle_action_input("Action to add: ")? {
                    actions.push(action);
                }
            }
            "2" | "4" => {
                let Some(index) = timing_value("Action number", 1, 1, 32)? else {
                    return Ok(None);
                };
                if index as usize > actions.len() {
                    println!("No action {index}.");
                    continue;
                }
                if choice.trim() == "2" {
                    if let Some(action) =
                        cycle_action_input(&format!("Replacement for action {index}: "))?
                    {
                        actions[index as usize - 1] = action;
                    }
                } else {
                    match remove_cycle_action(&actions, index as usize) {
                        Ok(proposed) => actions = proposed,
                        Err("removing this action would leave fewer than two cycle actions")
                            if had_cycle =>
                        {
                            println!(
                                "Removing this action would leave fewer than two cycle actions."
                            );
                            println!("The cycle cannot be saved with one action.");
                            println!(
                                "1. Remove cycle (disable any inherited cycle on this device)"
                            );
                            println!("2. Remove device override (inherit the profile cycle)");
                            println!("3. Cancel this removal");
                            match line("Choice: ")?.as_deref().map(str::trim) {
                                Some("1") => return Ok(Some(CycleProposal::Disable)),
                                Some("2") => return Ok(Some(CycleProposal::Inherit)),
                                _ => println!("Action was not removed."),
                            }
                        }
                        Err(error) => println!("{error}"),
                    }
                }
            }
            "3" => {
                let Some(from) = timing_value("Move action number", 1, 1, 32)? else {
                    return Ok(None);
                };
                let Some(to) = timing_value("To position", 1, 1, 32)? else {
                    return Ok(None);
                };
                if from as usize > actions.len() || to as usize > actions.len() {
                    println!("Action position is out of range.");
                    continue;
                }
                let action = actions.remove(from as usize - 1);
                actions.insert(to as usize - 1, action);
            }
            "5" if actions.len() < 2 => {
                println!("Add at least two actions to create a cycle, or choose Remove cycle.")
            }
            "5" => match afsun::config::validate_cycle(&actions) {
                Ok(()) => return Ok(Some(CycleProposal::Replace(actions))),
                Err(error) => println!("{error}"),
            },
            "6" => return Ok(Some(CycleProposal::Disable)),
            "7" => return Ok(Some(CycleProposal::Inherit)),
            "8" => return Ok(None),
            _ => println!("Choose 1–8 or press Escape to cancel."),
        }
    }
}

enum MacroProposal {
    Replace(afsun::config::MacroDefinition),
    Remove,
    Inherit,
}

fn macro_editor(
    control: &str,
    existing: Option<afsun::config::MacroDefinition>,
) -> Result<Option<MacroProposal>> {
    use afsun::config::{MacroDefinition, MacroStep};
    let mut definition = existing.unwrap_or(MacroDefinition {
        default_interval_ms: 30,
        steps: Vec::new(),
    });
    loop {
        println!(
            "\nSequential macro for {control} · default interval {} ms",
            definition.default_interval_ms
        );
        if definition.steps.is_empty() {
            println!("  (no steps)");
        } else {
            for (index, step) in definition.steps.iter().enumerate() {
                println!(
                    "  {}. {}",
                    index + 1,
                    match step {
                        MacroStep::Action { action } => format!("Action: {action}"),
                        MacroStep::Text { text } => format!("Text: {text:?}"),
                        MacroStep::Delay { delay_ms } => format!("Delay: {delay_ms} ms"),
                    }
                );
            }
        }
        println!(
            "Commands: action ACTION | text TEXT | delay MS | edit INDEX STEP | move FROM TO | remove INDEX | interval MS | save | remove-macro | inherit | cancel"
        );
        let Some(command) = line("Macro edit: ")? else {
            return Ok(None);
        };
        let command = command.trim();
        if command == "cancel" {
            return Ok(None);
        }
        if command == "remove-macro" {
            return Ok(Some(MacroProposal::Remove));
        }
        if command == "inherit" {
            return Ok(Some(MacroProposal::Inherit));
        }
        if command == "save" {
            match afsun::config::validate_macro(control, &definition) {
                Ok(()) => return Ok(Some(MacroProposal::Replace(definition))),
                Err(error) => {
                    println!("Macro is not ready to save: {error}");
                    continue;
                }
            }
        }
        let mut words = command.splitn(3, ' ');
        let operation = words.next().unwrap_or("");
        let first = words.next().unwrap_or("");
        let rest = words.next().unwrap_or("");
        let result = match operation {
            "action" if !first.is_empty() && !rest.is_empty() => {
                let action = format!("{first} {rest}");
                match afsun::engine::action(&action) {
                    Ok(afsun::engine::Action::Keys(_) | afsun::engine::Action::Scroll(..)) => {
                        definition.steps.push(MacroStep::Action { action });
                        Ok(())
                    }
                    Ok(_) => Err(
                        "macros accept key, shortcut, mouse-button, and wheel actions only".into(),
                    ),
                    Err(error) => Err(error.to_string()),
                }
            }
            "action" if !first.is_empty() => match afsun::engine::action(first) {
                Ok(afsun::engine::Action::Keys(_) | afsun::engine::Action::Scroll(..)) => {
                    definition.steps.push(MacroStep::Action {
                        action: first.into(),
                    });
                    Ok(())
                }
                Ok(_) => {
                    Err("macros accept key, shortcut, mouse-button, and wheel actions only".into())
                }
                Err(error) => Err(error.to_string()),
            },
            "text" if !first.is_empty() => {
                let text = if rest.is_empty() {
                    first.to_owned()
                } else {
                    format!("{first} {rest}")
                };
                match afsun::config::macro_text_actions(&text) {
                    Ok(_) => {
                        definition.steps.push(MacroStep::Text { text });
                        Ok(())
                    }
                    Err(error) => Err(error.to_string()),
                }
            }
            "delay" => first
                .parse::<u32>()
                .map(|delay_ms| definition.steps.push(MacroStep::Delay { delay_ms }))
                .map(|_| ())
                .map_err(|_| "enter a numeric delay in milliseconds".to_owned()),
            "interval" => first
                .parse::<u32>()
                .map(|interval| definition.default_interval_ms = interval)
                .map(|_| ())
                .map_err(|_| "enter a numeric interval in milliseconds".to_owned()),
            "remove" => match first.parse::<usize>() {
                Ok(index) if (1..=definition.steps.len()).contains(&index) => {
                    definition.steps.remove(index - 1);
                    Ok(())
                }
                _ => Err("step number is outside the current sequence".into()),
            },
            "move" => match (first.parse::<usize>(), rest.parse::<usize>()) {
                (Ok(from), Ok(to))
                    if (1..=definition.steps.len()).contains(&from)
                        && (1..=definition.steps.len()).contains(&to) =>
                {
                    let step = definition.steps.remove(from - 1);
                    definition.steps.insert(to - 1, step);
                    Ok(())
                }
                _ => Err("move requires two existing positive step numbers".into()),
            },
            "edit" => match first.parse::<usize>() {
                Ok(index) if (1..=definition.steps.len()).contains(&index) => {
                    match parse_macro_editor_step(rest) {
                        Ok(step) => {
                            let old = std::mem::replace(&mut definition.steps[index - 1], step);
                            if let Err(error) = afsun::config::validate_macro(control, &definition)
                            {
                                definition.steps[index - 1] = old;
                                Err(error.to_string())
                            } else {
                                Ok(())
                            }
                        }
                        Err(error) => Err(error),
                    }
                }
                _ => Err("edit requires a valid step number and replacement step".into()),
            },
            _ => Err("unknown macro edit command".into()),
        };
        if let Err(error) = result {
            println!("Macro edit rejected: {error}");
        } else if let Err(error) = afsun::config::validate_macro(control, &definition) {
            // Let users build an empty or temporarily incomplete sequence;
            // enforce the complete constraints at save time.
            if definition.steps.len() > afsun::config::MACRO_MAX_STEPS {
                println!("Macro edit rejected: {error}");
            }
        }
    }
}

fn parse_macro_editor_step(value: &str) -> std::result::Result<afsun::config::MacroStep, String> {
    use afsun::config::MacroStep;
    if let Some(action) = value.strip_prefix("action ") {
        match afsun::engine::action(action).map_err(|error| error.to_string())? {
            afsun::engine::Action::Keys(_) | afsun::engine::Action::Scroll(..) => {
                Ok(MacroStep::Action {
                    action: action.into(),
                })
            }
            _ => Err("macros accept key, shortcut, mouse-button, and wheel actions only".into()),
        }
    } else if let Some(text) = value.strip_prefix("text ") {
        afsun::config::macro_text_actions(text).map_err(|error| error.to_string())?;
        Ok(MacroStep::Text { text: text.into() })
    } else if let Some(delay) = value.strip_prefix("delay ") {
        Ok(MacroStep::Delay {
            delay_ms: delay
                .parse()
                .map_err(|_| "enter a numeric delay in milliseconds")?,
        })
    } else {
        Err("replacement step must be action ACTION, text TEXT, or delay MS".into())
    }
}

fn configure_one(device: &WizardDevice, requested_profile: Option<&str>) -> Result<bool> {
    if device.state != "connected" {
        println!(
            "{} is {} and cannot be captured. It will not be enabled automatically.",
            device.name, device.state
        );
        return Ok(false);
    }
    let control = capture(device)?;
    let display_control = friendly_control(&control);
    println!("\nDetected physical control: {display_control}");
    let requested_profile = requested_profile.unwrap_or(&device.profile);
    let reply = daemon::client(&format!(
        "wizard binding {} {control} {requested_profile}",
        device.id
    ))?;
    let BindingInspection {
        action: current,
        source,
        profile: viewed_profile,
        repeat_enabled,
        delay,
        interval,
        repeat_source,
        cycle_actions,
        cycle_source,
        cycle_fallback,
        cycle_repeat_mode,
        cycle_repeat_delay,
        cycle_repeat_interval,
        cycle_repeat_source,
        group,
    } = parse_repeat_fields(&reply);
    if viewed_profile != requested_profile {
        return Err("daemon returned settings for a different viewed profile".into());
    }
    let profile = viewed_profile;
    println!(
        "Current effective binding: {current}\nEffective binding source: {source}\nBinding profile: {profile}\nActive profile: {}\nCurrent group: {group}\nRepeat: {}\nInitial delay: {delay} ms\nInterval: {interval} ms\nRepeat source: {repeat_source}\nCycle repeat: {cycle_repeat_mode} · {cycle_repeat_delay} ms delay · {cycle_repeat_interval} ms interval · {cycle_repeat_source}",
        device.profile,
        if repeat_enabled {
            "Enabled"
        } else {
            "Disabled"
        }
    );
    if let Some(saved) = afsun::config::Config::load(&cli::path()?)?
        .devices
        .iter()
        .flatten()
        .find(|saved| saved.id == device.id)
    {
        if let Some(global) = saved.bindings.get(&control) {
            println!("Existing global device override: {global}");
        }
        if let Some(profile_binding) = saved
            .profile_overrides
            .get(profile)
            .and_then(|override_| override_.bindings.get(&control))
        {
            println!("Existing device-profile override ({profile}): {profile_binding}");
        }
    }
    let Some(action) = action_prompt(&display_control, &device.transport)? else {
        println!("Cancelled; configuration unchanged.");
        return Ok(false);
    };
    let Some(scope) = binding_scope_prompt()? else {
        println!("Cancelled; configuration unchanged.");
        return Ok(false);
    };
    if action == "<macro-editor>" {
        let cfg = afsun::config::Config::load(&cli::path()?)?;
        let saved = cfg
            .devices
            .iter()
            .flatten()
            .find(|saved| saved.id == device.id)
            .ok_or("selected device is no longer enrolled")?;
        let effective = saved.configuration(&cfg);
        let viewed = effective
            .profiles
            .iter()
            .find(|candidate| candidate.name == profile)
            .ok_or("viewed profile is unavailable")?;
        let effective_group = viewed
            .groups
            .iter()
            .find(|candidate| candidate.name == viewed.group)
            .ok_or("viewed profile group is unavailable")?;
        let existing_macro = effective_group.macros.get(&control).cloned();
        let Some(proposal) = macro_editor(&control, existing_macro.clone())? else {
            println!("Cancelled; configuration unchanged.");
            return Ok(false);
        };
        if repeat_enabled {
            let Some(replace_repeat) = yes_no(
                "This control has Hold-to-Repeat enabled. A macro cannot use it; remove that policy as part of this atomic save? [y/N]: ",
            )?
            else {
                println!("Cancelled; configuration unchanged.");
                return Ok(false);
            };
            if !replace_repeat {
                println!("Cancelled; configuration unchanged.");
                return Ok(false);
            }
        }
        let replaces_same_scope_cycle = !cycle_actions.is_empty()
            && match scope {
                "profile" => cycle_source == "device profile override",
                "device" => cycle_source == "global device override",
                _ => cycle_source == "inherited from profile",
            };
        if replaces_same_scope_cycle {
            let Some(replace_cycle) = yes_no(
                "A cycle exists at this destination scope. Replace it with the macro in the same atomic save? [y/N]: ",
            )?
            else {
                println!("Cancelled; configuration unchanged.");
                return Ok(false);
            };
            if !replace_cycle {
                println!("Cancelled; configuration unchanged.");
                return Ok(false);
            }
        }
        let (summary, operation, definition) = match proposal {
            MacroProposal::Replace(definition) => (
                afsun::devices::macro_description(&definition),
                "replace",
                Some(definition),
            ),
            MacroProposal::Remove => (
                "Remove the macro at the selected scope; the next lower-scope binding or native behavior becomes effective.".into(),
                "remove",
                None,
            ),
            MacroProposal::Inherit => (
                "Remove only the macro override at the selected scope and restore lower-scope inheritance.".into(),
                "inherit",
                None,
            ),
        };
        let mut args = match scope {
            "profile" => vec![
                "profile-macro".to_owned(),
                device.id.clone(),
                profile.to_owned(),
                control.clone(),
            ],
            "device" => vec!["macro".into(), device.id.clone(), control.clone()],
            _ => vec![
                "shared-macro".into(),
                profile.to_owned(),
                viewed.group.clone(),
                control.clone(),
            ],
        };
        args.push(operation.into());
        if let Some(definition) = &definition {
            args.push(definition.default_interval_ms.to_string());
            args.extend(definition.steps.iter().map(afsun::devices::macro_cli_step));
        }
        let scope_text = match scope {
            "profile" => format!("This device / {profile}"),
            "device" => "This device / all profiles".into(),
            _ => format!("Shared profile / {profile} · group {}", viewed.group),
        };
        println!(
            "\nDevice: {}\nActive profile: {}\nViewed profile: {profile}\nCurrent effective binding: {current}\nExisting macro: {}\nProposed macro: {summary}\nDestination scope: {scope_text}",
            device.name,
            device.profile,
            existing_macro
                .as_ref()
                .map(afsun::devices::macro_description)
                .unwrap_or_else(
                    || "none; ordinary binding or native passthrough is effective".into()
                )
        );
        let Some(confirmed) = yes_no("Save this macro change? [y/N]: ")? else {
            println!("Cancelled; configuration unchanged.");
            return Ok(false);
        };
        if !confirmed {
            println!("Cancelled; configuration unchanged.");
            return Ok(false);
        }
        let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
        println!("{}", daemon::device_command(&cli::path()?, &refs)?);
        return Ok(true);
    }
    if action == "<cycle-editor>" {
        if repeat_enabled || repeat_source != "application default" {
            return Err("cycle controls cannot have a repeat policy entry. Remove or inherit the Hold-to-Repeat setting first, then reopen the wizard.".into());
        }
        let Some(proposal) = cycle_editor(&control, &cycle_actions, cycle_fallback, cycle_source)?
        else {
            println!("Cancelled; configuration unchanged.");
            return Ok(false);
        };
        let (summary, args) = match proposal {
            CycleProposal::Replace(actions) => {
                let Some(repeat_choice) = cycle_repeat_prompt(
                    &control,
                    &actions,
                    cycle_repeat_mode,
                    cycle_repeat_delay,
                    cycle_repeat_interval,
                    cycle_repeat_source,
                )?
                else {
                    println!("Cancelled; configuration unchanged.");
                    return Ok(false);
                };
                let repeat_summary = match &repeat_choice {
                    CycleRepeatChoice::Keep => format!("{cycle_repeat_mode} · keep current"),
                    CycleRepeatChoice::Inherit => "inherited from profile".into(),
                    CycleRepeatChoice::Set(policy) => match policy.mode {
                        afsun::config::CycleRepeatMode::Native => "Native Repeat".into(),
                        afsun::config::CycleRepeatMode::None => "No Repeat".into(),
                        afsun::config::CycleRepeatMode::Cycle => format!(
                            "Cycle Repeat · {} ms delay · {} ms interval",
                            policy.repeat_delay_ms, policy.repeat_interval_ms
                        ),
                    },
                };
                let mut args = match scope {
                    "profile" => vec![
                        "profile-cycle-config".to_owned(),
                        device.id.clone(),
                        profile.into(),
                        control.clone(),
                    ],
                    "shared" => vec![
                        "shared-cycle-config".into(),
                        profile.into(),
                        group.into(),
                        control.clone(),
                    ],
                    _ => vec![
                        "cycle-config".to_owned(),
                        device.id.clone(),
                        control.clone(),
                    ],
                };
                match repeat_choice {
                    CycleRepeatChoice::Keep => args.push("keep".into()),
                    CycleRepeatChoice::Inherit => args.push("inherit".into()),
                    CycleRepeatChoice::Set(policy) => match policy.mode {
                        afsun::config::CycleRepeatMode::Native => args.push("native".into()),
                        afsun::config::CycleRepeatMode::None => args.push("none".into()),
                        afsun::config::CycleRepeatMode::Cycle => {
                            args.push("cycle".into());
                            args.push(policy.repeat_delay_ms.to_string());
                            args.push(policy.repeat_interval_ms.to_string());
                        }
                    },
                }
                args.push("replace".into());
                args.extend(actions.iter().cloned());
                (
                    format!(
                        "Cycle actions:\n{}\nCycle repeat: {repeat_summary}",
                        actions
                            .iter()
                            .enumerate()
                            .map(|(i, a)| format!("{}. {a}", i + 1))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ),
                    args,
                )
            }
            CycleProposal::Disable => (
                format!(
                    "Remove cycle. Effective fallback: {cycle_fallback} (ordinary binding or native passthrough)."
                ),
                match scope {
                    "profile" => vec![
                        "profile-cycle".into(),
                        device.id.clone(),
                        profile.into(),
                        control.clone(),
                        "disable".into(),
                    ],
                    "shared" => vec![
                        "cycle".into(),
                        profile.into(),
                        group.into(),
                        control.clone(),
                        "clear".into(),
                    ],
                    _ => vec![
                        "cycle".into(),
                        device.id.clone(),
                        control.clone(),
                        "disable".into(),
                    ],
                },
            ),
            CycleProposal::Inherit => (
                format!(
                    "Remove device cycle override and inherit the profile cycle. If the profile has no cycle, {cycle_fallback} becomes effective."
                ),
                match scope {
                    "profile" => vec![
                        "profile-cycle".into(),
                        device.id.clone(),
                        profile.into(),
                        control.clone(),
                        "inherit".into(),
                    ],
                    "shared" => vec![
                        "cycle".into(),
                        profile.into(),
                        group.into(),
                        control.clone(),
                        "clear".into(),
                    ],
                    _ => vec![
                        "cycle".into(),
                        device.id.clone(),
                        control.clone(),
                        "inherit".into(),
                    ],
                },
            ),
        };
        println!(
            "\nDevice: {}\nActive profile: {}\nViewed profile: {profile}\nPhysical control: {display_control}\nCurrent: {current}\n{summary}\nScope: {}",
            device.name,
            device.profile,
            match scope {
                "profile" => format!("This device / {profile}"),
                "device" => "This device / all profiles".into(),
                _ => format!("Shared profile / {profile} · group {group}"),
            }
        );
        let Some(confirmed) = yes_no("Apply this cycle change? [y/N]: ")? else {
            println!("Cancelled; configuration unchanged.");
            return Ok(false);
        };
        if !confirmed {
            println!("Cancelled; configuration unchanged.");
            return Ok(false);
        }
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        println!("{}", daemon::device_command(&cli::path()?, &args)?);
        return Ok(true);
    }
    let binding_action = if action == "<inherit>" {
        "inherit"
    } else {
        action.as_str()
    };
    let inherited_action =
        if action == "<inherit>" && current != "Native passthrough" && current != "Unbound" {
            Some(current)
        } else {
            None
        };
    let Some(repeat) = repeat_prompt(
        &control,
        binding_action,
        inherited_action,
        repeat_enabled,
        delay,
        interval,
    )?
    else {
        println!("Cancelled; configuration unchanged.");
        return Ok(false);
    };
    let proposed = if action == "<inherit>" {
        "inherited profile behavior"
    } else {
        &action
    };
    let (repeat_text, repeat_args) = match repeat {
        RepeatChoice::Keep => (
            if repeat_enabled {
                format!("Enabled · {delay} ms delay · {interval} ms interval · {repeat_source}")
            } else {
                format!("Disabled · {repeat_source}")
            },
            vec!["keep".to_owned()],
        ),
        RepeatChoice::Inherit => (
            "Restore lower-scope repeat policy".into(),
            vec!["inherit".to_owned()],
        ),
        RepeatChoice::Disable => (
            "Disabled at selected scope".into(),
            vec!["disable".to_owned()],
        ),
        RepeatChoice::Enable(delay, interval) => (
            format!("Enabled · {delay} ms delay · {interval} ms interval · selected scope"),
            vec!["enable".to_owned(), delay.to_string(), interval.to_string()],
        ),
    };
    let scope_text = match scope {
        "profile" => format!("This device · profile {profile}"),
        "device" => "This device · all profiles".into(),
        _ => format!("Shared profile {profile} · group {group} (all inheriting devices)"),
    };
    let shared_affected = if scope == "shared" {
        let cfg = afsun::config::Config::load(&cli::path()?)?;
        let affected = cfg
            .devices
            .iter()
            .flatten()
            .filter(|saved| {
                let assigned = saved.profile_order.is_empty()
                    || saved.profile_order.iter().any(|name| name == profile);
                let definition = cfg
                    .profiles
                    .iter()
                    .find(|candidate| candidate.name == profile);
                let device_group = saved
                    .profile_overrides
                    .get(profile)
                    .and_then(|override_| override_.group.as_deref())
                    .or(saved.group.as_deref())
                    .or_else(|| definition.map(|definition| definition.group.as_str()));
                assigned && device_group == Some(group)
            })
            .map(|saved| saved.name.clone())
            .collect::<Vec<_>>();
        println!(
            "Shared profile change may affect these enrolled devices: {}",
            if affected.is_empty() {
                "none currently enrolled".into()
            } else {
                affected.join(", ")
            }
        );
        affected
    } else {
        Vec::new()
    };
    let shadowed_navigation = if scope == "profile" {
        afsun::config::Config::load(&cli::path()?)?
            .devices
            .as_ref()
            .and_then(|devices| devices.iter().find(|saved| saved.id == device.id))
            .and_then(|saved| saved.bindings.get(&control))
            .filter(|action| matches!(action.as_str(), "profile.next" | "profile.previous"))
            .cloned()
    } else {
        None
    };
    if let Some(navigation) = &shadowed_navigation {
        println!(
            "Warning: this profile-specific binding will shadow the global {navigation} action for {display_control} while profile {profile} is active."
        );
    }
    println!(
        "\nDevice: {}\nActive profile: {}\nViewed profile: {profile}\nCurrent group: {group}\nPhysical control: {display_control}\nCurrent action: {current}\nNew action: {proposed}\nRepeat: {repeat_text}\nScope: {scope_text}",
        device.name, device.profile
    );
    let prompt = if !shared_affected.is_empty() {
        "Apply this shared change to all listed inheriting devices? [y/N]: "
    } else if shadowed_navigation.is_some() {
        "Apply and shadow the global profile-navigation binding? [y/N]: "
    } else {
        "Apply this change? [y/N]: "
    };
    let Some(confirmed) = yes_no(prompt)? else {
        println!("Cancelled; configuration unchanged.");
        return Ok(false);
    };
    if !confirmed {
        println!("Cancelled; configuration unchanged.");
        return Ok(false);
    }
    let mut args = match scope {
        "profile" => vec![
            "profile-bind".to_owned(),
            device.id.clone(),
            profile.into(),
            control.clone(),
            binding_action.to_owned(),
            "repeat".to_owned(),
        ],
        "device" => vec![
            "bind".to_owned(),
            device.id.clone(),
            control.clone(),
            binding_action.to_owned(),
            "repeat".to_owned(),
        ],
        _ => vec![
            "shared-bind".to_owned(),
            profile.into(),
            group.into(),
            control.clone(),
            binding_action.to_owned(),
            "repeat".to_owned(),
        ],
    };
    args.extend(repeat_args);
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let saved = daemon::device_command(&cli::path()?, &args)?;
    println!("{saved}");
    Ok(true)
}

pub fn run(args: &[&str]) -> Result<()> {
    match args {
        [] => run_for_device(None),
        ["--device", id] => run_for_device(Some(id)),
        _ => Err("usage: afsun wizard [--device DEVICE_ID]".into()),
    }
}

pub(crate) fn run_for_device(selected_id: Option<&str>) -> Result<()> {
    run_for_device_profile(selected_id, None)
}

pub(crate) fn run_for_device_profile(
    selected_id: Option<&str>,
    viewed_profile: Option<&str>,
) -> Result<()> {
    daemon::signals();
    loop {
        let devices = daemon::managed_device_states()?;
        let index = if let Some(id) = selected_id {
            Some(
                devices
                    .iter()
                    .position(|device| device.id == id)
                    .ok_or("selected device is not saved or available in the daemon")?,
            )
        } else {
            choose_device(&devices)?
        };
        let Some(index) = index else {
            println!("Wizard cancelled.");
            return Ok(());
        };
        let device = &devices[index];
        if !capture_eligible(device) {
            let message = format!(
                "{} is not active and verified ({}) · no capture started.",
                device.name, device.state
            );
            if selected_id.is_some() {
                return Err(message.into());
            }
            println!("{message} Returning to device selection.");
            continue;
        }
        if let Some(profile) = viewed_profile {
            let cfg = afsun::config::Config::load(&cli::path()?)?;
            let saved = cfg
                .devices
                .iter()
                .flatten()
                .find(|saved| saved.id == device.id)
                .ok_or("selected device is not enrolled")?;
            let assigned = saved.profile_order.is_empty()
                || saved.profile_order.iter().any(|name| name == profile);
            if !assigned
                || !cfg
                    .profiles
                    .iter()
                    .any(|definition| definition.name == profile)
            {
                return Err(format!(
                    "profile {profile} is not assigned to {}; no capture started",
                    device.name
                )
                .into());
            }
        }
        loop {
            match configure_one(device, viewed_profile) {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(error) => return Err(error),
            }
            let Some(again) = yes_no("Configure another control on this device? [y/N]: ")? else {
                break;
            };
            if !again {
                break;
            }
        }
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_editor_parses_supported_steps_and_rejects_internal_actions() {
        assert_eq!(
            parse_macro_editor_step("action Ctrl+Shift+S").unwrap(),
            afsun::config::MacroStep::Action {
                action: "Ctrl+Shift+S".into()
            }
        );
        assert_eq!(
            parse_macro_editor_step("text clear old").unwrap(),
            afsun::config::MacroStep::Text {
                text: "clear old".into()
            }
        );
        assert_eq!(
            parse_macro_editor_step("delay 100").unwrap(),
            afsun::config::MacroStep::Delay { delay_ms: 100 }
        );
        assert!(parse_macro_editor_step("action profile.next").is_err());
        assert!(parse_macro_editor_step("text snowman ☃").is_err());
    }

    #[test]
    fn terminal_decoder_handles_arrows_escape_enter_and_cancel_keys() {
        let started = Instant::now();
        let mut decoder = EscapeDecoder::default();
        assert_eq!(decoder.feed(0x1b, started), None);
        assert_eq!(
            decoder.feed(b'[', started + Duration::from_millis(20)),
            None
        );
        assert_eq!(
            decoder.feed(b'A', started + Duration::from_millis(80)),
            Some(TerminalKey::Up)
        );

        assert_eq!(decoder.feed(0x1b, started), None);
        assert_eq!(decoder.feed(b'O', started + Duration::from_millis(1)), None);
        assert_eq!(
            decoder.feed(b'B', started + Duration::from_millis(2)),
            Some(TerminalKey::Down)
        );
        assert_eq!(decoder.feed(b'\r', started), Some(TerminalKey::Enter));
        assert_eq!(decoder.feed(b'\n', started), Some(TerminalKey::Enter));
        assert_eq!(decoder.feed(b'\t', started), Some(TerminalKey::Tab));
        assert_eq!(decoder.feed(0x03, started), Some(TerminalKey::CtrlC));
        assert_eq!(decoder.feed(b'x', started), Some(TerminalKey::Char('x')));
    }

    #[test]
    fn terminal_decoder_cancels_only_standalone_escape_and_ignores_bad_sequences() {
        let started = Instant::now();
        let mut decoder = EscapeDecoder::default();
        assert_eq!(decoder.feed(0x1b, started), None);
        assert_eq!(
            decoder.expire(started + ESCAPE_DELAY - Duration::from_millis(1)),
            None
        );
        assert_eq!(
            decoder.expire(started + ESCAPE_DELAY),
            Some(TerminalKey::Escape)
        );

        assert_eq!(decoder.feed(0x1b, started), None);
        assert_eq!(decoder.feed(b'[', started + Duration::from_millis(5)), None);
        assert_eq!(
            decoder.feed(b'?', started + Duration::from_millis(10)),
            None
        );
        assert_eq!(
            decoder.feed(b'Z', started + Duration::from_millis(15)),
            Some(TerminalKey::Other)
        );

        assert_eq!(decoder.feed(0x1b, started), None);
        assert_eq!(decoder.feed(b'[', started + Duration::from_millis(5)), None);
        assert_eq!(
            decoder.expire(started + Duration::from_millis(1_005)),
            Some(TerminalKey::Other),
            "an incomplete escape sequence is not a cancellation"
        );
    }

    #[test]
    fn yes_no_prompts_reject_other_keys_instead_of_treating_them_as_cancel() {
        assert_eq!(parse_yes_no("y"), Some(true));
        assert_eq!(parse_yes_no("YES"), Some(true));
        assert_eq!(parse_yes_no("n"), Some(false));
        assert_eq!(parse_yes_no(""), Some(false));
        assert_eq!(parse_yes_no("maybe"), None);
        assert_eq!(parse_yes_no("x"), None);
    }

    #[test]
    fn repeat_inspection_and_numeric_timing_input_are_parsed_safely() {
        let inspection = parse_repeat_fields(
            "Cycle (2 actions)\tdevice override\tpersonal\tdisabled\t300\t100\tapplication default\tCtrl+Z\u{1f}Ctrl+Shift+Z\tdevice override\tNative passthrough\tcycle\t450\t125\tdevice override",
        );
        assert_eq!(
            (inspection.action, inspection.source, inspection.profile),
            ("Cycle (2 actions)", "device override", "personal")
        );
        assert!(!inspection.repeat_enabled);
        assert_eq!(
            (
                inspection.delay,
                inspection.interval,
                inspection.repeat_source
            ),
            (300, 100, "application default")
        );
        assert_eq!(inspection.cycle_actions, ["Ctrl+Z", "Ctrl+Shift+Z"]);
        assert_eq!(inspection.cycle_source, "device override");
        assert_eq!(inspection.cycle_fallback, "Native passthrough");
        assert_eq!(
            (
                inspection.cycle_repeat_mode,
                inspection.cycle_repeat_delay,
                inspection.cycle_repeat_interval,
                inspection.cycle_repeat_source
            ),
            ("cycle", 450, 125, "device override")
        );
        assert_eq!(parse_timing_value("", 300, 0, 60_000), Ok(300));
        assert_eq!(parse_timing_value("0", 300, 0, 60_000), Ok(0));
        assert_eq!(
            parse_timing_value("60001", 300, 0, 60_000),
            Err("value must be from 0 to 60000".into())
        );
        assert_eq!(
            parse_timing_value("many", 100, 1, 60_000),
            Err("enter a whole number from 1 to 60000".into())
        );
    }

    #[test]
    fn cycle_editor_requires_whole_cycle_removal_when_last_action_would_remain() {
        let actions = vec!["Ctrl+Z".to_owned(), "Ctrl+Shift+Z".to_owned()];
        assert_eq!(
            remove_cycle_action(&actions, 1),
            Err("removing this action would leave fewer than two cycle actions")
        );
        assert_eq!(
            remove_cycle_action(&actions, 3),
            Err("cycle action index is out of range")
        );
        let longer = vec!["KEY_A".into(), "KEY_B".into(), "KEY_C".into()];
        assert_eq!(remove_cycle_action(&longer, 2).unwrap(), ["KEY_A", "KEY_C"]);
    }

    #[test]
    fn fragmented_terminal_arrow_sequence_is_read_through_a_pty_and_restores_termios() {
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: openpty initializes both descriptors. Null optional arguments request defaults.
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            },
            0
        );
        let mut original = unsafe { std::mem::zeroed::<libc::termios>() };
        assert_eq!(unsafe { libc::tcgetattr(slave, &mut original) }, 0);
        let terminal = RawTerminal::enter_fd(slave).unwrap();
        let mut reader = TerminalInput::new(slave);

        let writer = std::thread::spawn(move || {
            for byte in [0x1b, b'[', b'A'] {
                // SAFETY: master is open and byte points to one readable byte.
                assert_eq!(
                    unsafe { libc::write(master, (&byte as *const u8).cast(), 1) },
                    1
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            for byte in b"\r\x1b" {
                // SAFETY: master is open and byte points to one readable byte.
                assert_eq!(
                    unsafe { libc::write(master, (byte as *const u8).cast(), 1) },
                    1
                );
            }
            std::thread::sleep(Duration::from_millis(300));
        });
        assert_eq!(
            reader.next(Duration::from_secs(1)).unwrap(),
            Some(TerminalKey::Up)
        );
        assert_eq!(
            reader.next(Duration::from_secs(1)).unwrap(),
            Some(TerminalKey::Enter)
        );
        assert_eq!(
            reader.next(Duration::from_secs(1)).unwrap(),
            Some(TerminalKey::Escape)
        );
        writer.join().unwrap();
        drop(terminal);
        let mut restored = unsafe { std::mem::zeroed::<libc::termios>() };
        assert_eq!(unsafe { libc::tcgetattr(slave, &mut restored) }, 0);
        assert_eq!(restored.c_lflag, original.c_lflag);
        // SAFETY: the test owns both PTY descriptors after the writer joins.
        unsafe { libc::close(master) };
        unsafe { libc::close(slave) };
    }

    #[test]
    fn wizard_list_fields_are_parsed_without_losing_device_identity() {
        let devices = daemon::parse_managed_device_states(
            "id-1\tHP Keyboard\tUSB\tconnected\tpersonal\tkeys\nid-2\tRemote\tBluetooth\tdisconnected\tpersonal\tK1-K10, dial\n",
        ).unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "HP Keyboard");
        assert_eq!(devices[1].state, "disconnected");
        assert_eq!(devices[1].capabilities, "K1-K10, dial");
        assert!(daemon::parse_managed_device_states("id-3\tIncomplete\tUSB").is_err());
    }

    #[test]
    fn idle_device_selector_does_not_redraw_but_navigation_and_resize_do() {
        let size = (24, 80);
        assert!(selector_needs_redraw(size, size, None, 0));
        assert!(!selector_needs_redraw(size, size, Some(0), 0));
        assert!(selector_needs_redraw(size, size, Some(0), 1));
        assert!(selector_needs_redraw(size, (30, 100), Some(0), 0));
    }

    #[test]
    fn inactive_saved_device_is_not_eligible_for_wizard_capture() {
        let mut device = daemon::ManagedDeviceState {
            id: "fixture".into(),
            name: "Fixture remote".into(),
            transport: "Bluetooth".into(),
            state: "disconnected".into(),
            profile: "personal".into(),
            capabilities: "configured controls: K1–K11 (DIAL_PRESS) and dial turns".into(),
        };
        assert!(!capture_eligible(&device));
        device.state = "connected".into();
        assert!(capture_eligible(&device));
    }

    #[test]
    fn canonical_internal_actions_validate_and_invalid_suggestions_can_be_retried() {
        assert!(validate_action_for_transport("dial.next", "Bluetooth").is_err());
        assert_eq!(
            validate_action_for_transport("dial.next_mode", "Bluetooth"),
            Ok(())
        );
        assert!(validate_action_for_transport("dial.next_mode", "USB receiver").is_err());
        assert_eq!(
            validate_action_for_transport("bash:open", "Bluetooth"),
            Ok(())
        );
        assert!(validate_action_for_transport("bash:../open", "Bluetooth").is_err());
        let advertised = afsun::engine::internal_action_names(true);
        assert!(advertised.contains(&"dial.next_mode"));
        assert!(!advertised.contains(&"dial.next"));
        for action in advertised {
            afsun::engine::action(action).expect("every advertised action parses");
        }
        let mut input = std::collections::VecDeque::from([
            "4".to_owned(),
            "dial.next".to_owned(),
            "4".to_owned(),
            "dial.next_mode".to_owned(),
        ]);
        let selected =
            action_prompt_with("DIAL_PRESS", "Bluetooth", |_| Ok(input.pop_front())).unwrap();
        assert_eq!(selected.as_deref(), Some("dial.next_mode"));
        assert!(
            input.is_empty(),
            "the invalid entry was reported and retried"
        );
    }

    #[test]
    fn detection_uses_original_control_and_ignores_repeats_releases_and_motion() {
        assert_eq!(
            capture_candidate(&Input::Press(Control::Key(30))).as_deref(),
            Some("KEY_A")
        );
        assert_eq!(capture_candidate(&Input::Repeat(Control::Key(30))), None);
        assert_eq!(capture_candidate(&Input::Release(Control::Key(30))), None);
        assert_eq!(
            capture_candidate(&Input::Press(Control::Button(5))).as_deref(),
            Some("K5")
        );
        assert_eq!(
            capture_candidate(&Input::Turn(Control::Dial, -1)).as_deref(),
            Some("-")
        );
        assert_eq!(
            capture_candidate(&Input::Turn(Control::Dial, 1)).as_deref(),
            Some("+")
        );
        assert_eq!(
            capture_candidate(&Input::Press(Control::Button(1))).as_deref(),
            Some("K1")
        );
        assert_eq!(
            capture_candidate(&Input::Press(Control::Button(10))).as_deref(),
            Some("K10")
        );
        assert_eq!(
            capture_candidate(&Input::Press(Control::Button(11))).as_deref(),
            Some("DIAL_PRESS")
        );
        assert_eq!(
            capture_candidate(&Input::PointerFrame(vec![Pointer::Motion {
                axis: 0,
                delta: 9
            }])),
            None
        );
    }

    #[test]
    fn mouse_wheel_learning_prefers_high_resolution_and_never_learns_motion() {
        let input = Input::PointerFrame(vec![
            Pointer::Wheel {
                code: 8,
                value: 1,
                us: 1,
                fine_axis: true,
            },
            Pointer::Wheel {
                code: 11,
                value: 120,
                us: 1,
                fine_axis: true,
            },
            Pointer::Motion { axis: 0, delta: 5 },
        ]);
        assert_eq!(capture_candidate(&input).as_deref(), Some("WHEEL_UP"));
        let motion = pointer_motion_only(input).unwrap();
        assert_eq!(capture_candidate(&motion), None);
        for (code, value, expected) in [
            (8, -1, "WHEEL_DOWN"),
            (6, 1, "WHEEL_RIGHT"),
            (12, -120, "WHEEL_LEFT"),
        ] {
            assert_eq!(
                capture_candidate(&Input::PointerFrame(vec![Pointer::Wheel {
                    code,
                    value,
                    us: 3,
                    fine_axis: code >= 11,
                }]))
                .as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn capture_suppresses_configurable_inputs_but_preserves_pointer_motion() {
        let (candidate, routed) = route_capture_batch(vec![
            Input::Press(Control::Key(30)),
            Input::Repeat(Control::Key(30)),
            Input::PointerFrame(vec![
                Pointer::Motion { axis: 0, delta: 17 },
                Pointer::Button {
                    code: 275,
                    down: true,
                },
                Pointer::Wheel {
                    code: 11,
                    value: 120,
                    us: 2,
                    fine_axis: true,
                },
            ]),
        ]);
        assert_eq!(candidate.as_deref(), Some("KEY_A"));
        assert_eq!(
            routed,
            vec![Input::PointerFrame(vec![Pointer::Motion {
                axis: 0,
                delta: 17
            }])]
        );
    }

    #[test]
    fn confirmed_device_override_generates_replacement_output_after_capture() {
        use afsun::{
            config::Config,
            devices::{IdentityPolicy, SavedDevice, target_binding_edit},
            engine::{Engine, Event},
        };
        let mut cfg = Config::parse(afsun::config::DEFAULT).unwrap();
        cfg.devices = Some(vec![SavedDevice {
            id: "0003-03f0-334a-s73657269616c313233".into(),
            identity_policy: IdentityPolicy::Serial,
            driver: "usb-keyboard".into(),
            remote_mode: Default::default(),
            name: "Fixture keyboard".into(),
            enabled: true,
            profile: cfg.active_profile.clone(),
            profile_order: Vec::new(),
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            disabled_cycles: Default::default(),
            cycle_repeat: Default::default(),
            reversal_ms: None,
        }]);
        let saved = target_binding_edit(
            &cfg,
            "0003-03f0-334a-s73657269616c313233",
            "KEY_A",
            Some("KEY_B"),
        )
        .unwrap();
        let device = &saved.devices.as_ref().unwrap()[0];
        let mut engine = Engine::new(device.configuration(&saved));

        let (candidate, routed) = route_capture_batch(vec![Input::Press(Control::Key(30))]);
        assert_eq!(candidate.as_deref(), Some("KEY_A"));
        assert!(
            routed.is_empty(),
            "the physical press must not execute while learning"
        );

        let (_, press) = engine.keyboard(Input::Press(Control::Key(30)), 0).unwrap();
        let (_, release) = engine
            .keyboard(Input::Release(Control::Key(30)), 1)
            .unwrap();
        assert_eq!(press, vec![Event::Key(evdev::KeyCode::KEY_B, true)]);
        assert_eq!(release, vec![Event::Key(evdev::KeyCode::KEY_B, false)]);
    }
}
