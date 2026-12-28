//! Atomic publication in a pinned directory. Never chown a path supplied by a caller.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, fchown},
    },
    path::{Path, PathBuf},
};

fn pinned(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

fn directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

fn parent(path: &Path, create: bool) -> io::Result<File> {
    let mut dir = directory(if path.is_absolute() {
        Path::new("/")
    } else {
        Path::new(".")
    })?;
    for part in path.components() {
        if matches!(
            part,
            std::path::Component::RootDir | std::path::Component::CurDir
        ) {
            continue;
        }
        let child = pinned(&dir).join(part);
        dir = match directory(&child) {
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                fs::DirBuilder::new().mode(0o700).create(&child)?;
                directory(&child)?
            }
            result => result?,
        };
    }
    Ok(dir)
}

fn owner() -> io::Result<u32> {
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    if uid == 0
        && let Some(s) = std::env::var_os("SUDO_UID")
    {
        return s
            .to_str()
            .and_then(|v| v.parse().ok())
            .filter(|&v| v != u32::MAX)
            .ok_or_else(|| io::Error::other("invalid SUDO_UID"));
    }
    Ok(uid)
}

#[derive(PartialEq)]
struct Original {
    dev: u64,
    ino: u64,
    uid: u32,
    gid: u32,
    mode: u32,
}
fn original(path: &Path, uid: u32) -> io::Result<Option<Original>> {
    let m = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    if !m.is_file() || m.nlink() != 1 || m.uid() != uid || m.gid() == u32::MAX {
        return Err(io::Error::other(
            "unsafe configuration target: expected a single regular file owned by the invoking user",
        ));
    }
    Ok(Some(Original {
        dev: m.dev(),
        ino: m.ino(),
        uid: m.uid(),
        gid: m.gid(),
        mode: m.mode(),
    }))
}

pub(super) fn publish(path: &Path, replace: bool, data: &[u8]) -> io::Result<()> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let uid = owner()?;
    // SAFETY: geteuid has no preconditions.
    let effective = unsafe { libc::geteuid() };
    let elevated = effective == 0 && uid != 0;
    let dir = parent(path.parent().unwrap(), !elevated)?;
    let dest = pinned(&dir).join(name);
    let old = original(&dest, uid)?;
    if !replace && old.is_some() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let temp = dest.with_extension(format!("tmp-{}", std::process::id()));
    if effective == 0 {
        let m = dir.metadata()?;
        if m.uid() != uid || m.mode() & 0o022 != 0 || (elevated && old.is_none()) {
            return Err(io::Error::other(
                "sudo saves require an existing user-owned config in a user-owned directory without group or other write access",
            ));
        }
        staged(&temp, &dest, uid, old, data, effective)
    } else {
        write_atomic(&temp, &dest, uid, old, data)
    }
}

fn staged(
    temp: &Path,
    dest: &Path,
    uid: u32,
    old: Option<Original>,
    data: &[u8],
    effective: u32,
) -> io::Result<()> {
    // Keep the temporary name inaccessible to the directory owner until
    // publication, even after the descriptor becomes user-owned.
    fs::DirBuilder::new().mode(0o700).create(temp)?;
    let result = (|| {
        let stage = directory(temp)?;
        let info = stage.metadata()?;
        if info.uid() != effective || info.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        write_atomic(&pinned(&stage).join("config"), dest, uid, old, data)
    })();
    let _ = fs::remove_dir(temp);
    result
}

fn write_atomic(
    temp: &Path,
    dest: &Path,
    uid: u32,
    old: Option<Original>,
    data: &[u8],
) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp)?;
    let result = (|| {
        f.write_all(data)?;
        if let Some(ref previous) = old {
            let m = f.metadata()?;
            if (m.uid(), m.gid()) != (previous.uid, previous.gid) {
                fchown(&f, Some(previous.uid), Some(previous.gid))?;
            }
            f.set_permissions(fs::Permissions::from_mode(previous.mode & 0o600))?;
        }
        f.sync_all()?;
        if original(dest, uid)? != old {
            return Err(io::Error::other("configuration target changed during save"));
        }
        if old.is_some() {
            fs::rename(temp, dest)?;
        } else {
            fs::hard_link(temp, dest)?;
        }
        Ok(())
    })();
    if result.is_err() || old.is_none() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_replacement_rechecks_owner_and_target_before_publication() {
        let root = std::env::temp_dir().join(format!("afsun-stage-save-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let dest = root.join("config.toml");
        let temp = root.join("private");
        fs::write(&dest, b"first").unwrap();
        let uid = fs::metadata(&dest).unwrap().uid();
        assert!(original(&dest, uid.wrapping_add(1)).is_err());
        let stale = original(&dest, uid).unwrap();
        fs::rename(&dest, root.join("previous")).unwrap();
        fs::write(&dest, b"updated").unwrap();
        assert!(staged(&temp, &dest, uid, stale, b"stale", uid).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"updated");
        assert!(!temp.exists());
        staged(
            &temp,
            &dest,
            uid,
            original(&dest, uid).unwrap(),
            b"saved",
            uid,
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"saved");
        assert!(!temp.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
