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

### 1. Publishing and marking latest are two calls, in that order

`prepare-release` still creates a draft. The draft is not a candidate for
"latest": `make_latest` is accepted on one and ignored. 0.1.22 showed the rule is
narrower than that — a single PATCH carrying both `draft=false` and
`make_latest=true` also publishes without moving the pointer. The flag is honoured
only on a release that is already published.

So `publish` runs after the manifest is attached and does two requests:
`draft=false`, then `make_latest=true`. The second only means anything because the
first has landed, which is why they are ordered steps in one job rather than two
fields in one call.

**How this was established:** 0.1.21 was created with the flag on the draft and
published with it still set, and `isLatest` was false. 0.1.22 was published with
`draft=false` and `make_latest=true` in one request, and `isLatest` was still
false. A separate `PATCH -f make_latest=true` after publishing moved it both
times. That is the whole evidence, and it is why the two are split.

### 2. The body is the repository's release notes

`docs/releases/<version>.md` is already written for every release. When the file
exists it becomes the release body at creation, so the text that publishes is the
text that was reviewed in the release PR. When it does not exist the placeholder
body is used and the run says so.

### 3. Publishing is automatic, and what that trades away

Publishing used to be the maintainer's step. It is now the workflow's, because
the one thing a person had to do at that moment — set `make_latest` — is exactly
what kept being forgotten, and because the body no longer needs writing there.

What is given up is a final look before the release goes live. What replaces it:

- The body comes from the repository, reviewed in the release PR.
- `updater-json` refuses a draft whose `latest.json` disagrees with its tag, so
  a partial build cannot be published.
- `publish` reads the endpoint the app reads, retrying through the CDN, and fails
  the run if the channel still serves an older version.

A maintainer who wants the look back can still publish the draft by hand; the
job then finds it already published and re-asserts the pointer.

### 4. Checks, where they can actually see the problem

- **Before publishing** (`updater-json`): the `latest.json` this release serves
  names its own version and carries all five platforms. This catches a build
  that uploaded a partial manifest, which ADR-0073's asset-count assumption
  would otherwise only discover at the next release.
- **After publishing** (`publish`): `releases/latest/download/latest.json`
  serves this tag. The pointer moves before the CDN serves the new content, so
  the check retries rather than asserting once.

### 5. `-f`, never `-F`

`gh api -F make_latest=true` sends a JSON boolean, and the endpoint takes one of
the strings `"true"`, `"false"` or `"legacy"`; it answers 422. This cost one
failed release workflow to learn.

## Alternatives considered

- **Leave publishing manual and document the `make_latest` step.** That is what
  the process did by omission, and 0.1.20 is what came of it: the trap is
  invisible, so a checklist entry is the line that gets skipped exactly when it
  matters.
- **Set `make_latest` when the draft is created.** Tried, and wrong: the flag is
  accepted on a draft and does nothing, because a draft is not a candidate for
  latest. 0.1.21 shipped that way, published with `isLatest: false`.
- **Set it in the same PATCH that publishes.** Tried too, and also ignored:
  0.1.22 published with `draft=false` and `make_latest=true` in one request and
  `isLatest` still came back false. Only a call made after the release is
  published moves the pointer.
- **Keep `verify-latest` as a manual job.** It would still depend on someone
  remembering to dispatch it — the same class of omission this record exists to
  remove.
- **Check `make_latest` on the draft and fail early.** The API does not return
  it, so the check would assert nothing.
- **Trust that the newest `published_at` wins.** That is the behaviour that
  failed: 0.1.20's `published_at` was later than 0.1.19's and it still did not
  become latest.

## Consequences

- A tag now reaches installed apps without anyone remembering a step, which is
  what publishing a release was always meant to do.
- The release body is written once, in the repository, and copied at creation.
  A release without a notes file publishes the placeholder, so the notes are
  worth writing before the tag.
- The workflow publishes, so there is no longer a pause between "the builds are
  green" and "the update channel has moved". A maintainer who wants that pause
  publishes the draft by hand before the job runs; the job then re-asserts the
  pointer on an already-published release.
- `gh api -F make_latest=true` fails with 422. The flag is one of the strings
  `"true"`, `"false"`, `"legacy"`, so it needs `-f`.
- Nothing here detects a release that is *wrong*; it detects one that is
  unreachable. Reviewing the notes in the release PR is still the human step.
