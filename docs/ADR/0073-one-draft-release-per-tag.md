# ADR 0073: One release owns the draft, and the builds upload into it

- Status: Accepted
- Date: 2026-12-03
- Discussion: [#320](https://github.com/BerryUIKI/CowBot/pull/320)
- Supersedes: None. Refines [ADR-0014](0014-desktop-release-builds.md) and
  [ADR-0018](0018-desktop-auto-updates.md).

## Context

The release workflow runs three platform builds in one matrix, and each gave
`tauri-apps/tauri-action` a `tagName`. The action resolves that by listing
releases and taking the first one whose `tag_name` matches; only if it finds
none does it create a draft.

A draft release cannot be fetched by tag. The action's own source says so —
"you can't get an existing draft by tag" — and the API agrees: a draft created
through `POST /releases` reports `tag_name: v0.1.20` when read back, and
`GET /releases/tags/v0.1.20` will not serve it. So the lookup is a list call,
and the three builds make it at the same time. Any two that both see "no draft"
both create one.

That is what happened for 0.1.20. The three builds produced three draft
releases, and each copied its own assets into the one it created:

| Draft | Assets |
| --- | --- |
| 466713961 | Windows `setup.exe` + `.sig`, `msi` + `.sig` |
| 466716160 | Linux `AppImage` + `.sig`, `deb` + `.sig` |
| 466723928 | macOS `dmg`, `app.tar.gz` + `.sig` |

`updater-json` then looked up **one** release by tag, found only that one's
signatures, and failed with `No updater signature matched *.app.tar.gz.sig`.
Both `updater-json` and the maintainer's checklist assume a release holds all
three platforms; it held one.

Nothing about the previous releases proves the workflow was ever correct. The
builds finish at different times — 7 minutes for Windows, 9 for Linux, 12 for
macOS on this tag — and whether the first lookup precedes the first creation is
timing. 0.1.19 worked by being lucky; 0.1.20 by chance ran them close enough
together to lose.

The failure is not only "assets in the wrong place". An action-created draft
for a tag that has no release is stored as `untagged-<sha>`, so the Windows
copy carried `tag_name: untagged-b8d99f40…`. Publishing that draft, which is
the documented next step, would have shipped a release whose tag is not `v0.1.20`
and whose `latest.json` download URLs point at a tag that does not exist.

## Decision

### 1. A separate job creates the draft before any build starts

A new `prepare-release` job runs first, only on tag pushes. It looks for a
draft with this tag and creates one if there is none, then publishes its id as a
job output. It refuses to run for a tag that is already published: opening a
second draft beside a live release would be worse than failing.

It is idempotent. A re-run of a failed release run finds the draft the first
attempt created and attaches to it, so a retry cannot multiply releases.

### 2. Builds upload by release id

`tauri-action` accepts `releaseId`, and with it the action never looks a release
up and never creates one — it uploads into the id it was handed. All three
builds receive the same id from `prepare-release`, so there is one release, with
a real `v0.1.20` tag, and nothing to race over.

Removing `tagName` also removes `releaseName`, `releaseBody`, `releaseDraft`,
and `prerelease` from what the builds rely on: those describe a release the
builds no longer create. The title and body are set when the draft is created.

### 3. The manifest reads signatures by release id

`updater-json` reads each `.sig` asset through `GET /releases/{id}/assets`, the
same release the builds uploaded into, rather than `gh release download` against
the tag. A draft's assets are not reliably reachable through its tag until it is
published, and resolving them by id is what makes "the manifest describes one
release" true rather than likely.

### 4. Manual runs are unchanged

`workflow_dispatch` runs have no tag and no release. `prepare-release` is
skipped, the builds run without a `releaseId`, and they upload workflow
artifacts as before. The build job's `if` keeps it running when the gate skipped,
so a manual run is not silently lost to a skipped dependency.

## Alternatives considered

- **Serialise the builds (`max-parallel: 1`).** Removes the race, and makes a
  ten-minute release thirty. It also still depends on the second build finding
  the first one's draft through the same unreliable lookup.
- **Let the first build create the release and pass its id to the others.**
  Needs a job-level handshake between matrix entries, which GitHub Actions does
  not provide; the alternative is a second workflow run.
- **Give every build `releaseId` from a published release.** Requires
  publishing before the assets exist.
- **Keep the tag lookup and retry on failure.** A retry runs after the failure,
  by which point every build has already created its draft; the duplicates are
  the thing being fixed.
- **Let `tauri-action` upload `latest.json` (`uploadUpdaterJson: true`).** Its
  read-modify-write of one shared asset is racy between the builds, which is why
  ADR-0018 moved the manifest to its own job in the first place.

## Consequences

- A tag push produces exactly one draft release, carrying the real tag and all
  three platforms' assets. The publish step in `docs/RELEASING.md` works as
  written.
- Release runs grow by one short job. It checks out the repository to read the
  version and makes at most two API calls.
- A re-run after a partial failure attaches to the existing draft and overwrites
  the assets it rebuilds, so a retry repairs a release instead of duplicating
  it. Assets from a build that succeeded are left in place.
- A run for a tag that is already published now fails early rather than opening
  a second draft behind the live release.
- `tauri-action`'s release-creation inputs are no longer exercised by this
  workflow. If the action's `releaseId` handling changes, this is the only place
  that depends on it.
