# 0003. Edit `/etc/fstab` one line at a time, atomically

## Status

Accepted

## Context

A swap file made by the wizard is gone after the next reboot unless something brings it back. The usual fix is a line in `/etc/fstab`, and that file decides whether the machine boots: a swap line for a file that is missing delays the boot, and a half-written file can stop it. swaptop runs as root and has to edit a file it does not own.

## Decision

- The edit is a pure function over the bytes of the file (`platform::fstab`): it appends one line or cuts one line, and every other byte is copied as it was. Comments, blank lines, tabs, ordering and a missing final newline survive. Nothing is re-serialised from a parsed model.
- A line is cut only when it names the device exactly. `UUID=`, `LABEL=`, `PARTUUID=`, `PARTLABEL=` and `/dev/disk/by-*` paths are resolved through `/dev/disk`, and a spec that leads to the device counts. When two lines match, or when a device already has a line written differently, swaptop refuses and says what to edit by hand, instead of adding a duplicate or guessing.
- The new line is `<path>  none  swap  defaults[,pri=N]  0  0`. The path is written as listed, even for a partition, so the line the user confirms is the line that is written. `pri=` is written only for 0 and above: the negative priorities are the kernel's own picks. Spaces and backslashes are escaped the way fstab(5) wants.
- The write goes to a temporary file in the same directory (`O_EXCL`, `O_NOFOLLOW`), gets the owner and permission bits of the original, is synced, renamed over `/etc/fstab`, and the directory is synced. A guard removes the temporary file on any failure. A symlinked `/etc/fstab` is refused, because the rename would replace the link.
- The file is read again right before the edit, so a diff confirmed minutes ago is checked against the current content.
- The first change of a session saves the file as `/etc/fstab.swaptop.bak` (written the same atomic way). Later changes of the same session keep that backup. A new session overwrites it with the file it found.
- Everything goes through the bridge thread and the `PlatformProvider` (`persist_swap`, `unpersist_swap`), which owns the once-per-session flag. The wizard's "On boot" step and the deletion of a swap file run the same code as the `b` key.
- Only `/etc/fstab` is written. zram-generator and systemd `.swap` units are shown as boot origins and never changed. Units under `/run/systemd/generator` are ignored on purpose: they are made from fstab and from the zram-generator configuration, which are read directly.

## Consequences

- Reading the origin of every device costs one small read of `/etc/fstab` per collection, plus a unit and generator scan cached for 15 seconds.
- A partition listed by UUID shows as `fstab ✓` and can be removed with `b`, but a new line for a partition names its path, which can change on machines with removable disks. Whoever needs `UUID=` writes that line by hand, and swaptop recognises it.
- The wizard cannot guarantee that a btrfs directory is `nodatacow` (see ADR 0001): it reads the attribute and refuses the creation when the directory is copy-on-write, but it does not set it.
