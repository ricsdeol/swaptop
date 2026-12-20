use std::collections::HashMap;
use std::path::PathBuf;

/// What brings a swap device up at boot, as far as swaptop can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootOrigin {
    /// A line of `/etc/fstab`, as written there.
    Fstab {
        line: String,
    },
    ZramGenerator,
    SystemdUnit {
        unit: String,
    },
}

impl BootOrigin {
    /// The cell of the Boot column.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Fstab { .. } => "fstab ✓",
            Self::ZramGenerator => "zram-gen",
            Self::SystemdUnit { .. } => "systemd",
        }
    }
}

/// The boot origin of each device by path; a device with no entry has none.
pub type BootOrigins = HashMap<PathBuf, BootOrigin>;
