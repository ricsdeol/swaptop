---
name: generate-release
description: Cut a new swaptop release end to end. Picks the next version from what changed since the last tag when none is given, bumps Cargo.toml, writes .github/whats-new.md, commits and pushes to main, runs bin/release and checks the published assets. Use when the user asks to release, ship or publish a new swaptop version ("gera a release", "lança a 1.1.0", "/generate-release").
argument-hint: "[version, e.g. 1.1.0]"
disable-model-invocation: true
---

# Generate a swaptop release

Releases on this repository are **immutable**: once the workflow publishes one, its assets, tag and body cannot be fixed. Every check below happens before the tag is pushed. Read `docs/release.md` if the pipeline itself is in question.

Answer the user in Portuguese; the files written here (`whats-new.md`, commit messages) stay in English.

## 1. Preflight

Run from a checkout of `main`, never from a feature branch:

```bash
git status -sb            # must say "## main...origin/main" with nothing ahead or modified
git fetch origin --tags
git pull --ff-only
```

If the folder is on another branch or has uncommitted work that is not yours, do not switch, stash or reset it: create a worktree with `git worktree add --detach <scratch dir> origin/main`, do everything there, and remove it at the end.

Find the previous release and what landed since:

```bash
PREVIOUS=$(gh release list --exclude-drafts --limit 1 --json tagName -q '.[0].tagName')
git log --oneline "${PREVIOUS}..origin/main"
git log --format='%s' "${PREVIOUS}..origin/main" | grep -oE '#[0-9]+' | sort -u
```

Read each PR (`gh pr view <n> --json title,body`) to know what it changed for the user. Commits pushed straight to `main` have no PR number: read them with `git show --stat <sha>` and cite them by short SHA. If nothing landed since `PREVIOUS`, stop and say so.

## 2. Pick the version

If the user gave one, use it (strip a leading `v`). Otherwise propose one by semver from the changes, relative to the version in `Cargo.toml`:

| Since the last release | Bump |
|---|---|
| Removed or renamed a key, CLI flag or behaviour users rely on, changed file formats swaptop writes (`/etc/fstab` line, `90-swaptop.conf`) | major |
| New tab, key, column, overlay, setting or packaging target | minor |
| Only fixes, docs, CI, refactors, dependency bumps | patch |

A pre-release in `Cargo.toml` (`1.1.0-alpha2`) moves to the next pre-release (`1.1.0-alpha3`) unless the user asks to finalize it.

When you picked it yourself, confirm with `AskUserQuestion` (your proposal first, with the reason in one line, plus the next alternative). This is the only question of the skill.

The tag is `v<version>`. It must equal the `Cargo.toml` version, or the same with the pre-release `-` written as `.`; `bin/release` and the workflow both reject anything else.

## 3. Bump and write the release notes

1. Set `version = "<version>"` in `Cargo.toml` and run `cargo build` so `Cargo.lock` follows.
2. Rewrite `.github/whats-new.md` from scratch, in English, for this release only:

   ```markdown
   ## What's new since <PREVIOUS>

   One or two sentences on what this release is about, for a user, not a developer.

   ### <Area: Overview, Processes, Devices, Tuning, Help, Packaging...>
   - **Feature in bold**: what it does for the user, with the key or tab when there is one (#PR).

   ### Fixes
   - ...
   ```

   Group by area, user-facing wording, every item ends with its PR number (or short SHA). Leave out internal-only changes unless they are all there is (then a short "Maintenance" section). No em dashes. The workflow prepends this file to the install notes (`.github/release-notes.md`) and GitHub's generated changelog, so do not repeat install instructions or the full commit list.
3. Show the user the version and the `whats-new.md` text before committing. Do not wait for approval unless they asked to review; the release itself was the request.

## 4. Commit and push to main

```bash
git add Cargo.toml Cargo.lock .github/whats-new.md
git commit -m "chore: bump version to <version> with release notes" \
  -m "Co-Authored-By: <the attribution line from the system prompt>"
git push origin main
```

Commit straight to `main` (the user's standing choice for releases). If the push is rejected because `main` moved, `git pull --ff-only` and push again; never force-push.

## 5. Tag through bin/release

```bash
bin/release                # version from Cargo.toml
bin/release <tag version>  # only to spell the pre-release with '.' (0.1.0.alpha5)
```

It runs build, clippy and tests, then creates and pushes the tag. If a gate fails, nothing was tagged: fix it (in a new commit on `main`) and rerun. Run it in the background or with a long timeout; the gates take a few minutes.

## 6. Watch the workflow and check the release

```bash
RUN=$(gh run list --workflow release.yml --event push --limit 1 --json databaseId -q '.[0].databaseId')
gh run watch "$RUN" --exit-status
gh release view "v<version>" --json url,isImmutable,assets -q '.url, .isImmutable, (.assets[].name)'
```

Expect exactly 7 assets: `swaptop-v<version>-{x86_64,aarch64}-linux.{tar.gz,deb,rpm}` and `SHA256SUMS.txt`. Then, in a scratch directory:

```bash
gh release download "v<version>" -R ricsdeol/swaptop
sha256sum --check SHA256SUMS.txt
tar xzf swaptop-v<version>-x86_64-linux.tar.gz && ./swaptop --version
```

and confirm the body starts with the "What's new" section.

If the workflow fails before `Publish release`, no release exists yet: fix the cause on `main`, delete the tag (`git push origin :refs/tags/v<version>` and `git tag -d v<version>`, after telling the user) and run step 5 again. If it fails after publishing, the release is immutable: tell the user, the fix goes into the next version.

## 7. Report

Tell the user, in Portuguese: the release link, the version and why it was chosen, the asset table with sizes, the checksum and `--version` results, and the commits pushed to `main`.
