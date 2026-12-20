use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const SWAP_FLAG_PREFER: i32 = 0x8000;
const SWAP_FLAG_PRIO_MASK: i32 = 0x7fff;

/// Builds the C string from the raw path bytes, so non-UTF-8 paths reach the
/// kernel unchanged. Fails with `InvalidInput` when the path contains a NUL byte.
pub(super) fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::from)
}

/// Flags for `swapon(2)`: no priority, or a negative one, keeps the kernel default.
pub(super) fn swapon_flags(priority: Option<i16>) -> i32 {
    match priority {
        Some(priority) if priority >= 0 => {
            SWAP_FLAG_PREFER | (i32::from(priority) & SWAP_FLAG_PRIO_MASK)
        }
        _ => 0,
    }
}

pub(super) fn swapon(path: &Path, flags: i32) -> io::Result<()> {
    let path = c_path(path)?;
    // SAFETY: `path` is a valid NUL-terminated C string that outlives the call.
    let return_code = unsafe { nix::libc::swapon(path.as_ptr(), flags) };
    if return_code == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn swapoff(path: &Path) -> io::Result<()> {
    let path = c_path(path)?;
    // SAFETY: `path` is a valid NUL-terminated C string that outlives the call.
    let return_code = unsafe { nix::libc::swapoff(path.as_ptr()) };
    if return_code == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

const FS_NOCOW_FL: i32 = 0x0080_0000;

/// Whether new files in `directory` are created without copy-on-write (`chattr +C`), which
/// `swapon` demands on btrfs.
pub(super) fn directory_is_nodatacow(directory: &Path) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    let handle = std::fs::File::open(directory)?;
    let mut flags: nix::libc::c_int = 0;
    // SAFETY: the descriptor is open for the call and `flags` is the int FS_IOC_GETFLAGS writes.
    let return_code =
        unsafe { nix::libc::ioctl(handle.as_raw_fd(), nix::libc::FS_IOC_GETFLAGS, &mut flags) };
    if return_code == 0 {
        Ok(flags & FS_NOCOW_FL != 0)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rstest::rstest;
    use std::ffi::OsStr;

    #[test]
    fn c_path_keeps_non_utf8_bytes_unchanged() {
        let path = Path::new(OsStr::from_bytes(b"/swap/\xff\xfe-file"));
        assert_eq!(c_path(path).unwrap().as_bytes(), b"/swap/\xff\xfe-file");
    }

    #[test]
    fn c_path_rejects_interior_nul() {
        let path = Path::new(OsStr::from_bytes(b"/swap/a\0b"));
        let error = c_path(path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[rstest]
    #[case::absent(None, 0)]
    #[case::kernel_assigned_negative(Some(-1), 0)]
    #[case::lowest_explicit(Some(0), 0x8000)]
    #[case::typical(Some(100), 0x8064)]
    #[case::highest(Some(32767), 0xffff)]
    fn swapon_flags_sets_prefer_bit_only_for_explicit_priority(
        #[case] priority: Option<i16>,
        #[case] expected_flags: i32,
    ) {
        assert_eq!(swapon_flags(priority), expected_flags);
    }

    proptest! {
        #[test]
        fn c_path_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..64)) {
            let _ = c_path(Path::new(OsStr::from_bytes(&bytes)));
        }
    }
}
