//! Cooperative local ownership; no hostile-administrator protection.
use crate::Error;
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};
static PID: AtomicU32 = AtomicU32::new(0);
type Registry = (BTreeSet<PathBuf>, BTreeSet<(u64, u64)>);
static REGISTRY: Mutex<Registry> = Mutex::new((BTreeSet::new(), BTreeSet::new()));
pub(crate) struct OwnerGuard {
    path: PathBuf,
    lock_path: PathBuf,
    lock: Option<File>,
    db: Option<File>,
    inode: (u64, u64),
    lock_inode: (u64, u64),
    pid: u32,
}
fn io(e: std::io::Error) -> Error {
    Error::StorageError(e.to_string())
}
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_env = "gnu"
    )
))]
fn info(p: &Path) -> Result<(u64, u64), Error> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p).map_err(io)?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o022 != 0
        || m.mode() & 0o600 != 0o600
    {
        return Err(Error::UnsupportedStorage(
            "requires an owner-controlled regular file with one link".into(),
        ));
    }
    Ok((m.dev(), m.ino()))
}
#[cfg(not(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_env = "gnu"
    )
)))]
fn info(_: &Path) -> Result<(u64, u64), Error> {
    Err(Error::UnsupportedStorage(
        "requires supported macOS ARM64/APFS or Linux ARM64 or x86_64/glibc/ext4".into(),
    ))
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn volume(p: &Path) -> Result<libc::statfs, Error> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(p.as_os_str().as_bytes())
        .map_err(|_| Error::UnsupportedStorage("NUL path".into()))?;
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::statfs(name.as_ptr(), s.as_mut_ptr()) } != 0 {
        return Err(io(std::io::Error::last_os_error()));
    }
    let s = unsafe { s.assume_init() };
    let kind = unsafe { std::ffi::CStr::from_ptr(s.f_fstypename.as_ptr()) };
    if kind.to_bytes() != b"apfs"
        || s.f_flags & (libc::MNT_LOCAL as u32) == 0
        || s.f_flags & (libc::MNT_RDONLY as u32) != 0
        || s.f_flags & (libc::MNT_IGNORE_OWNERSHIP as u32) != 0
    {
        return Err(Error::UnsupportedStorage(
            "requires writable local APFS".into(),
        ));
    }
    Ok(s)
}
#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    target_env = "gnu"
))]
fn volume(p: &Path) -> Result<libc::statfs, Error> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::fs::canonicalize(p).map_err(io)?;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::UnsupportedStorage("NUL path".into()))?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::statfs(name.as_ptr(), info.as_mut_ptr()) } != 0 {
        return Err(io(std::io::Error::last_os_error()));
    }
    let info = unsafe { info.assume_init() };
    let mut flags = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(name.as_ptr(), flags.as_mut_ptr()) } != 0 {
        return Err(io(std::io::Error::last_os_error()));
    }
    let flags = unsafe { flags.assume_init() };
    // ef53 alone is shared by ext2/3/4. Kernel mount information must
    // independently identify ext4; overlays and bind-mounted other filesystems reject.
    let mut identity = std::mem::MaybeUninit::<libc::statx>::uninit();
    if unsafe {
        libc::statx(
            libc::AT_FDCWD,
            name.as_ptr(),
            libc::AT_NO_AUTOMOUNT,
            libc::STATX_MNT_ID,
            identity.as_mut_ptr(),
        )
    } != 0
    {
        return Err(Error::UnsupportedStorage(
            "Linux requires kernel statx mount identity".into(),
        ));
    }
    let identity = unsafe { identity.assume_init() };
    if identity.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(Error::UnsupportedStorage(
            "kernel did not supply mount identity".into(),
        ));
    }
    let mounts = std::fs::read("/proc/self/mountinfo").map_err(io)?;
    if info.f_type != 0xef53
        || flags.f_flag & libc::ST_RDONLY != 0
        || !ext4_mount(path.as_os_str().as_bytes(), &mounts, identity.stx_mnt_id)?
    {
        return Err(Error::UnsupportedStorage(
            "requires writable local ext4 in the current mount namespace".into(),
        ));
    }
    Ok(info)
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    target_env = "gnu"
))]
fn ext4_mount(path: &[u8], mounts: &[u8], mount_id: u64) -> Result<bool, Error> {
    let mut chosen = None;
    for line in mounts.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let fields: Vec<_> = line.split(|b| *b == b' ').collect();
        let id = std::str::from_utf8(fields[0])
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| Error::UnsupportedStorage("invalid kernel mount identity".into()))?;
        if id != mount_id {
            continue;
        }
        let separator = fields.iter().position(|v| *v == b"-").ok_or_else(|| {
            Error::UnsupportedStorage("malformed kernel mount information".into())
        })?;
        if separator < 6 || fields.len() <= separator + 3 {
            return Err(Error::UnsupportedStorage(
                "incomplete kernel mount information".into(),
            ));
        }
        let mut mount = Vec::new();
        let mut i = 0;
        while i < fields[4].len() {
            if fields[4][i] == b'\\' {
                let octal = fields[4]
                    .get(i + 1..i + 4)
                    .filter(|v| v.iter().all(|b| (b'0'..=b'7').contains(b)))
                    .ok_or_else(|| Error::UnsupportedStorage("invalid mount path escape".into()))?;
                let decoded = (octal[0] - b'0') as u16 * 64
                    + (octal[1] - b'0') as u16 * 8
                    + (octal[2] - b'0') as u16;
                if decoded > 255 {
                    return Err(Error::UnsupportedStorage("invalid mount path byte".into()));
                }
                mount.push(decoded as u8);
                i += 4;
            } else {
                mount.push(fields[4][i]);
                i += 1;
            }
        }
        let matches = path == mount
            || mount == b"/"
            || path.starts_with(&mount) && path.get(mount.len()) == Some(&b'/');
        if matches && chosen.is_none_or(|(len, _)| mount.len() > len) {
            let writable = fields[5].split(|b| *b == b',').any(|v| v == b"rw")
                && !fields[5].split(|b| *b == b',').any(|v| v == b"ro");
            let unsafe_options = fields[separator + 3].split(|b| *b == b',').any(|v| {
                matches!(
                    v,
                    b"nobarrier"
                        | b"barrier=0"
                        | b"noload"
                        | b"norecovery"
                        | b"journal_async_commit"
                        | b"data=writeback"
                        | b"data=journal"
                )
            });
            chosen = Some((
                mount.len(),
                fields[separator + 1] == b"ext4" && writable && !unsafe_options,
            ));
        }
    }
    Ok(chosen.is_some_and(|(_, supported)| supported))
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_env = "gnu"
    )
))]
fn ancestors(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::geteuid() };
    for p in path.ancestors() {
        let m = std::fs::metadata(p).map_err(io)?;
        let trusted_owner = m.uid() == uid || m.uid() == 0;
        let public_sticky = m.mode() & 0o1000 != 0 && m.uid() == 0;
        if !m.is_dir() || !trusted_owner || (m.mode() & 0o022 != 0 && !public_sticky) {
            return Err(Error::UnsupportedStorage(
                "untrusted or writable ancestor directory".into(),
            ));
        }
    }
    Ok(())
}
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_env = "gnu"
    )
))]
fn open(p: &Path, create: bool, new: bool) -> Result<File, Error> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .create_new(new)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(p)
        .map_err(io)
}
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_env = "gnu"
    )
))]
fn lock(f: &File) -> Result<(), Error> {
    use std::os::fd::AsRawFd;
    let mut l: libc::flock = unsafe { std::mem::zeroed() };
    l.l_type = libc::F_WRLCK as _;
    l.l_whence = libc::SEEK_SET as _;
    l.l_start = 0;
    l.l_len = 1;
    if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_SETLK, &l) } == -1 {
        let e = std::io::Error::last_os_error();
        return Err(
            if matches!(e.raw_os_error(), Some(libc::EACCES) | Some(libc::EAGAIN)) {
                Error::StoreInUse
            } else {
                io(e)
            },
        );
    }
    Ok(())
}
impl OwnerGuard {
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            target_env = "gnu"
        )
    ))]
    pub(crate) fn acquire(path: &Path, create: bool) -> Result<Self, Error> {
        use std::os::unix::fs::MetadataExt;
        let pid = std::process::id();
        match PID.compare_exchange(0, pid, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => (),
            Err(old) if old == pid => (),
            _ => return Err(Error::ForkedAuthority),
        }
        let name = path
            .file_name()
            .ok_or_else(|| Error::UnsupportedStorage("database filename required".into()))?;
        let text = name
            .to_str()
            .ok_or_else(|| Error::UnsupportedStorage("UTF-8 database filename required".into()))?;
        if (text.starts_with('.') && text.ends_with(".co2-owner"))
            || ["-journal", "-wal", "-shm"]
                .iter()
                .any(|suffix| text.ends_with(suffix))
        {
            return Err(Error::UnsupportedStorage(
                "reserved SQLite/ownership filename".into(),
            ));
        }
        if name == "." || name == ".." {
            return Err(Error::UnsupportedStorage(
                "invalid database filename".into(),
            ));
        }
        let parent = std::fs::canonicalize(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )
        .map_err(io)?;
        volume(&parent)?;
        ancestors(&parent)?;
        for key in ["SQLITE_TMPDIR", "TMPDIR"] {
            if let Some(p) = std::env::var_os(key) {
                volume(Path::new(&p))?;
            }
        }
        volume(Path::new("/var/tmp"))?;
        let m = std::fs::metadata(&parent).map_err(io)?;
        if m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o022 != 0
            || m.mode() & 0o700 != 0o700
        {
            return Err(Error::UnsupportedStorage(
                "store parent must be owner-controlled and not group/world writable".into(),
            ));
        }
        let path = parent.join(name);
        let lock_path = parent.join(format!(".{}.co2-owner", name.to_string_lossy()));
        let mut registry = REGISTRY.lock().map_err(|_| Error::LockPoisoned)?;
        if registry.0.contains(&path) {
            return Err(Error::StoreInUse);
        }
        if path.exists() {
            let inode = info(&path)?;
            if registry.1.contains(&inode) {
                return Err(Error::StoreInUse);
            }
        }
        if std::fs::symlink_metadata(&lock_path).is_ok() {
            let inode = info(&lock_path)?;
            if registry.1.contains(&inode) {
                return Err(Error::StoreInUse);
            }
        }
        let lock_file = open(&lock_path, true, false)?;
        let lock_inode = info(&lock_path)?;
        lock(&lock_file)?;
        if create && std::fs::symlink_metadata(&path).is_ok() {
            return Err(Error::StorageError("store already exists".into()));
        }
        if !create {
            info(&path)?;
        }
        let db = open(&path, false, create)?;
        let inode = info(&path)?;
        lock(&db)?;
        let guard = Self {
            path: path.clone(),
            lock_path,
            lock: Some(lock_file),
            db: Some(db),
            inode,
            lock_inode,
            pid,
        };
        registry.0.insert(path);
        registry.1.insert(inode);
        registry.1.insert(lock_inode);
        drop(registry);
        guard.verify()?;
        Ok(guard)
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            target_env = "gnu"
        )
    )))]
    pub(crate) fn acquire(_: &Path, _: bool) -> Result<Self, Error> {
        Err(Error::UnsupportedStorage(
            "requires supported macOS ARM64/APFS or Linux ARM64 or x86_64/glibc/ext4".into(),
        ))
    }
    pub(crate) fn owner_bytes(&self) -> Result<u64, Error> {
        self.lock
            .as_ref()
            .ok_or(Error::AuthorityClosed)?
            .metadata()
            .map(|m| m.len())
            .map_err(io)
    }
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn verify(&self) -> Result<(), Error> {
        if self.pid != std::process::id() {
            return Err(Error::ForkedAuthority);
        }
        #[cfg(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(
                target_os = "linux",
                any(target_arch = "aarch64", target_arch = "x86_64"),
                target_env = "gnu"
            )
        ))]
        {
            ancestors(self.path.parent().ok_or(Error::EngineInvariant)?)?;
            volume(&self.path)?;
        }
        if info(&self.path)? != self.inode || info(&self.lock_path)? != self.lock_inode {
            return Err(Error::UnsupportedStorage(
                "store/owner path was replaced".into(),
            ));
        }
        for suffix in ["-journal", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suffix}", self.path.display()));
            if std::fs::symlink_metadata(&p).is_ok() {
                info(&p)?;
                if suffix != "-journal" {
                    return Err(Error::UnsupportedStorage(
                        "WAL sidecars are unsupported".into(),
                    ));
                }
            }
        }
        Ok(())
    }
    pub(crate) fn available_bytes(&self) -> Result<u64, Error> {
        #[cfg(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(
                target_os = "linux",
                any(target_arch = "aarch64", target_arch = "x86_64"),
                target_env = "gnu"
            )
        ))]
        {
            let s = volume(&self.path)?;
            Ok(s.f_bavail.saturating_mul(s.f_bsize as u64))
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(
                target_os = "linux",
                any(target_arch = "aarch64", target_arch = "x86_64"),
                target_env = "gnu"
            )
        )))]
        {
            Err(Error::UnsupportedStorage("unsupported volume".into()))
        }
    }
}
impl Drop for OwnerGuard {
    fn drop(&mut self) {
        if self.pid != std::process::id() {
            return;
        }
        if let Ok(mut r) = REGISTRY.lock() {
            drop(self.db.take());
            drop(self.lock.take());
            r.0.remove(&self.path);
            r.1.remove(&self.inode);
            r.1.remove(&self.lock_inode);
        }
    }
}
pub(crate) fn namespace() -> Result<[u8; 16], Error> {
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            target_env = "gnu"
        )
    ))]
    {
        let mut b = [0; 16];
        if unsafe { libc::getentropy(b.as_mut_ptr().cast(), b.len()) } != 0 || b == [0; 16] {
            return Err(io(std::io::Error::last_os_error()));
        }
        Ok(b)
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            target_env = "gnu"
        )
    )))]
    {
        Err(Error::UnsupportedStorage(
            "unsupported entropy target".into(),
        ))
    }
}

#[cfg(all(
    test,
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    target_env = "gnu"
))]
mod linux_tests {
    use super::*;
    #[test]
    fn kernel_mount_identity_and_ext4_name_are_both_required() {
        let mounts = b"1 0 0:1 / / rw - overlay overlay rw\n2 1 8:1 / /data rw - ext4 /dev/vda1 rw\n3 1 8:2 / /data rw - ext3 /dev/vda2 rw\n";
        assert!(ext4_mount(b"/data/db", mounts, 2).unwrap());
        assert!(!ext4_mount(b"/data/db", mounts, 3).unwrap());
        assert!(!ext4_mount(b"/data/db", mounts, 1).unwrap());
        assert!(!ext4_mount(b"/database/db", mounts, 2).unwrap());
        assert!(!ext4_mount(b"/data/db", mounts, 999).unwrap());
    }
    #[test]
    fn mount_paths_decode_kernel_escapes_and_reject_read_only_or_malformed_data() {
        let encoded = b"2 1 8:1 / /data\\040one rw - ext4 /dev/vda1 rw\n";
        assert!(ext4_mount(b"/data one/db", encoded, 2).unwrap());
        let readonly = b"2 1 8:1 / /data ro - ext4 /dev/vda1 ro\n";
        assert!(!ext4_mount(b"/data/db", readonly, 2).unwrap());
        let unsafe_mount = b"2 1 8:1 / /data rw - ext4 /dev/vda1 rw,nobarrier\n";
        assert!(!ext4_mount(b"/data/db", unsafe_mount, 2).unwrap());
        assert!(ext4_mount(b"/data/db", b"2 malformed", 2).is_err());
    }
    #[test]
    fn actual_overlay_and_tmpfs_never_become_durable_stores() {
        for directory in ["/tmp", "/dev/shm"] {
            let path = Path::new(directory).join(format!("co2-unsupported-{}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            let database = path.join("store.db");
            let result = crate::Coherence::create_durable(&database, Default::default());
            assert!(matches!(result, Err(Error::UnsupportedStorage(_))));
            assert!(!database.exists());
            std::fs::remove_dir(path).unwrap();
        }
    }
}
