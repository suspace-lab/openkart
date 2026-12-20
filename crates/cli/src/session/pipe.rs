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
