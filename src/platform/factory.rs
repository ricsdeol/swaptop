use super::Result;

use super::PlatformProvider;

pub fn detect() -> Result<Box<dyn PlatformProvider>> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(super::linux::LinuxBackend::new()?));

    #[cfg(target_os = "macos")]
    return Ok(Box::new(super::unsupported::UnsupportedBackend::new(
        "macOS backend not yet implemented",
        false,
    )));

    #[cfg(target_os = "windows")]
    return Ok(Box::new(super::unsupported::UnsupportedBackend::new(
        "Windows backend not yet implemented",
        false,
    )));

    #[cfg(any(target_os = "freebsd", target_os = "openbsd"))]
    return Ok(Box::new(super::unsupported::UnsupportedBackend::new(
        "BSD backend not yet implemented",
        true,
    )));

    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "openbsd"
    )))]
    compile_error!("unsupported platform");
}
