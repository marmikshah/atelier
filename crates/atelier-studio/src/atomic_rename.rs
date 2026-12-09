//! Atomic rename primitives shared by store transactions and archives.
//!
//! Store transactions publish a generation by swapping two directories
//! (`renameat2 RENAME_EXCHANGE` on Linux, `renamex_np RENAME_SWAP` on macOS),
//! falling back in [`super::transaction`] to a store-locked, crash-journaled
//! directory swap when `exchange` reports `Unsupported` (Windows, *BSD) or
//! `EINVAL` / `ENOSYS` (FUSE, VirtioFS, NFS).
//!
//! Archives publish regular `.atelierpack` files without replacement via
//! `RENAME_NOREPLACE` (Linux), `RENAME_EXCL` (macOS), `MoveFileExW(..., 0)`
//! (Windows), or POSIX `hard_link` + `remove_file` (*BSD / FUSE / NFS).

use std::io::{Error, ErrorKind, Result};
use std::path::Path;

/// Atomically swap `left` and `right` in one kernel operation. Both must exist.
pub(crate) fn exchange(left: &Path, right: &Path) -> Result<()> {
    imp::rename(left, right, imp::EXCHANGE)
}

/// Rename `source` (a regular file) to `destination`, failing if `destination`
/// already exists.
pub(crate) fn rename_no_replace(source: &Path, destination: &Path) -> Result<()> {
    match imp::rename(source, destination, imp::NO_REPLACE) {
        Ok(()) => Ok(()),
        #[cfg(unix)]
        Err(error) if is_rename_flag_unsupported(&error) => {
            // POSIX `link(2)` atomically creates `destination` only when it
            // does not exist (`EEXIST` otherwise) and works across *BSD, FUSE,
            // and NFS filesystems where `RENAME_NOREPLACE` is unavailable.
            std::fs::hard_link(source, destination)?;
            let _ = std::fs::remove_file(source);
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Whether `error` indicates the OS or mounted filesystem does not support
/// extended rename flags (`RENAME_EXCHANGE` / `RENAME_SWAP` / `RENAME_NOREPLACE`).
pub(crate) fn is_rename_flag_unsupported(error: &Error) -> bool {
    if error.kind() == ErrorKind::Unsupported {
        return true;
    }
    #[cfg(unix)]
    {
        // Linux / macOS return EINVAL (22), ENOSYS (38/78), or ENOTSUP/EOPNOTSUPP
        // (45/95/102) on FUSE, VirtioFS, 9p, SMB, and NFS mounts.
        matches!(error.raw_os_error(), Some(22 | 38 | 45 | 78 | 95 | 102))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn to_c(path: &Path) -> Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "path contains an interior NUL"))
}

#[cfg(target_os = "linux")]
mod imp {
    use std::os::raw::{c_int, c_long};

    use super::*;

    pub(super) const NO_REPLACE: u32 = 1;
    pub(super) const EXCHANGE: u32 = 2;

    const AT_FDCWD: c_int = -100;

    /// `renameat2`'s syscall number on this target.
    ///
    /// Calling the kernel interface directly avoids depending on a glibc-only
    /// `renameat2` symbol, which keeps the operation available in the static
    /// musl release image.
    const SYS_RENAMEAT2: Option<c_long> = if cfg!(target_arch = "x86_64") {
        Some(316)
    } else if cfg!(any(
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64",
    )) {
        Some(276)
    } else if cfg!(any(target_arch = "powerpc", target_arch = "powerpc64")) {
        Some(357)
    } else if cfg!(target_arch = "s390x") {
        Some(347)
    } else if cfg!(target_arch = "arm") {
        Some(382)
    } else if cfg!(target_arch = "x86") {
        Some(353)
    } else {
        None
    };

    pub(super) fn rename(source: &Path, destination: &Path, flags: u32) -> Result<()> {
        let Some(number) = SYS_RENAMEAT2 else {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "this Linux target has no known renameat2 syscall number",
            ));
        };
        let source_c = to_c(source)?;
        let destination_c = to_c(destination)?;

        unsafe extern "C" {
            fn syscall(number: c_long, ...) -> c_long;
        }

        // SAFETY: both C strings are NUL-terminated and live for the duration
        // of the call, and AT_FDCWD makes each path self-contained.
        let result = unsafe {
            syscall(
                number,
                AT_FDCWD,
                source_c.as_ptr(),
                AT_FDCWD,
                destination_c.as_ptr(),
                flags,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(Error::last_os_error())
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::os::raw::{c_char, c_int, c_uint};

    use super::*;

    // <sys/stdio.h>: RENAME_SWAP 0x2, RENAME_EXCL 0x4.
    pub(super) const EXCHANGE: u32 = 0x2;
    pub(super) const NO_REPLACE: u32 = 0x4;

    pub(super) fn rename(source: &Path, destination: &Path, flags: u32) -> Result<()> {
        let source_c = to_c(source)?;
        let destination_c = to_c(destination)?;

        unsafe extern "C" {
            fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
        }

        // SAFETY: both C strings are NUL-terminated and outlive the call.
        let result =
            unsafe { renamex_np(source_c.as_ptr(), destination_c.as_ptr(), flags as c_uint) };
        if result == 0 {
            Ok(())
        } else {
            Err(Error::last_os_error())
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;

    use super::*;

    pub(super) const EXCHANGE: u32 = 1;
    pub(super) const NO_REPLACE: u32 = 2;

    fn to_wide(path: &Path) -> Result<Vec<u16>> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "path contains an interior NUL",
            ));
        }
        wide.push(0);
        Ok(wide)
    }

    pub(super) fn rename(source: &Path, destination: &Path, flags: u32) -> Result<()> {
        if flags == EXCHANGE {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Windows has no single-syscall directory exchange",
            ));
        }
        let source_w = to_wide(source)?;
        let destination_w = to_wide(destination)?;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        }

        // SAFETY: both UTF-16 buffers are NUL-terminated and live across the call.
        // Passing flags = 0 omits MOVEFILE_REPLACE_EXISTING so existing targets fail atomically.
        let ok = unsafe { MoveFileExW(source_w.as_ptr(), destination_w.as_ptr(), 0) };
        if ok != 0 {
            Ok(())
        } else {
            Err(Error::last_os_error())
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use super::*;

    pub(super) const EXCHANGE: u32 = 1;
    pub(super) const NO_REPLACE: u32 = 2;

    pub(super) fn rename(_source: &Path, _destination: &Path, _flags: u32) -> Result<()> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "this platform has no single-syscall atomic exchange or create-only rename",
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn rename_no_replace_creates_new_file_and_refuses_existing_target() {
        let dir = std::env::temp_dir().join(format!("atelier-atomic-rename-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.bin");
        let dst = dir.join("dst.bin");
        fs::write(&src, b"fresh").unwrap();

        rename_no_replace(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"fresh");

        let contender = dir.join("contender.bin");
        fs::write(&contender, b"overwrite-attempt").unwrap();
        assert!(rename_no_replace(&contender, &dst).is_err());
        assert_eq!(
            fs::read(&dst).unwrap(),
            b"fresh",
            "existing file stays intact"
        );
        assert!(contender.exists());

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn exchange_swaps_two_directories_and_rejects_interior_nul() {
        let dir = std::env::temp_dir().join(format!("atelier-atomic-swap-{}", Uuid::new_v4()));
        let left = dir.join("left");
        let right = dir.join("right");
        fs::create_dir_all(&left).unwrap();
        fs::create_dir_all(&right).unwrap();
        fs::write(left.join("who.txt"), b"left").unwrap();
        fs::write(right.join("who.txt"), b"right").unwrap();

        exchange(&left, &right).unwrap();
        assert_eq!(fs::read(left.join("who.txt")).unwrap(), b"right");
        assert_eq!(fs::read(right.join("who.txt")).unwrap(), b"left");

        let nul = Path::new("bad\0path");
        assert_eq!(
            exchange(nul, &right).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        let _ = fs::remove_dir_all(dir);
    }
}
