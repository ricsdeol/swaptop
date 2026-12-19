use color_eyre::Result;

use super::PlatformProvider;

pub fn detect() -> Result<Box<dyn PlatformProvider>> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(super::linux::LinuxBackend::new()?));

    #[cfg(target_os = "macos")]
    return Ok(Box::new(super::macos::MacosBackend::new()));

    #[cfg(target_os = "windows")]
    return Ok(Box::new(super::windows::WindowsBackend::new()));

    #[cfg(any(target_os = "freebsd", target_os = "openbsd"))]
    return Ok(Box::new(super::bsd::BsdBackend::new()));

    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "openbsd"
    )))]
    compile_error!("unsupported platform");
}
