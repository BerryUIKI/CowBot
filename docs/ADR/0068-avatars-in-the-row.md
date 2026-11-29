# ADR 0068: Avatars live in the row

- Status: Accepted
- Date: 2026-11-29
- Related: [ADR-0017](0017-workspace-transfer.md), [ADR-0040](0040-generated-desktop-types.md), [ADR-0045](0045-collaboration-api-and-remote-client.md), [ADR-0066](0066-invites-as-account-credentials.md)

## Context

Both kinds of identity in CowBot — a user and an agent — rendered as a
generated colour and a pair of initials. `desktop/src/Avatar.tsx` hashed the
display name into an eight-colour palette; nothing stored a picture, and no
table had a column for one.

That is fine for a roster of agents you made yourself. It stops being fine the
moment a workspace has more than one person: an invitation is now redeemable
(ADR-0066), so a team can share a channel, and everyone in it looks like a
letter in a circle. Telling two people apart in a member list or beside a
message is the thing an avatar is for.

The two obvious designs each break a path the product already has:

- **Upload to a file and serve it.** The server has no static file route, no
  storage directory, and no upload limit; the desktop would need the bytes over
  IPC and then a URL the webview can fetch, which means either the asset
  protocol or a new endpoint. A `.cowpkg` would have to grow an entry per
  picture and carry the bytes through ZIP.
- **Store a URL to something external.** That turns rendering a message into a
  network request, and a workspace imported from somebody else would show
  pictures only while their host is reachable.

## Decision

### 1. An avatar is a `data:` URL in the row

`users.avatar` and `agent_profiles.avatar` are `TEXT NOT NULL DEFAULT ''`. The
value is either empty (no picture) or a `data:image/…;base64,…` URL.

This is the design that needs no new machinery. A user row already travels
through the API's JSON, through `.cowpkg`'s `agents.json`, and through the local
SQLite database; a column rides along all three. There is no upload route, no
served directory, no permission question about who may fetch a file, and no way
for a package import to leave a picture behind on another machine.

The cost is size, and it is bounded rather than ignored — see §2.

### 2. One policy function, in `cowbot-core`

`cowbot_core::avatar::normalize_avatar` accepts empty, and otherwise requires a
`data:` URL of `image/jpeg`, `image/png`, or `image/webp` under
`MAX_AVATAR_BYTES` (64 KB). The local client, the server's two write routes, and
the service that updates an agent all call it. A caller that skipped it could
put a megabyte in a column the API returns on every member list.

`image/svg+xml` is deliberately refused. An SVG is markup, and markup rendered
from a `data:` URL is a script surface; the desktop never produces one, so
nothing is lost.

The picture is scaled before it is stored, in the browser: `AvatarPicker` draws
the chosen file onto a 128×128 canvas, centre-cropped, and encodes JPEG at
quality 0.82. That lands around 5–12 KB, which the cap comfortably contains. It
also means the Rust side needs no image decoder — nothing on the server ever
looks inside the string.

The payload is not decoded or validated as image data on write. A person's own
picture failing to render is visible immediately and harms nothing; spending CPU
decoding every avatar a client sends would be work done for no one.

### 3. `None` keeps, `""` clears

Both write routes take the avatar as an optional field. An absent field keeps
whatever the row has; an empty string removes the picture. This is the same rule
the agent route already applies to every other omitted field, and it is what
stops a rename from silently deleting a person's photo.

The desktop sends the field only when it changed, so the common case never
touches the column.

### 4. A server account can edit its own profile

Before this, `PUT /api/v1/me/profile` did not exist and
`RemoteClient::update_user_profile` answered "profile editing is not available
in server mode yet". A profile picture needed both, so the route was added
alongside it: name, email, and avatar, with the same validation every other
write uses (`normalize_display_name`, `normalize_email`), a `409` for an email
another account holds, and a `MeBody` answer so the caller swaps in the new name
and picture without a second read.

The route does not reissue the session. A password change does, because the
credential moved; a rename does not.

## Alternatives considered

- **An upload directory plus a static route.** The shape most products use, and
  the right one at a scale this is not. It needs a storage root, a cleanup story
  for replaced files, a decision about who may fetch an avatar URL, and a
  `.cowpkg` entry per picture. All of that to avoid ~10 KB in a row.
- **A URL to an external host.** Rendering a member list becomes a set of
  network requests, and an imported workspace shows broken images. Rejected.
- **A colour or a built-in pattern instead of a picture.** Cheap and it removes
  the whole storage question, but it is not what was asked for, and it still
  leaves two people choosing the same colour.
- **Scaling on the server.** Would let a client send any size. It also means an
  image decoder and a much larger request body on a route anybody in a workspace
  can call, for a picture that will be a thumbnail no matter what was sent.

## Consequences

- **A member list carries pictures.** Every user in a `UserBody` and every agent
  in an `AgentProfile` has an `avatar`, so a roster of 30 people costs a few
  hundred kilobytes rather than a few kilobytes. That is the trade this ADR
  makes, and it is why the cap exists.
- **`PUT /api/v1/me/profile` is new surface.** Name, email, and avatar only; a
  caller cannot change a role or a membership through it.
- **No cropping UI.** The picture is centre-cropped automatically. A person with
  a face at the edge of the frame cannot move it. A crop box is a separate
  piece of work.
- **An avatar is workspace data.** It travels in `.cowpkg`, so importing a
  package brings the pictures with it, and the redaction pass that runs over
  notes and context does not touch it — a picture is not a credential.
- **The desktop still falls back to initials.** Every `Avatar` call site passes
  the picture when it has one; a person or agent without one renders exactly as
  before.
