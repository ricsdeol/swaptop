# 0001. Zero-fill swap files on btrfs

## Status

Accepted

## Context

The create-swap wizard allocates the swap file with `fallocate` on filesystems that support it. On btrfs, preallocated extents are rejected for swap and `swapon` fails with `EINVAL`. A swap file on btrfs also needs copy-on-write disabled (`chattr +C`), and that attribute only takes effect on an empty file.

## Decision

`Filesystem::allocator` picks `Fallocate` for ext2, ext3, ext4, xfs and f2fs, and `ZeroFill` for every other filesystem, btrfs included. Swaptop does not run `chattr +C`. The wizard creates the file itself and refuses a pre-created regular file, so on btrfs the user disables copy-on-write on the target directory before creating the swap file (`chattr +C <directory>`): new files in it inherit the attribute.

## Consequences

- Creating a swap file on btrfs is slower than on ext4 or xfs, because the whole file is written.
- Swaptop never changes file attributes behind the user's back.
- Unknown filesystems take the zero-fill path, which works everywhere but is the slowest.
