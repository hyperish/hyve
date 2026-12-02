//! Kernel storage and descriptor transport for Unix hosts.
use super::{HEADER, LIMIT, MappedRing, Pod, invalid};
use memmap2::MmapRaw;
use rustix::{
    fs::{Mode, fstat, ftruncate},
    net::{
        RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
        SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
    },
};
use std::{
    fs::File,
    io::{self, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::atomic::AtomicU64,
};

#[cfg(any(target_os = "linux", target_os = "android"))]
fn allocate(length: usize) -> io::Result<File> {
    use rustix::fs::{MemfdFlags, SealFlags, fchmod, fcntl_add_seals, memfd_create};
    let fd = memfd_create("hyve-ring", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
    fchmod(&fd, Mode::RUSR | Mode::WUSR)?;
    ftruncate(&fd, length as u64)?;
    fcntl_add_seals(&fd, SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL)?;
    Ok(fd.into())
}

/// `PSHMNAMLEN` in the macOS SDK's `<sys/posix_shm.h>` (31 in
/// MacOSX27.2.sdk). Current XNU (xnu-4903.270.47, xnu-6153 and later)
/// copies a `shm_open` name into `PSHMNAMLEN + 1` bytes, so the longest name
/// is 31 bytes counting the leading `/` but not the NUL. Older XNU (through
/// xnu-4903.241.1, including xnu-3789 of macOS 10.12, rustc's default x86_64
/// macOS target; its default iOS target, 10.0, dates from the same era)
/// failed with `ENAMETOOLONG` once the length *with* the NUL exceeded
/// `PSHMNAMLEN`, so names here stay strictly shorter. See
/// `bsd/kern/posix_shm.c` in each release.
#[cfg(any(target_os = "macos", target_os = "ios"))]
const PSHMNAMLEN: usize = 31;
#[cfg(any(target_os = "macos", target_os = "ios"))]
const SHM_PREFIX: &str = "/hv";
/// The prefix plus a ULID's 26 Crockford base32 characters.
#[cfg(any(target_os = "macos", target_os = "ios"))]
const SHM_NAME_LEN: usize = SHM_PREFIX.len() + 26;
#[cfg(any(target_os = "macos", target_os = "ios"))]
const _: () = assert!(
    SHM_NAME_LEN < PSHMNAMLEN,
    "shm_open would fail with ENAMETOOLONG"
);

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn shm_name() -> String {
    format!("{SHM_PREFIX}{}", crate::Ulid::new())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn allocate(length: usize) -> io::Result<File> {
    use rustix::shm::{OFlags, open, unlink};
    // The name exists only between allocation and unlink. All subsequent
    // sharing uses a descriptor, including across an App Group socket.
    let name = shm_name();
    let fd = open(
        name.as_str(),
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
        Mode::RUSR | Mode::WUSR,
    )?;
    unlink(name.as_str())?;
    ftruncate(&fd, length as u64)?;
    Ok(fd.into())
}

fn fixed_size(file: &File) -> io::Result<usize> {
    let stat = fstat(file)?;
    if stat.st_uid != rustix::process::geteuid().as_raw() || stat.st_mode & 0o077 != 0 {
        return Err(invalid("shared ring must be private to the current user"));
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use rustix::fs::{SealFlags, fcntl_get_seals};
        if !fcntl_get_seals(file)?.contains(SealFlags::GROW | SealFlags::SHRINK) {
            return Err(invalid("shared memory size is not sealed"));
        }
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        use std::os::fd::AsRawFd;
        // XNU permits exactly one ftruncate on POSIX shared memory. Reject
        // other FD types before mapping: a regular file could be truncated.
        // PROC_PIDFDPSHMINFO (sys/proc_info.h) only succeeds on a pshm FD.
        const PROC_PIDFDPSHMINFO: i32 = 5;
        let mut info = [0u64; 512];
        // SAFETY: info is aligned and writable for the supplied byte count.
        // The kernel queries our own live descriptor and never retains the pointer.
        let n = unsafe {
            libc::proc_pidfdinfo(
                std::process::id() as i32,
                file.as_raw_fd(),
                PROC_PIDFDPSHMINFO,
                info.as_mut_ptr().cast(),
                size_of_val(&info) as i32,
            )
        };
        if n <= 0 {
            return Err(invalid(
                "descriptor is not a Darwin POSIX shared memory object",
            ));
        }
    }
    usize::try_from(stat.st_size)
        .ok()
        .filter(|n| (HEADER * 8..=LIMIT).contains(n))
        .ok_or_else(|| invalid("invalid kernel shared memory size"))
}

pub(super) struct Mapping {
    file: File,
    map: MmapRaw,
}
impl Mapping {
    pub(super) fn allocate(size: usize) -> io::Result<Self> {
        Self::new(allocate(size)?)
    }
    fn new(file: File) -> io::Result<Self> {
        let size = fixed_size(&file)?;
        let map = memmap2::MmapOptions::new().len(size).map_raw(&file)?;
        Ok(Self { file, map })
    }
    pub(super) fn words(&self) -> &[AtomicU64] {
        // SAFETY: mmap returns a page-aligned address; the FD has immutable
        // size for this mapping's lifetime. We only expose naturally aligned
        // AtomicU64 words, and all accesses by cooperating peers are atomic.
        // Local bounds use the verified map length, never mutable header data.
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().cast(), self.map.len() / 8) }
    }
}

impl<T: Pod> MappedRing<T> {
    /// Passes a duplicate descriptor to an authorized local peer. Use a
    /// socketpair or a socket in the application's private/group container.
    pub fn send(&self, peer: &UnixStream) -> io::Result<()> {
        let fds = [self.mapping.file.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        if !control.push(SendAncillaryMessage::ScmRights(&fds)) {
            return Err(invalid("descriptor does not fit"));
        }
        if sendmsg(
            peer,
            &[IoSlice::new(b"R")],
            &mut control,
            SendFlags::empty(),
        )? != 1
        {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }
    /// Receives a ring from a local peer, checking its kernel object, bounds,
    /// format and the producer's layout ID before any sample is read.
    pub fn receive(peer: &UnixStream, layout: u64) -> io::Result<Self> {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let mut tag = [0];
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let flags = RecvFlags::CMSG_CLOEXEC;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let flags = RecvFlags::empty();
        let msg = recvmsg(peer, &mut [IoSliceMut::new(&mut tag)], &mut control, flags)?;
        if msg.bytes != 1 || tag != *b"R" || msg.flags.contains(rustix::net::ReturnFlags::CTRUNC) {
            return Err(invalid("invalid ring transfer"));
        }
        let mut fd: Option<OwnedFd> = None;
        for entry in control.drain() {
            if let RecvAncillaryMessage::ScmRights(fds) = entry {
                for next in fds {
                    if fd.replace(next).is_some() {
                        return Err(invalid("expected exactly one descriptor"));
                    }
                }
            }
        }
        let fd = fd.ok_or_else(|| invalid("missing ring descriptor"))?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
        Self::attach(Mapping::new(fd.into())?, layout)
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
mod tests {
    use super::*;
    use rustix::shm::{OFlags, open, unlink};

    #[test]
    fn shm_name_fits_every_xnu() {
        let name = shm_name();
        assert_eq!(name.len(), SHM_NAME_LEN);
        assert!(name.len() < PSHMNAMLEN, "{name} is too long for shm_open");
        assert!(name.starts_with('/') && !name[1..].contains('/'));
    }

    /// Ties the header constant to the running kernel: the longest name kept
    /// here opens, one byte past `PSHMNAMLEN` does not, on old and new XNU.
    #[test]
    fn xnu_name_limit_matches_header() {
        let try_open = |len: usize| {
            let mut name = format!("/t{}", crate::Ulid::new());
            name.extend(std::iter::repeat_n('x', len - name.len()));
            let opened = open(
                name.as_str(),
                OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
                Mode::RUSR | Mode::WUSR,
            );
            if opened.is_ok() {
                unlink(name.as_str()).unwrap();
            }
            opened.map(drop)
        };
        try_open(PSHMNAMLEN - 1).unwrap();
        assert_eq!(
            try_open(PSHMNAMLEN + 1),
            Err(rustix::io::Errno::NAMETOOLONG)
        );
    }
}
