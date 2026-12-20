//! Reading and editing the swap lines of an fstab, as pure functions over its bytes.
//!
//! Every other line, comments and blank lines included, is copied byte for byte: an edit
//! only ever appends one line or cuts one. Which device a spec names is decided by the
//! caller's `resolve` function, so the filesystem stays out of this module.

use std::ops::Range;
use std::path::{Path, PathBuf};

pub const SYSTEM_FSTAB: &str = "/etc/fstab";
/// Appended to the path of the fstab: where the first change of a session saves the file as it was.
pub const BACKUP_SUFFIX: &str = ".swaptop.bak";
pub const SYSTEM_FSTAB_BACKUP: &str = "/etc/fstab.swaptop.bak";

const NEWLINE: u8 = b'\n';

/// How an fstab line names its device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsSpec {
    Path(PathBuf),
    Uuid(String),
    Label(String),
    PartUuid(String),
    PartLabel(String),
    Other(String),
}

impl FsSpec {
    fn parse(field: &[u8]) -> Self {
        let decoded = decode_octal_escapes(field);
        let text = String::from_utf8_lossy(&decoded);
        let tagged = |prefix: &str| {
            text.strip_prefix(prefix)
                .map(|value| value.trim_matches('"').to_string())
        };
        if let Some(value) = tagged("UUID=") {
            Self::Uuid(value)
        } else if let Some(value) = tagged("LABEL=") {
            Self::Label(value)
        } else if let Some(value) = tagged("PARTUUID=") {
            Self::PartUuid(value)
        } else if let Some(value) = tagged("PARTLABEL=") {
            Self::PartLabel(value)
        } else if decoded.first() == Some(&b'/') {
            Self::Path(path_from_bytes(&decoded))
        } else {
            Self::Other(text.into_owned())
        }
    }
}

/// The bytes of a path, as `/proc/swaps` gives them. Off Unix there is no such thing as raw
/// path bytes, and the text is as close as it gets.
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    PathBuf::from(String::from_utf8_lossy(bytes).as_ref())
}

/// A swap line of the file: where it sits, how it reads and how it names its device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapEntry {
    /// The line with its newline, inside the file.
    range: Range<usize>,
    /// The line as written, without the newline.
    pub text: String,
    pub spec: FsSpec,
    /// The fourth field, `defaults` when the line stops before it.
    pub options: String,
}

impl SwapEntry {
    /// `noauto` keeps the swap out of the boot (systemd.swap(5)): the line is there, but
    /// nothing is brought up from it.
    pub fn starts_at_boot(&self) -> bool {
        !self.options.split(',').any(|option| option == "noauto")
    }
}

/// The device an edit is about: the path as swaptop lists it and where that path leads now.
/// The two differ for symlinks, and the canonical one is all there is once the file is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKey {
    pub path: PathBuf,
    pub canonical: PathBuf,
}

/// Where a spec leads, or `None` when it does not lead anywhere right now.
pub type Resolver<'a> = &'a dyn Fn(&FsSpec) -> Option<PathBuf>;

/// Why an edit was not made. Each one leaves the file as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FstabRefusal {
    #[error("{} is already in /etc/fstab", path.display())]
    AlreadyPersisted { path: PathBuf },
    #[error("/etc/fstab already has an entry for this device ({existing}); edit it by hand")]
    DifferentSpecification { existing: String },
    #[error("/etc/fstab has no swap entry for this device")]
    NotPersisted,
    #[error("{count} lines of /etc/fstab match this device; remove them by hand")]
    Ambiguous { count: usize },
    #[error("cannot write this path to /etc/fstab: {reason}")]
    UnwritablePath { reason: &'static str },
}

impl FstabRefusal {
    /// The device is already set to come up at boot, whichever way its line is written.
    pub fn is_already_persisted(&self) -> bool {
        matches!(
            self,
            Self::AlreadyPersisted { .. } | Self::DifferentSpecification { .. }
        )
    }
}

/// The swap lines of `content`: those whose type field is `swap`.
pub fn parse(content: &[u8]) -> Vec<SwapEntry> {
    let mut entries = Vec::new();
    let mut start = 0;
    for line in content.split_inclusive(|byte| *byte == NEWLINE) {
        let range = start..start + line.len();
        start = range.end;
        if let Some(entry) = parse_line(line, range) {
            entries.push(entry);
        }
    }
    entries
}

fn parse_line(line: &[u8], range: Range<usize>) -> Option<SwapEntry> {
    let mut fields = line
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty());
    let spec_field = fields.next()?;
    if spec_field.starts_with(b"#") {
        return None;
    }
    let _mount_point = fields.next()?;
    if fields.next()? != b"swap" {
        return None;
    }
    let options = fields.next().map_or_else(
        || "defaults".to_string(),
        |field| String::from_utf8_lossy(field).into_owned(),
    );
    let text = String::from_utf8_lossy(line)
        .trim_end_matches(['\n', '\r'])
        .to_string();
    Some(SwapEntry {
        range,
        text,
        spec: FsSpec::parse(spec_field),
        options,
    })
}

fn names_device(entry: &SwapEntry, device: &DeviceKey, resolve: Resolver<'_>) -> bool {
    if matches!(&entry.spec, FsSpec::Path(path) if *path == device.path) {
        return true;
    }
    resolve(&entry.spec).is_some_and(|target| target == device.canonical || target == device.path)
}

/// The swap lines that name `device`.
pub fn entries_for<'a>(
    entries: &'a [SwapEntry],
    device: &DeviceKey,
    resolve: Resolver<'_>,
) -> Vec<&'a SwapEntry> {
    entries
        .iter()
        .filter(|entry| names_device(entry, device, resolve))
        .collect()
}

/// The line that makes `path` a swap area at boot. `pri=` is written only for a priority a
/// user can ask for; the negative ones are the kernel's own picks.
pub fn swap_line(path: &Path, priority: Option<i16>) -> Result<String, FstabRefusal> {
    let text = path.to_str().ok_or(FstabRefusal::UnwritablePath {
        reason: "it is not valid UTF-8",
    })?;
    if text.chars().any(char::is_control) {
        return Err(FstabRefusal::UnwritablePath {
            reason: "it has control characters",
        });
    }
    let escaped = text.replace('\\', "\\134").replace(' ', "\\040");
    let options = match priority.filter(|priority| *priority >= 0) {
        Some(priority) => format!("defaults,pri={priority}"),
        None => "defaults".to_string(),
    };
    Ok(format!("{escaped}  none  swap  {options}  0  0"))
}

/// `content` with the swap line of `device` added at the end, unless it already has one.
pub fn with_swap_entry(
    content: &[u8],
    device: &DeviceKey,
    priority: Option<i16>,
    resolve: Resolver<'_>,
) -> Result<Vec<u8>, FstabRefusal> {
    let line = swap_line(&device.path, priority)?;
    let entries = parse(content);
    let present = entries_for(&entries, device, resolve);
    if present.len() > 1 {
        return Err(FstabRefusal::Ambiguous {
            count: present.len(),
        });
    }
    if let Some(entry) = present.first() {
        let same_spec = present
            .iter()
            .any(|entry| matches!(&entry.spec, FsSpec::Path(path) if *path == device.path));
        return Err(if same_spec {
            FstabRefusal::AlreadyPersisted {
                path: device.path.clone(),
            }
        } else {
            FstabRefusal::DifferentSpecification {
                existing: entry.text.clone(),
            }
        });
    }
    let mut edited = content.to_vec();
    if edited.last().is_some_and(|byte| *byte != NEWLINE) {
        edited.push(NEWLINE);
    }
    edited.extend_from_slice(line.as_bytes());
    edited.push(NEWLINE);
    Ok(edited)
}

/// `content` without the one swap line that names `device`.
pub fn without_swap_entry(
    content: &[u8],
    device: &DeviceKey,
    resolve: Resolver<'_>,
) -> Result<Vec<u8>, FstabRefusal> {
    let entries = parse(content);
    let present = entries_for(&entries, device, resolve);
    match present.as_slice() {
        [] => Err(FstabRefusal::NotPersisted),
        [entry] => {
            let mut edited = content[..entry.range.start].to_vec();
            edited.extend_from_slice(&content[entry.range.end..]);
            Ok(edited)
        }
        several => Err(FstabRefusal::Ambiguous {
            count: several.len(),
        }),
    }
}

/// The kernel's and fstab's escape for a space, tab, newline or backslash is `\ooo`.
fn decode_octal_escapes(field: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&first, tail)) = rest.split_first() {
        let escaped = (first == b'\\')
            .then(|| tail.get(..3).and_then(octal_byte))
            .flatten();
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                rest = &tail[3..];
            }
            None => {
                decoded.push(first);
                rest = tail;
            }
        }
    }
    decoded
}

fn octal_byte(digits: &[u8]) -> Option<u8> {
    if !digits.iter().all(|digit| (b'0'..=b'7').contains(digit)) {
        return None;
    }
    u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    const UBUNTU: &str = "\
# /etc/fstab: static file system information.
#
# <file system> <mount point>   <type>  <options>       <dump>  <pass>
/dev/disk/by-uuid/31a3c266-2498-4b30-a361-3a62fa75c417 none swap sw 0 0
# / was on /dev/nvme1n1p2 during curtin installation
/dev/disk/by-uuid/6198e83a-9b76-4d92-acbf-67fb20cc7d4e / ext4 defaults 0 1
/dev/disk/by-uuid/5402-5816 /boot/efi vfat defaults 0 1
";

    fn device(path: &str) -> DeviceKey {
        DeviceKey {
            path: PathBuf::from(path),
            canonical: PathBuf::from(path),
        }
    }

    fn nothing_resolves(_: &FsSpec) -> Option<PathBuf> {
        None
    }

    /// A fake `/dev/disk`: each spec leads to the device its table lists.
    fn leading_to(
        table: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&FsSpec) -> Option<PathBuf> {
        move |spec| {
            let key = match spec {
                FsSpec::Path(path) => path.to_string_lossy().into_owned(),
                FsSpec::Uuid(value) => format!("UUID={value}"),
                FsSpec::Label(value) => format!("LABEL={value}"),
                FsSpec::PartUuid(value) => format!("PARTUUID={value}"),
                FsSpec::PartLabel(value) => format!("PARTLABEL={value}"),
                FsSpec::Other(value) => value.clone(),
            };
            table
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, target)| PathBuf::from(target))
        }
    }

    fn texts(entries: &[SwapEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.text.as_str()).collect()
    }

    #[test]
    fn parse_keeps_only_swap_lines_and_skips_comments() {
        let content = "\
# /dev/sda2 none swap sw 0 0
/dev/sda1 / ext4 defaults 0 1
/dev/sda2 none swap sw 0 0
   # indented comment none swap sw 0 0

/swapfile none swap defaults,pri=5 0 0
";
        let entries = parse(content.as_bytes());

        assert_eq!(
            texts(&entries),
            [
                "/dev/sda2 none swap sw 0 0",
                "/swapfile none swap defaults,pri=5 0 0"
            ]
        );
    }

    #[test]
    fn parse_reads_the_real_ubuntu_layout() {
        let entries = parse(UBUNTU.as_bytes());

        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].spec,
            FsSpec::Path(PathBuf::from(
                "/dev/disk/by-uuid/31a3c266-2498-4b30-a361-3a62fa75c417"
            ))
        );
    }

    #[rstest]
    #[case::tabs("/swapfile\tnone\tswap\tsw\t0\t0\n", FsSpec::Path("/swapfile".into()))]
    #[case::mixed_blanks("/swapfile \t none  \tswap sw 0 0\n", FsSpec::Path("/swapfile".into()))]
    #[case::uuid("UUID=1234-abcd none swap sw 0 0\n", FsSpec::Uuid("1234-abcd".into()))]
    #[case::quoted_uuid("UUID=\"1234-abcd\" none swap sw 0 0\n", FsSpec::Uuid("1234-abcd".into()))]
    #[case::label("LABEL=swap none swap sw 0 0\n", FsSpec::Label("swap".into()))]
    #[case::partuuid("PARTUUID=aa-bb none swap sw 0 0\n", FsSpec::PartUuid("aa-bb".into()))]
    #[case::partlabel("PARTLABEL=swap1 none swap sw 0 0\n", FsSpec::PartLabel("swap1".into()))]
    #[case::escaped_space(
        "/mnt/my\\040disk/swap none swap sw 0 0\n",
        FsSpec::Path("/mnt/my disk/swap".into())
    )]
    #[case::unknown_scheme("ID=ata-disk-part2 none swap sw 0 0\n", FsSpec::Other("ID=ata-disk-part2".into()))]
    #[case::no_trailing_newline("/swapfile none swap sw 0 0", FsSpec::Path("/swapfile".into()))]
    #[case::crlf("/swapfile none swap sw 0 0\r\n", FsSpec::Path("/swapfile".into()))]
    fn parse_understands_every_way_to_name_a_device(
        #[case] content: &str,
        #[case] expected: FsSpec,
    ) {
        let entries = parse(content.as_bytes());

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].spec, expected);
    }

    #[test]
    fn parse_drops_the_line_ending_from_the_text() {
        let entries = parse(b"/swapfile none swap sw 0 0\r\n");

        assert_eq!(entries[0].text, "/swapfile none swap sw 0 0");
    }

    #[test]
    fn a_line_with_fewer_than_three_fields_is_not_a_swap_line() {
        assert!(parse(b"/swapfile none\nswap\n").is_empty());
    }

    #[test]
    fn a_non_swap_line_that_mentions_swap_is_not_a_swap_line() {
        assert!(parse(b"/dev/sda1 /swap ext4 defaults 0 2\n").is_empty());
    }

    #[rstest]
    #[case::kernel_priority("/swap1", None, "/swap1  none  swap  defaults  0  0")]
    #[case::negative_is_the_kernel_pick("/swap1", Some(-2), "/swap1  none  swap  defaults  0  0")]
    #[case::zero("/swap1", Some(0), "/swap1  none  swap  defaults,pri=0  0  0")]
    #[case::high("/swap1", Some(32767), "/swap1  none  swap  defaults,pri=32767  0  0")]
    #[case::space_is_escaped(
        "/mnt/my disk/swap",
        Some(5),
        "/mnt/my\\040disk/swap  none  swap  defaults,pri=5  0  0"
    )]
    #[case::backslash_is_escaped("/a\\b", None, "/a\\134b  none  swap  defaults  0  0")]
    fn swap_line_is_what_the_confirmation_shows(
        #[case] path: &str,
        #[case] priority: Option<i16>,
        #[case] expected: &str,
    ) {
        assert_eq!(swap_line(Path::new(path), priority).unwrap(), expected);
    }

    #[test]
    fn a_path_with_a_newline_cannot_be_written() {
        assert!(matches!(
            swap_line(Path::new("/a\nb"), None),
            Err(FstabRefusal::UnwritablePath { .. })
        ));
    }

    #[test]
    fn the_escaped_line_reads_back_as_the_same_path() {
        let line = swap_line(Path::new("/mnt/my disk/swap"), None).unwrap();

        let entries = parse(line.as_bytes());

        assert_eq!(entries[0].spec, FsSpec::Path("/mnt/my disk/swap".into()));
    }

    #[test]
    fn the_backup_of_the_system_fstab_is_the_path_with_the_suffix() {
        assert_eq!(
            format!("{SYSTEM_FSTAB}{BACKUP_SUFFIX}"),
            SYSTEM_FSTAB_BACKUP
        );
    }

    #[test]
    fn adding_appends_one_line_and_leaves_every_other_byte_alone() {
        let edited = with_swap_entry(
            UBUNTU.as_bytes(),
            &device("/swap1"),
            Some(0),
            &nothing_resolves,
        )
        .unwrap();

        let expected = format!("{UBUNTU}/swap1  none  swap  defaults,pri=0  0  0\n");
        assert_eq!(String::from_utf8(edited).unwrap(), expected);
    }

    #[test]
    fn adding_to_a_file_without_a_final_newline_ends_the_last_line_first() {
        let edited = with_swap_entry(
            b"/dev/sda1 / ext4 defaults 0 1",
            &device("/swap1"),
            None,
            &nothing_resolves,
        )
        .unwrap();

        assert_eq!(
            String::from_utf8(edited).unwrap(),
            "/dev/sda1 / ext4 defaults 0 1\n/swap1  none  swap  defaults  0  0\n"
        );
    }

    #[test]
    fn adding_to_an_empty_file_writes_just_the_line() {
        let edited = with_swap_entry(b"", &device("/swap1"), None, &nothing_resolves).unwrap();

        assert_eq!(edited, b"/swap1  none  swap  defaults  0  0\n");
    }

    #[test]
    fn adding_keeps_bytes_that_are_not_utf8() {
        let content = b"# caf\xe9\n/dev/sda1 / ext4 defaults 0 1\n";

        let edited = with_swap_entry(content, &device("/swap1"), None, &nothing_resolves).unwrap();

        assert!(edited.starts_with(content));
    }

    #[test]
    fn adding_a_device_already_listed_by_path_is_refused() {
        let result = with_swap_entry(
            b"/swap1 none swap sw 0 0\n",
            &device("/swap1"),
            None,
            &nothing_resolves,
        );

        assert_eq!(
            result,
            Err(FstabRefusal::AlreadyPersisted {
                path: "/swap1".into()
            })
        );
    }

    #[test]
    fn adding_a_device_listed_by_uuid_is_refused_with_the_existing_line() {
        let resolve = leading_to(&[("UUID=abcd", "/dev/sda2")]);

        let result = with_swap_entry(
            b"UUID=abcd none swap sw 0 0\n",
            &device("/dev/sda2"),
            None,
            &resolve,
        );

        assert_eq!(
            result,
            Err(FstabRefusal::DifferentSpecification {
                existing: "UUID=abcd none swap sw 0 0".into()
            })
        );
    }

    #[test]
    fn adding_a_device_listed_by_a_symlink_path_is_refused() {
        let resolve = leading_to(&[("/dev/disk/by-id/ata-disk", "/dev/sda2")]);

        let result = with_swap_entry(
            b"/dev/disk/by-id/ata-disk none swap sw 0 0\n",
            &device("/dev/sda2"),
            None,
            &resolve,
        );

        assert!(matches!(
            result,
            Err(FstabRefusal::DifferentSpecification { .. })
        ));
    }

    #[test]
    fn a_commented_out_line_does_not_count_as_an_entry() {
        let edited = with_swap_entry(
            b"#/swap1 none swap sw 0 0\n",
            &device("/swap1"),
            None,
            &nothing_resolves,
        )
        .unwrap();

        assert!(edited.starts_with(b"#/swap1 none swap sw 0 0\n/swap1  none"));
    }

    #[test]
    fn an_entry_for_another_device_does_not_block_adding() {
        let resolve = leading_to(&[("UUID=abcd", "/dev/sdb1")]);

        let result = with_swap_entry(
            b"UUID=abcd none swap sw 0 0\n",
            &device("/swap1"),
            None,
            &resolve,
        );

        assert!(result.is_ok());
    }

    #[test]
    fn the_canonical_path_of_the_device_matches_too() {
        let resolve = leading_to(&[("/dev/disk/by-uuid/x", "/dev/nvme0n1p1")]);
        let key = DeviceKey {
            path: "/dev/disk/by-uuid/other".into(),
            canonical: "/dev/nvme0n1p1".into(),
        };

        let result = with_swap_entry(
            b"/dev/disk/by-uuid/x none swap sw 0 0\n",
            &key,
            None,
            &resolve,
        );

        assert!(matches!(
            result,
            Err(FstabRefusal::DifferentSpecification { .. })
        ));
    }

    #[test]
    fn removing_cuts_only_the_line_of_the_device() {
        let content = "\
# keep me
/dev/sda1 / ext4 defaults 0 1
/swap1 none swap defaults 0 0
/swap2 none swap defaults 0 0
# and me
";
        let edited =
            without_swap_entry(content.as_bytes(), &device("/swap1"), &nothing_resolves).unwrap();

        assert_eq!(
            String::from_utf8(edited).unwrap(),
            "# keep me\n/dev/sda1 / ext4 defaults 0 1\n/swap2 none swap defaults 0 0\n# and me\n"
        );
    }

    #[test]
    fn removing_the_last_line_without_a_final_newline_keeps_the_ones_before() {
        let edited = without_swap_entry(
            b"/dev/sda1 / ext4 defaults 0 1\n/swap1 none swap defaults 0 0",
            &device("/swap1"),
            &nothing_resolves,
        )
        .unwrap();

        assert_eq!(edited, b"/dev/sda1 / ext4 defaults 0 1\n");
    }

    #[test]
    fn removing_the_only_line_leaves_an_empty_file() {
        let edited = without_swap_entry(
            b"/swap1 none swap defaults 0 0\n",
            &device("/swap1"),
            &nothing_resolves,
        )
        .unwrap();

        assert!(edited.is_empty());
    }

    #[test]
    fn removing_finds_a_line_written_with_a_uuid() {
        let resolve = leading_to(&[("UUID=abcd", "/dev/sda2")]);

        let edited = without_swap_entry(
            b"UUID=abcd none swap sw 0 0\n/swap1 none swap sw 0 0\n",
            &device("/dev/sda2"),
            &resolve,
        )
        .unwrap();

        assert_eq!(edited, b"/swap1 none swap sw 0 0\n");
    }

    #[test]
    fn removing_a_file_that_is_gone_still_matches_its_path() {
        let key = DeviceKey {
            path: "/swap1".into(),
            canonical: "/swap1".into(),
        };

        let edited =
            without_swap_entry(b"/swap1 none swap sw 0 0\n", &key, &nothing_resolves).unwrap();

        assert!(edited.is_empty());
    }

    #[test]
    fn removing_a_device_that_is_not_listed_is_refused() {
        let result = without_swap_entry(
            b"/swap2 none swap sw 0 0\n#/swap1 none swap sw 0 0\n",
            &device("/swap1"),
            &nothing_resolves,
        );

        assert_eq!(result, Err(FstabRefusal::NotPersisted));
    }

    #[test]
    fn removing_with_duplicate_lines_is_refused() {
        let result = without_swap_entry(
            b"/swap1 none swap sw 0 0\n/swap1 none swap defaults 0 0\n",
            &device("/swap1"),
            &nothing_resolves,
        );

        assert_eq!(result, Err(FstabRefusal::Ambiguous { count: 2 }));
    }

    #[test]
    fn a_line_in_another_field_that_looks_like_the_path_does_not_match() {
        let result = without_swap_entry(
            b"/dev/sda1 /swap1 ext4 defaults 0 2\n",
            &device("/swap1"),
            &nothing_resolves,
        );

        assert_eq!(result, Err(FstabRefusal::NotPersisted));
    }

    #[test]
    fn adding_then_removing_gives_back_the_original_bytes() {
        let added = with_swap_entry(
            UBUNTU.as_bytes(),
            &device("/swap1"),
            Some(3),
            &nothing_resolves,
        )
        .unwrap();

        let removed = without_swap_entry(&added, &device("/swap1"), &nothing_resolves).unwrap();

        assert_eq!(removed, UBUNTU.as_bytes());
    }

    #[rstest]
    #[case::same_spec(
        FstabRefusal::AlreadyPersisted { path: "/s".into() },
        true
    )]
    #[case::other_spec(
        FstabRefusal::DifferentSpecification { existing: "x".into() },
        true
    )]
    #[case::missing(FstabRefusal::NotPersisted, false)]
    #[case::duplicates(FstabRefusal::Ambiguous { count: 2 }, false)]
    fn only_the_refusals_that_mean_it_will_boot_anyway_count_as_persisted(
        #[case] refusal: FstabRefusal,
        #[case] expected: bool,
    ) {
        assert_eq!(refusal.is_already_persisted(), expected);
    }

    #[rstest]
    #[case::already(
        FstabRefusal::AlreadyPersisted { path: "/swap1".into() },
        "/swap1 is already in /etc/fstab"
    )]
    #[case::different(
        FstabRefusal::DifferentSpecification { existing: "UUID=a none swap sw 0 0".into() },
        "/etc/fstab already has an entry for this device (UUID=a none swap sw 0 0); edit it by hand"
    )]
    #[case::ambiguous(
        FstabRefusal::Ambiguous { count: 2 },
        "2 lines of /etc/fstab match this device; remove them by hand"
    )]
    fn refusals_say_what_to_do_by_hand(#[case] refusal: FstabRefusal, #[case] expected: &str) {
        assert_eq!(refusal.to_string(), expected);
    }

    #[test]
    fn adding_a_device_that_two_lines_name_is_refused_as_ambiguous() {
        let result = with_swap_entry(
            b"/swap1 none swap sw 0 0\n/swap1 none swap defaults 0 0\n",
            &device("/swap1"),
            None,
            &nothing_resolves,
        );

        assert_eq!(result, Err(FstabRefusal::Ambiguous { count: 2 }));
    }

    #[rstest]
    #[case::plain("/swap1 none swap sw 0 0\n", true)]
    #[case::no_options_field("/swap1 none swap\n", true)]
    #[case::noauto("/swap1 none swap noauto,sw 0 0\n", false)]
    #[case::noauto_last("/swap1 none swap sw,noauto 0 0\n", false)]
    #[case::nofail_still_boots("/swap1 none swap sw,nofail 0 0\n", true)]
    #[case::a_value_that_only_contains_the_word("/swap1 none swap x-noautomatic 0 0\n", true)]
    fn noauto_keeps_a_line_out_of_the_boot(#[case] content: &str, #[case] expected: bool) {
        let entries = parse(content.as_bytes());

        assert_eq!(entries[0].starts_at_boot(), expected);
    }

    #[test]
    fn the_options_default_when_the_line_stops_before_them() {
        assert_eq!(parse(b"/swap1 none swap\n")[0].options, "defaults");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_still_matches_its_device() {
        use std::os::unix::ffi::OsStrExt;
        let raw = b"/swap/caf\xe9";
        let key = DeviceKey {
            path: PathBuf::from(std::ffi::OsStr::from_bytes(raw)),
            canonical: PathBuf::from(std::ffi::OsStr::from_bytes(raw)),
        };
        let mut content = raw.to_vec();
        content.extend_from_slice(b" none swap sw 0 0\n");

        let edited = without_swap_entry(&content, &key, &nothing_resolves).unwrap();

        assert!(edited.is_empty());
    }
}
