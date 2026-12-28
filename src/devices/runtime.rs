use crate::{
    config::Config,
    devices::{self, RemoteMode},
    engine::{Engine, Event},
    hardware::inventory::{Device, Driver as _, Inventory},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

// The engine already merges overlapping bindings within a device. Combine
// ownership across devices before sending edges to the shared uinput pair.
#[derive(Default)]
pub struct Owners(BTreeMap<u16, BTreeSet<String>>);
impl Owners {
    pub fn merge(&mut self, id: &str, events: Vec<Event>) -> Vec<Event> {
        events
            .into_iter()
            .filter(|event| match event {
                Event::Scroll(..) | Event::Relative(..) | Event::FrameEnd => true,
                Event::Repeat(k) => self.0.get(&k.0).is_some_and(|owners| owners.contains(id)),
                Event::Key(key, true) => {
                    let owners = self.0.entry(key.0).or_default();
                    owners.insert(id.into()) && owners.len() == 1
                }
                Event::Key(key, false) => {
                    let Some(owners) = self.0.get_mut(&key.0) else {
                        return false;
                    };
                    if owners.remove(id) && owners.is_empty() {
                        self.0.remove(&key.0);
                        true
                    } else {
                        false
                    }
                }
            })
            .collect()
    }
}

pub struct Active<R> {
    pub source: R,
    pub engine: Engine,
    baseline: Config,
    parent: PathBuf,
    driver: String,
    remote_mode: RemoteMode,
    group_override: bool,
    dial_override: bool,
    reversal_override: bool,
}

pub struct Fleet<R> {
    pub active: BTreeMap<String, Active<R>>,
    pub owners: Owners,
    pub waiting: BTreeMap<String, String>,
}

impl<R> Fleet<R> {
    pub fn new() -> Self {
        Self {
            active: BTreeMap::new(),
            owners: Owners::default(),
            waiting: BTreeMap::new(),
        }
    }

    pub fn remove(&mut self, id: &str) -> Vec<Event> {
        let Some(mut slot) = self.active.remove(id) else {
            return vec![];
        };
        self.owners.merge(id, slot.engine.release_all())
    }

    pub fn stop(&mut self) -> Vec<Event> {
        let ids: Vec<_> = self.active.keys().cloned().collect();
        ids.iter().flat_map(|id| self.remove(id)).collect()
    }

    /// Cancel engine-held outputs and timers while keeping hardware sessions
    /// alive. The daemon sends these releases before dropping sessions, since a
    /// transport worker's destructor may have to join a blocked system call.
    pub fn release_outputs(&mut self) -> Vec<Event> {
        let mut releases = Vec::new();
        for (id, slot) in &mut self.active {
            let events = slot.engine.release_all();
            releases.extend(self.owners.merge(id, events));
        }
        releases
    }

    pub fn advance_time(&mut self, now_us: u64) -> crate::Result<Vec<Event>> {
        let ids: Vec<_> = self.active.keys().cloned().collect();
        let mut events = Vec::new();
        for id in ids {
            let repeated = self
                .active
                .get_mut(&id)
                .expect("fleet id was collected from active sessions")
                .engine
                .advance_time(now_us)?;
            events.extend(self.owners.merge(&id, repeated));
        }
        Ok(events)
    }

    pub fn next_repeat_us(&self) -> Option<u64> {
        self.active
            .values()
            .filter_map(|active| active.engine.next_repeat_us())
            .min()
    }

    pub fn select(
        &mut self,
        id: &str,
        kind: &str,
        target: &str,
    ) -> std::result::Result<(String, Vec<Event>), Box<dyn std::error::Error>> {
        let slot = self
            .active
            .get_mut(id)
            .ok_or("device is disconnected or inactive")?;
        let events = slot.engine.select(kind, target)?;
        let status = slot.engine.status();
        Ok((status, self.owners.merge(id, events)))
    }
    pub fn set_dial_window(
        &mut self,
        id: &str,
        ms: u32,
    ) -> std::result::Result<String, Box<dyn std::error::Error>> {
        let slot = self
            .active
            .get_mut(id)
            .ok_or("device is disconnected or inactive")?;
        for profile in &mut slot.engine.cfg.profiles {
            profile.dial_reversal_ms = ms;
        }
        slot.engine.reset_dial_filter();
        Ok(slot.engine.status())
    }

    /// Keep a runtime profile selection aligned with the persisted per-device
    /// starting profile so subsequent configuration reloads preserve it.
    pub fn note_profile_persisted(&mut self, id: &str, profile: &str) {
        if let Some(slot) = self.active.get_mut(id) {
            slot.baseline.active_profile = profile.to_owned();
        }
    }

    // Apply each saved device configuration in place, keeping hardware sessions.
    pub fn configure(&mut self, cfg: &Config) -> Vec<Event> {
        let mut releases = vec![];
        let mut remove = vec![];
        for (id, slot) in &mut self.active {
            let Some(pref) = cfg
                .devices
                .iter()
                .flatten()
                .find(|p| p.enabled && &p.id == id)
            else {
                remove.push(id.clone());
                continue;
            };
            let mut next = pref.configuration(cfg);
            let baseline_next = next.clone();
            let group_source_changed = slot.group_override != pref.group.is_some();
            let dial_source_changed = slot.dial_override != pref.dial.is_some();
            slot.driver = pref.driver.clone();
            if slot.remote_mode != pref.remote_mode {
                remove.push(id.clone());
                continue;
            }
            slot.group_override = pref.group.is_some();
            slot.dial_override = pref.dial.is_some();
            slot.reversal_override = pref.reversal_ms.is_some();
            let old_active_profile = slot.engine.cfg.active_profile.clone();
            if slot.baseline.active_profile != next.active_profile {
                releases.extend(self.owners.merge(id, slot.engine.release_all()));
                slot.engine = Engine::new(next.clone());
                slot.baseline = next;
                continue;
            }
            if next
                .profiles
                .iter()
                .any(|profile| profile.name == old_active_profile)
                && next
                    .device_profile_order
                    .as_ref()
                    .is_none_or(|profiles| profiles.contains(&old_active_profile))
            {
                next.active_profile = old_active_profile.clone();
            } else if old_active_profile != next.active_profile {
                releases.extend(self.owners.merge(id, slot.engine.release_all()));
            }

            let old_dial = slot
                .engine
                .cfg
                .profiles
                .iter()
                .find(|p| p.name == old_active_profile)
                .map(|p| p.dial_reversal_ms);
            let old_wheel = slot.engine.cfg.wheel_reversal_ms;
            for p in &mut next.profiles {
                if let (Some(baseline), Some(runtime)) = (
                    slot.baseline.profiles.iter().find(|v| v.name == p.name),
                    slot.engine.cfg.profiles.iter().find(|v| v.name == p.name),
                ) {
                    if !group_source_changed
                        && baseline.group == p.group
                        && runtime.groups.iter().any(|g| g.name == runtime.group)
                    {
                        p.group = runtime.group.clone();
                    }
                    if !dial_source_changed
                        && baseline.mode == p.mode
                        && runtime.modes.iter().any(|m| m.name == runtime.mode)
                    {
                        p.mode = runtime.mode.clone();
                    }
                }
            }
            slot.engine.configure(next);
            let new_dial = slot
                .engine
                .cfg
                .profiles
                .iter()
                .find(|p| p.name == old_active_profile)
                .map(|p| p.dial_reversal_ms);
            if old_dial != new_dial {
                slot.engine.reset_dial_filter();
            }
            if old_wheel != slot.engine.cfg.wheel_reversal_ms {
                slot.engine.reset_wheel_filter();
            }
            slot.baseline = baseline_next;
        }
        self.waiting.retain(|id, _| {
            cfg.devices
                .iter()
                .flatten()
                .any(|d| d.enabled && &d.id == id)
        });
        releases.extend(remove.iter().flat_map(|id| self.remove(id)));
        releases
    }

    pub fn reconcile(
        &mut self,
        cfg: &Config,
        snapshot: &Inventory,
        mut open: impl FnMut(&Device) -> std::io::Result<R>,
    ) -> Vec<Event> {
        self.reconcile_selected(cfg, snapshot, |device, _| open(device))
    }

    pub fn reconcile_selected(
        &mut self,
        cfg: &Config,
        snapshot: &Inventory,
        mut open: impl FnMut(&Device, RemoteMode) -> std::io::Result<R>,
    ) -> Vec<Event> {
        let mut releases = vec![];
        self.waiting.clear();
        for pref in cfg.devices.iter().flatten().filter(|p| p.enabled) {
            let id = &pref.id;
            let device = match devices::resolve(snapshot, id) {
                Ok(device) => device,
                Err(e) => {
                    releases.extend(self.remove(id));
                    self.waiting.insert(id.clone(), e.to_string());
                    continue;
                }
            };
            if crate::hardware::driver(device).as_ref().ok().copied() != Some(pref.driver.as_str())
            {
                releases.extend(self.remove(id));
                self.waiting.insert(id.clone(), "driver mismatch".into());
                continue;
            }
            if let Some(active) = self.active.get(id) {
                if active.parent == device.parent && active.remote_mode == pref.remote_mode {
                    continue;
                }
                let parent_changed = active.parent != device.parent;
                releases.extend(self.remove(id));
                self.waiting.insert(
                    id.clone(),
                    if parent_changed {
                        "connection changed".into()
                    } else {
                        "driver mode changed; session released before reopening".into()
                    },
                );
                continue;
            }
            match open(device, pref.remote_mode) {
                Ok(source) => {
                    let baseline = pref.configuration(cfg);
                    self.active.insert(
                        id.clone(),
                        Active {
                            source,
                            engine: Engine::new(baseline.clone()),
                            baseline,
                            parent: device.parent.clone(),
                            driver: pref.driver.clone(),
                            remote_mode: pref.remote_mode,
                            group_override: pref.group.is_some(),
                            dial_override: pref.dial.is_some(),
                            reversal_override: pref.reversal_ms.is_some(),
                        },
                    );
                }
                Err(e) => {
                    self.waiting.insert(id.clone(), e.to_string());
                }
            }
        }
        releases
    }

    pub fn status(&self, filter: Option<&str>) -> String {
        let mut lines = vec![];
        for (id, slot) in &self.active {
            if filter.is_none_or(|f| f == id) {
                let (pi, gi, mi) = slot.engine.indices();
                let profile = &slot.engine.cfg.profiles[pi];
                let mut status = format!(
                    "{id} active profile={} group={}",
                    profile.name, profile.groups[gi].name
                );
                if slot.driver == crate::hardware::RemoteDriver::ID
                    || slot.driver == crate::hardware::RemoteDriver::BLUETOOTH_ID
                {
                    status.push_str(match slot.remote_mode {
                        RemoteMode::StandardHid => " driver_mode=standard-hid",
                        RemoteMode::Vendor => " driver_mode=vendor",
                    });
                }
                status.push_str(if slot.group_override {
                    " group_source=device_override"
                } else {
                    " group_source=profile_inherited"
                });
                if slot.driver == crate::hardware::RemoteDriver::ID
                    || slot.driver == crate::hardware::RemoteDriver::BLUETOOTH_ID
                {
                    status.push_str(&format!(
                        " dial={} dial_ms={} center={}",
                        profile.modes[mi].name, profile.dial_reversal_ms, profile.center
                    ));
                    status.push_str(if slot.dial_override {
                        " dial_source=device_override"
                    } else {
                        " dial_source=profile_inherited"
                    });
                    status.push_str(if slot.reversal_override {
                        " dial_reversal_source=device_override"
                    } else if profile.dial_reversal_is_default {
                        " dial_reversal_source=application_default"
                    } else {
                        " dial_reversal_source=profile_value"
                    });
                } else if slot.driver == crate::hardware::mouse::Mouse::ID {
                    status.push_str(&format!(" wheel_ms={}", slot.engine.cfg.wheel_reversal_ms));
                    status.push_str(if slot.reversal_override {
                        " wheel_reversal_source=device_override"
                    } else if slot.engine.cfg.wheel_reversal_is_default {
                        " wheel_reversal_source=application_default"
                    } else {
                        " wheel_reversal_source=shared_configuration"
                    });
                }
                lines.push(status);
            }
        }
        for (id, why) in &self.waiting {
            if filter.is_none_or(|f| f == id) {
                lines.push(format!("{id} paused {why}"));
            }
        }
        lines.join("\n")
    }
}

impl<R> Default for Fleet<R> {
    fn default() -> Self {
        Self::new()
    }
}
