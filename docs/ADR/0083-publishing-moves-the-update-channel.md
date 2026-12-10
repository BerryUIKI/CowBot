# ADR 0083: Publishing moves the update channel, and something checks it

- Status: Accepted
- Date: 2026-12-10
- Discussion: Discovered while releasing 0.1.20; recorded here with no issue.
- Supersedes: None. Refines [ADR-0073](0073-one-draft-release-per-tag.md) (one
  draft release per tag) and [ADR-0018](0018-desktop-auto-updates.md) (signed
  in-app updates).

## Context

0.1.20 was published with twelve assets, a `latest.json` naming version 0.1.20,
and all five updater platforms. GitHub's `releases/latest` still resolved to
0.1.19, so the endpoint the app actually reads —
`releases/latest/download/latest.json`, set in `desktop/src-tauri/tauri.conf.json`
— kept serving 0.1.19. No installed CowBot could ever have been offered 0.1.20.

Nothing failed. The release page looked correct, every asset downloaded, the
workflow was green, and the release was not a draft. The only wrong thing was a
pointer nobody in the process read.

The workflow never set `make_latest`. GitHub therefore decided which release was
newest, and for this pair of releases it decided the older one. Its rule is not
documented precisely enough to rely on, and a release's `make_latest` is not
readable back from the API, so neither a re-check nor an inference is available
after the fact.

## Decision

### 1. The draft is created with `make_latest=true`

`prepare-release` passes it on creation. Publishing a draft is what makes it
latest, and the flag is carried with the release that is being published, so the
pointer can only move to that release rather than to whichever one GitHub picks.

### 2. Publishing uses the repository's release notes when they exist

`docs/releases/<version>.md` is already written for every release. When the file
exists, it becomes the release body at creation, so publishing no longer depends
on a person copying notes into a draft. When it does not exist, the placeholder
body is kept and the run says so.

This does not make publishing automatic. A maintainer still publishes, because
that is the moment to read the notes and decide the release is right — but the
body no longer has to be written twice.

### 3. Two checks, where they can actually see the problem

- **Before publishing** (`updater-json`): the `latest.json` this release serves
  names its own version and carries all five platforms. This catches a build
  that uploaded a partial manifest, which ADR-0073's asset-count assumption
  would otherwise only discover at the next release.
- **After publishing** (`verify-latest`, manual): `releases/latest/download/latest.json`
  serves this tag. A draft is invisible to that endpoint by design, so the
  pointer cannot be read before someone publishes; the job is dispatched from
  the Actions tab with the tag, and its failure message names the one command
  that fixes the release.

## Alternatives considered

- **Leave publishing manual and document the `make_latest` step.** That is what
  the previous process did by omission: the trap is invisible, so a checklist
  entry is the kind of line that gets skipped precisely when it matters.
- **Publish from the workflow once the artifacts are verified.** It would make
  the pointer automatic, but it would also publish a release nobody had read.
  The body is the part a person should approve.
- **Check `make_latest` on the draft and fail early.** The API does not return
  it, so the check would assert nothing.
- **Trust that the newest `published_at` wins.** That is the behaviour that
  failed: 0.1.20's `published_at` was later than 0.1.19's and it still did not
  become latest.

## Consequences

- A published release becomes the one installed apps are offered, which is what
  "publish" was always meant to do.
- The release body is written once, in the repository, and copied at creation.
  A release without a notes file still needs a person to write the draft body.
- `verify-latest` stays red until a maintainer publishes and dispatches it, which
  is a deliberate red: the check exists to be run at that moment, not to prove
  the tag build succeeded.
- A manually dispatched run with `tag` set now shows a fifth job that fails
  immediately if the tag is not the newest release. That is the point.
- Nothing here detects a release that is *wrong*; it detects one that is
  unreachable. Reviewing the notes before publishing is still the human step.
