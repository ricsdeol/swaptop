# Releasing

In Claude Code, `/generate-release [version]` runs the whole flow below: it
proposes the version when none is given, bumps `Cargo.toml`, writes
`.github/whats-new.md`, pushes to `main`, runs `bin/release` and checks the
published assets (`.claude/skills/generate-release/SKILL.md`).

`bin/release` runs the quality gates (build, clippy, tests) and then creates and
pushes the `v<version>` tag. That is all it does: the tag starts
`.github/workflows/release.yml`, which builds every asset and creates the GitHub
release.

```bash
bin/release --dry-run      # gates only, no tag
bin/release                # version from Cargo.toml
bin/release 0.1.0.alpha5   # when Cargo.toml says 0.1.0-alpha5: tag spelled with '.'
```

The tag must name the version in `Cargo.toml`, because the packages and
`swaptop --version` read it from there; only the `-` of a pre-release may be
written as `.`. `bin/release` refuses any other override, and the workflow
fails the build when a pushed tag disagrees with `Cargo.toml`.

## Why CI creates the release

The repository has immutable releases turned on: once a release is published,
no asset can be added to it (`HTTP 422: Cannot upload assets to an immutable
release`). The old flow published the release locally and let CI upload the
binaries afterwards, which is why `v0.1.0.alpha4` has no assets. Now the
`release` job uploads everything in the same `gh release create` call.

## What the workflow builds

| Arch | Runner | Target |
|------|--------|--------|
| `x86_64` | `ubuntu-latest` | `x86_64-unknown-linux-musl` |
| `aarch64` | `ubuntu-24.04-arm` | `aarch64-unknown-linux-musl` |

Both build natively, without `cross`. The targets are musl so the binary is
static: a glibc build from a current runner would not start on RHEL 8 or
Debian 11, which are exactly the systems the `.rpm` and `.deb` are for.
swaptop has no C dependency on Linux, so musl needs nothing beyond the Rust
target.

For each arch the job produces `swaptop-<tag>-<arch>-linux.{tar.gz,deb,rpm}`.
The `.deb` comes from `cargo deb` and the `.rpm` from `cargo generate-rpm`,
both configured in `Cargo.toml` (`[package.metadata.deb]` and
`[package.metadata.generate-rpm]`). The package version replaces the `-` of a
pre-release with `~` (`0.1.0-alpha4` becomes `0.1.0~alpha4`), which both dpkg
and rpm sort before `0.1.0`; rpm also refuses a `-` in the version.

## Checks before publishing

The `smoke-test` job installs each package in `debian:11` and `rockylinux:8`,
on both arches, and runs `swaptop --version`. The `release` job runs only on a
tag and only after every smoke test passes, then attaches `SHA256SUMS.txt` and
`.github/whats-new.md` (rewrite it for each release, in the version bump commit), the install notes from `.github/release-notes.md` (with `{{TAG}}` and `{{REPOSITORY}}`
filled in) followed by GitHub's generated changelog.

A pull request that touches the workflow, the notes, `Cargo.toml` or
`Cargo.lock` runs the build and the smoke tests without publishing anything,
and the workflow can also be started by hand (`workflow_dispatch`) for the
same dry run. The assets are then kept as workflow artifacts.
