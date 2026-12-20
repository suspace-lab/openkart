//! Duplicate only a caller-provided pipe. Never open an event path or port.
use std::{fs::File, io};

fn invalid() -> io::Error {
    io::ErrorKind::InvalidInput.into()
}

#[cfg(unix)]
pub(super) fn writer(raw: usize) -> io::Result<File> {
    use std::os::{fd::FromRawFd, unix::fs::FileTypeExt};
    let fd = i32::try_from(raw).map_err(|_| invalid())?;
    if fd < 3 {
        return Err(invalid());
    }
    // SAFETY: fcntl validates the raw number. Own only the successful duplicate.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the duplicate is live and uniquely owned here.
    let file = unsafe { File::from_raw_fd(copy) };
    // SAFETY: copy stays open for this call.
    let flags = unsafe { libc::fcntl(copy, libc::F_GETFL) };
    if flags < 0
        || flags & libc::O_ACCMODE != libc::O_WRONLY
        || !file.metadata()?.file_type().is_fifo()
    {
        return Err(invalid());
    }
    let handle = same_file::Handle::from_file(file)?;
    for stream in [
        same_file::Handle::stdin(),
        same_file::Handle::stdout(),
        same_file::Handle::stderr(),
    ] {
        if stream.is_ok_and(|s| s == handle) {
            return Err(invalid());
        }
    }
    handle.as_file().try_clone()
}

#[cfg(windows)]
pub(super) fn writer(raw: usize) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{
        Foundation::{CompareObjectHandles, DuplicateHandle, HANDLE},
        Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE, FILE_WRITE_DATA, SYNCHRONIZE},
        System::{
            Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            Threading::GetCurrentProcess,
        },
    };
    let handle = raw as HANDLE;
    // SAFETY: only inspect the supplied handle and duplicate it into this
    // process. The returned handle is handed to File exactly once.
    unsafe {
        if raw < 3
            || [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                .into_iter()
                .any(|id| {
                    let stdio = GetStdHandle(id);
                    stdio == handle
                        || (!stdio.is_null() && CompareObjectHandles(stdio, handle) != 0)
                })
            || GetFileType(handle) != FILE_TYPE_PIPE
        {
            return Err(invalid());
        }
        let mut copy = std::ptr::null_mut();
        let process = GetCurrentProcess();
        if DuplicateHandle(
            process,
            handle,
            process,
            &mut copy,
            FILE_WRITE_DATA | SYNCHRONIZE,
            0,
            0,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(copy))
    }
}

/// Never open a pathname or attach to a service. Only inherited, connected,
/// unnamed Unix stream sockets and Windows client message handles qualify.
#[cfg(unix)]
pub(super) fn duplex(raw: usize) -> io::Result<File> {
    use std::os::{fd::FromRawFd, unix::net::UnixStream};
    let fd = i32::try_from(raw).map_err(|_| invalid())?;
    if fd < 3 {
        return Err(invalid());
    }
    // SAFETY: inspect the socket option into a correctly sized integer, then
    // own only a validated duplicate. UnixStream checks the address family.
    let stream = unsafe {
        let mut ty = 0i32;
        let mut len = size_of_val(&ty) as libc::socklen_t;
        if libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            std::ptr::from_mut(&mut ty).cast(),
            &mut len,
        ) != 0
            || ty != libc::SOCK_STREAM
            || libc::fcntl(fd, libc::F_GETFL) & libc::O_NONBLOCK != 0
        {
            return Err(invalid());
        }
        let copy = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3);
        if copy < 0 {
            return Err(invalid());
        }
        UnixStream::from_raw_fd(copy)
    };
    if !stream.local_addr()?.is_unnamed() || !stream.peer_addr()?.is_unnamed() {
        return Err(invalid());
    }
    let file = File::from(std::os::fd::OwnedFd::from(stream));
    let handle = same_file::Handle::from_file(file)?;
    for other in [
        same_file::Handle::stdin(),
        same_file::Handle::stdout(),
        same_file::Handle::stderr(),
    ] {
        if other.is_ok_and(|s| s == handle) {
            return Err(invalid());
        }
    }
    handle.as_file().try_clone()
}

#[cfg(unix)]
pub(super) fn same(a: usize, b: usize) -> bool {
    use std::os::unix::fs::MetadataExt;
    // Compare socket identities too, since launchers can pass duplicate FDs.
    fn identity(fd: usize) -> Option<(u64, u64)> {
        let fd = i32::try_from(fd).ok()?;
        // SAFETY: fcntl validates the descriptor without adopting it.
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        if copy < 0 {
            return None;
        }
        // SAFETY: successful duplicate transferred once.
        let metadata = unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(copy) }
            .metadata()
            .ok()?;
        Some((metadata.dev(), metadata.ino()))
    }
    a == b || identity(a).is_some_and(|id| Some(id) == identity(b))
}

#[cfg(windows)]
pub(super) fn same(a: usize, b: usize) -> bool {
    // SAFETY: both handles remain borrowed.
    a == b || unsafe { windows_sys::Win32::Foundation::CompareObjectHandles(a as _, b as _) != 0 }
}

#[cfg(windows)]
pub(super) fn duplex(raw: usize) -> io::Result<File> {
    use std::{
        os::windows::io::FromRawHandle,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::DuplicateHandle,
        Storage::FileSystem::{
            FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA,
            SYNCHRONIZE,
        },
        System::{Pipes::*, Threading::GetCurrentProcess},
    };
    // Reuse the standard-stream, file type and write access checks.
    drop(writer(raw)?);
    // SAFETY: all pointers refer to local values or optional null outputs.
    unsafe {
        let mut flags = 0;
        if GetNamedPipeInfo(raw as _, &mut flags, null_mut(), null_mut(), null_mut()) == 0
            || flags & (PIPE_TYPE_MESSAGE | PIPE_SERVER_END) != PIPE_TYPE_MESSAGE
        {
            return Err(invalid());
        }
        let process = GetCurrentProcess();
        let mut copy = null_mut();
        if DuplicateHandle(
            process,
            raw as _,
            process,
            &mut copy,
            FILE_READ_DATA
                | FILE_WRITE_DATA
                | FILE_READ_ATTRIBUTES
                | FILE_WRITE_ATTRIBUTES
                | SYNCHRONIZE,
            0,
            0,
        ) == 0
        {
            return Err(invalid());
        }
        let file = File::from_raw_handle(copy);
        let mode = PIPE_READMODE_MESSAGE | PIPE_NOWAIT;
        if SetNamedPipeHandleState(copy, &mode, null(), null()) == 0 {
            return Err(invalid());
        }
        Ok(file)
    }
}
