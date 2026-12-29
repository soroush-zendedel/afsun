use afsun::hardware::inventory::{Inventory, scan_sysfs};
use std::os::unix::fs::symlink;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

pub struct Tree(pub PathBuf);

impl Tree {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "afsun-inventory-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(root.join("class/input")).unwrap();
        Self(root)
    }
    pub fn add(&self, parent: &str, event: &str, serial: &str, phys: &str) -> PathBuf {
        let path = self
            .0
            .join(parent)
            .join("input")
            .join(format!("input{event}"));
        fs::create_dir_all(path.join("id")).unwrap();
        fs::create_dir(path.join("capabilities")).unwrap();
        for (attr, value) in [
            ("id/bustype", "0003"),
            ("id/vendor", "28bd"),
            ("id/product", "0202"),
            ("name", "Test input\n"),
            ("uniq", serial),
            ("phys", phys),
            ("capabilities/ev", "7"),
            ("capabilities/key", "40000000"),
            ("capabilities/rel", "19c3"),
            ("capabilities/abs", "0"),
        ] {
            fs::write(path.join(attr), value).unwrap();
        }
        let entry = self.0.join("class/input").join(event);
        fs::create_dir(&entry).unwrap();
        symlink(&path, entry.join("device")).unwrap();
        path
    }
    pub fn scan(&self) -> Inventory {
        scan_sysfs(&self.0).unwrap()
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

pub fn keyboard(tree: &Tree, port: &str, event: &str, serial: &str) -> PathBuf {
    let dir = tree.add(
        &format!("{port}/usb-interface/hid"),
        event,
        serial,
        &format!("{port}/input0"),
    );
    for (attr, value) in [
        ("id/vendor", "abcd"),
        ("id/product", "1234"),
        ("capabilities/rel", "0"),
        ("capabilities/ev", "120013"),
        ("capabilities/key", "3fffffffffffffe"),
    ] {
        fs::write(dir.join(attr), value).unwrap();
    }
    let usb = tree.0.join(port);
    for (attr, value) in [
        ("uevent", "DEVTYPE=usb_device"),
        ("idVendor", "abcd"),
        ("idProduct", "1234"),
        ("usb-interface/bInterfaceClass", "03"),
        ("usb-interface/bInterfaceSubClass", "01"),
        ("usb-interface/bInterfaceProtocol", "01"),
    ] {
        fs::write(usb.join(attr), value).unwrap();
    }
    dir
}

pub fn descriptor(hex: &str) -> Vec<u8> {
    hex.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

pub fn bluetooth_remote(t: &Tree, parent: &str, event: &str, addr: &str) -> PathBuf {
    let dir = t.add(parent, event, addr, "adapter");
    fs::write(dir.join("id/bustype"), "0005").unwrap();
    fs::write(dir.join("capabilities/ev"), "100013").unwrap();
    fs::write(
        dir.join("capabilities/key"),
        "1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe",
    )
    .unwrap();
    fs::write(dir.join("capabilities/rel"), "0").unwrap();
    let hid = t.0.join(parent);
    fs::create_dir_all(hid.join("hidraw/hidraw77")).unwrap();
    fs::write(
        hid.join("uevent"),
        format!("HID_ID=0005:000028BD:00000202\nHID_UNIQ={addr}"),
    )
    .unwrap();
    fs::write(
        hid.join("report_descriptor"),
        descriptor(include_str!(
            "../../docs/hardware/descriptors/bt-remote.hex"
        )),
    )
    .unwrap();
    dir
}
