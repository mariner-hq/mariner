# Party Mode — Server-Authoritative Watch Together

How MAR-049 works end to end: the in-memory room model, the sync protocol,
the HLS ownership change, and join/leave/grace semantics. Implementation
plan (with the full decision log): `docs/plans/archive/party-mode.md`.

## The one rule

**The party — not any client — is the source of truth for playback state.**
A client never sends a position; it sends *control intents* (`play`, `pause`,
`seek { position }`) and the server broadcasts the authoritative timeline to
the room. The timeline is the `PartySession`: `playing`, `position_seconds`
anchored at a `base_timestamp`, `paused_by` (the pill's actor — cleared on
resume). Every participant may control; last writer wins; the UI always names
the actor ("paused by Mom").

There is no host role with operational power. "Creator" is nominal
(attribution/UI only) — which is what makes hostless survival free: nothing
depends on a specific member staying.

## Room model (`crates/core/src/services/social/party/`)

Parties are **in-memory only** (restart-safe by design, same posture as the
HLS session registry). A `Party` holds its item, seat list, state
(`Lobby | Live`), and the optional shared `PartySession`. Each seat counts
its room-SSE connections and carries a grace clock; `Seat` is a struct (not a
bare id set) because ready state and connected/away are needed by the ready
chips and the disconnect grace. A seat's label is the member's **profile**
identity — `display_name` + `avatar_key`, snapshot at create/join (ADR-072) —
never the account username, so a renamed profile or chosen avatar is what the
lobby, seat stack, chat, and pause card render.

- `PartyRegistry` (shared `Arc`) — the HLS serving gate resolves party
  membership through it synchronously; sharing it between `HlsService` and
  `PartyService` avoids a service↔service cycle.
- `PartySessionOps` trait + impl on `HlsService` — the testability seam
  through which the party mints/ends sessions; the binary wires the real,
  config-backed `HlsService` (and its idle/transcode guards) through it.
- `PartyService` — create/list/get/join/ready/start/leave/control, the SSE
  connection accounting (`note_connect`/`note_disconnect`), and the two
  server timers: the 1 Hz transport heartbeat and the 15 s sweep.

## HLS ownership change

A party's shared HLS session is **party-owned**, not single-owner:

| Concern | Solo playback | Party session |
|---|---|---|
| Serving gate (`session_owner`, every `.m3u8`/`.ts` GET) | caller == `SessionEntry.user_id` | caller ∈ party participants (fresh membership lookup per request) |
| Grant/restriction re-check | throttled per request, single owner | throttled per request **per requesting user** — the freshness cache is keyed by user, so one member's fresh check never masks another's revoked grant |
| Termination | client `DELETE /hls/{id}` | never a client DELETE — departure is the leave POST or the SSE connection closing (grace 30 s) |
| Far-seek re-mint | client re-mints under its own `client_session_id` | server re-mints and broadcasts the new `session_id` over the room channel |

**Authorization semantics to be precise about:** serving-gate authorization is
per-request. Membership is re-checked (in-memory) before every playlist/
segment request, and the MAR-033 grant is re-checked against the DB within a
30 s per-user window — so a user who leaves, or whose grant is revoked, loses
serving access on the *next* request (requests already past the gate when the
change lands complete). "Immediate" therefore means *subsequent requests*, not
*in-flight ones* — the same TOCTOU stance every streaming route already has.

Solo playback keeps exactly today's single-owner behavior; party-owned
sessions are the exception path (additive predicates, not a rewrite). Session
creation is lazy — the shared session is minted at **Start**, never at lobby
creation (lobbies can sit open indefinitely with no transcode slot held).

**Session replacement is serialized.** The party has ONE authoritative
session, so every flow that ends/mints it — Start, a control-driven re-mint,
the sweep's crashed-session recovery, and teardown — holds a per-party async
lock (`session_op`) across its ops awaits. Two concurrent far-seeks can't both
end the same old session and mint over each other (the HLS same-client
replacement would cancel one of the new sessions, leaving `Party.session`
pointing at a dead id); the loser of the race re-evaluates against the
winner's fresh session — if the target is now in-window it becomes a plain
seek, otherwise it re-mints. A teardown racing an in-flight re-mint waits for
it, then ends the session the room currently has — never orphaning a
half-applied mint.

The party's per-user permit is keyed off the **party**, not the starter
(`per_user_permit_key`), so a departed creator's personal
`max_sessions_per_user` cap is never pinned by a room they left (pinned by a
regression test).

## The room channel (transport)

Each party owns a `tokio::sync::broadcast` channel. Clients subscribe through
`GET /api/v1/parties/{id}/events` — a per-party SSE stream whose *establishment*
is membership-checked (non-members get 404), unlike the global
`/api/v1/events` fan-out. Messages:

```
party.updated   — seats/state/transport change (join, leave, ready, away, live)
party.transport — timeline/session change (play, pause, seek, re-mint, heartbeat)
party.live      — Start happened; every member navigates to the player
party.chat      — a room-chat message or reaction (text or the "X reacted" line)
- `party.ended`     — { reason: "stream_failed" } (1S: the party ends by
  presence — last member leaves / timeout — NOT by encoder exit, so the room
  channel's only terminal event is the re-mint ceiling). Broadcast as the
  room is removed, and exempt from the stream's per-event membership
  re-check — the re-check would otherwise swallow it (the room is already
  gone when the receiver pulls it) and leave clients to discover the removal
  via 404 (MAR-049).
```

Heartbeats and transitions share the `party.transport` shape — clients treat
them uniformly (a transition is just a transport with a fresh anchor; a
re-mint is a transport with a different `session.session_id`).

## Chat & reactions (player surface)

A room-chat channel rides the same room channel as `party.chat`, so delivery
and membership gating are free — only players of a LIVE room receive it (the
lobby has no chat and its live hub does not open the stream). Each message is
`{ id, kind: "text" | "reaction", user_id, display_name, avatar_key, body }`
with the sender stamped server-side from their seat snapshot; `id` is the
room's monotonic counter — the single order source (client wall clocks
differ).

**Throw-away by design**: messages live in a per-room ring buffer (50), ride
`POST /parties/{id}/chat`, and die with the room — nothing is persisted, the
same in-memory posture as the party itself. Backfill is free: the detail
view's `recent_chat` carries the ring, so the player's existing reconnect
refetch re-seeds it (the client REPLACES its chat cache from `recent_chat` on
reconnect — never appends over it, which would duplicate SSE-delivered
messages). The web keeps chat on its own cache key, never the detail row, so
message volume cannot churn the seat/transport render path.

Reactions are the Google-Meet-style quick beat: tapping the preset strip
(which is the server's whitelist — an unlisted emoji is rejected) broadcasts a
reaction that flies over the picture briefly (bottom-center, pointer-
transparent, capped, reduced-motion-safe) AND lands as a "X reacted ❤️" chat
line — the animation is the garnish, the line is the record (accessible,
persisted in the ring, backfilled). Per-member cooldowns (300 ms text / 1 s
reactions) keep the channel quiet. Message bodies render `dir="auto"` — the
browser's bidi algorithm handles Arabic-in-a-Latin-room (and vice versa)
without any app-level direction logic.

## Sync protocol

- The heartbeat broadcasts `{ playing, position, timestamp }` at 1 Hz while a
  Live room is playing (paused rooms are static — transitions already
  re-anchored everyone — so the channel stays quiet).
- Followers self-correct only when their local position drifts beyond the
  2.5 s band during continuous playback; every pause/seek/resume re-anchors
  everyone immediately (the "Resume together" pill). Two correction bands
  exist by design: **2.5 s while playing** (absorb heartbeat/network jitter;
  sub-band drift is invisible at 1×) and **0.5 s while paused** — pauses are
  transitions, the heartbeat is quiet then, and everyone must sit on the same
  frame, so a paused follower snaps to the anchor rather than tolerating a
  visible offset.
- A re-mint (far seek outside the current session window, or a crashed
  session the sweep recovers) ends the old session, mints at the target, and
  the new `session_id` rides the next transport event — the web player
  re-runs its existing attach path on the new master URL. Crash recovery
  preserves the transport state: a party that was paused recovers **paused**
  at the frozen position, never silently playing.
- A live join lands the scrubber AND the frame at the party position even
  when the room is paused: the session attach publishes the server anchor as
  the initial position (a paused room is heartbeat-silent, so no later
  transport or timeupdate would correct the initial 00:00), and the
  transport-apply effect arms a one-shot `canplay` seek in case the element
  wasn't ready when the join's transport arrived (MAR-049).
- The party ends by **presence, never by encoder exit** (1S): when the
  transcode completes, the room stays alive — members keep control
  (pause/resume/seek together — a far seek still re-mints) through the
  completed tail served from disk, each client's media `ended` fires
  normally into its own ended/NextUp flow, and the room dissolves when the
  seats empty (the last member's leave / the disconnect grace). The
  completed session's dir stays servable for the life of the room (presence
  supersedes the HLS idle watchdog for the session's WHOLE life, live and
  completed) and is removed by teardown with the room. Clients also treat a
  gone room as ENDED (never the eviction overlay): a seated member's 404
  refetch can only mean the room ended, since a seat eviction never removes
  the room (MAR-049).

## Liveness: SSE is part of playback correctness

The seat's party-SSE connection is the liveness primitive by design. That
makes SSE more than UI realtime: while it is down (wifi blip, laptop-lid
close), the seat sits Away and the 30 s grace is the only thing between the
viewer and eviction — HLS serving itself keeps working in that window, and a
reconnect flips the seat back with no rejoin. The failure mode is survivable
(the client reconnects; an evicted watcher re-joins at the live position in a
few seconds), but the 30 s window is the tuning knob if real-world testing
shows it is too aggressive.

## Membership

- **One seat per user per party** — a second device gets a clear "already in
  this party on another device" error. Device handoff is future work.
- **Join policy**: discoverable to anyone who can see the item (grants /
  parental controls re-checked at join, not inherited from the room's
  existence). Parties show up in the nav "watch together" indicator and the
  item page's "Join — N watching".
- **Start policy**: manual — Start needs ≥ 2 PRESENT (connected) seats AND
  every present seat Ready (client gate; no auto-start countdown). A departed
  seat (connection dropped, still inside the sweep's grace) is shown as "Away"
  and is ignored by the gate — it can neither block Start nor make the gate
  look satisfied. A direct player URL onto a room still in its Lobby redirects
  to the lobby.
- **Guests**: share-token guests have no auth/SSE identity, so guest
  participation is explicitly deferred.

## Seats & the disconnect grace

The party SSE connection IS the liveness signal — and **only pages that
represent watching arm it**: the player, and a member's LOBBY while the room
is still pre-live (waiting to start). A member who parks on an ALREADY-LIVE
room's lobby is NOT watching, so the lobby deliberately does not open the
room SSE (it polls the detail instead) — their seat keeps the disconnect
clock and decays after the grace instead of counting as a phantom watcher or
keeping the room alive forever. Seats count connections so raced
connect/disconnect pairs can't flip a live seat away; at zero connections the
seat goes away, and the sweep removes seats whose grace (30 s) expired. A
reconnect needs **no client action beyond the browser's own retry** — the
server treats the new connection itself as the reconnect signal (never POST
join on reconnect). A genuinely abandoned room dies at most 30 s after its
last connection goes away; explicit Leave is immediate. "N watching"
everywhere (nav indicator, item-page "Join — N watching", the player's
presence stack, the lobby badge) therefore means CONNECTED seats — people
actually in the player — never registered-but-away seats.

Because the server arms the seat and broadcasts `party.updated` **before** the
new connection subscribes, the connecting client never receives its own
connect update: `usePartyRoom` therefore reconciles by refetching the detail on
**every** stream open, including the first (a pre-connect snapshot can never
show the caller connected, and any seat change missed during a gap — e.g. a
peer pressing ready while the caller was away — is recovered there). The
pre-live Start gate reads that reconciled snapshot and counts PRESENT seats
only (connected, or the caller), so presence is shown as an "Online" pill and a
departed seat as an "Away" pill (warning tint) — an away seat can neither block
Start nor make the gate look satisfied while the grace runs.
Rejoining matters too: `evicted` is terminal for the client's connection, so
when a freshly joined seat re-appears for the SAME room, `usePartyRoom` clears
that terminal state and re-opens the stream — otherwise the new seat would
never arm and the sweep would retire it after the grace (the member waiting in
a room the server considers empty of them, everyone else seeing them as away).

## Playback & content lifecycle

- Every participant gets their own playback row / Continue Watching entry at
  the shared position (no suppression).
- Single-item rooms only. **The party ends by presence, never by encoder
  exit** (1S): completing the item does NOT end the room. The transcode
  finishing releases its slot immediately (party sessions never DELETE, so
  this release — not the idle reap — is what lets another stream start while
  the room plays out its tail); the completed dir keeps serving from disk
  for the life of the room, members keep control (a pause near the end no
  longer kills the party, and a far seek into the final minutes still
  re-mints), and each player's media ends into the plain ended state when it
  finishes. **Up-next is OFF in party mode** (MAR-049): a party is
  single-item with no queue, so no member is ever offered a solo advance to
  the next episode (which would drop the shared room behind their back) —
  the next-up query is disabled and the card is render-gated (the latter
  also covers a stale solo cache for the same item). No party-driven
  next-up, queue, or multi-item advance yet. **Re-mint anchors keep an end
  runway** (MAR-049): a session minted in the very last second of content
  produces no segments (the encoder hits EOF before the first) and stalls
  the whole room at loading — the server caps every re-mint anchor at
  `duration − 1 s` (`PARTY_MINT_END_RUNWAY_S`, recovery re-mints included)
  and the web party seek sends the same capped target (`HLS_END_RUNWAY_S`
  parity with solo far-seeks), so a near-end forward nudge lands at
  `end − 1 s` and the tail plays out to `ended`. The room dissolves when the
  last member leaves (explicit leave, or the disconnect grace after the SSE
  closes) — 30–45 s after the last tab goes away.
- A terminated party is gone for EVERYONE, promptly: room removal
  (last-member teardown or the re-mint ceiling) drops the lobby's stale
  cache (the lobby treats a definitive gone 404/403 on the detail fetch as
  the ended state), and non-members hear about creation/removal
  near-instantly through presence events on the viewer-scoped feed (below)
  with the 5 s/30 s visible-party poll as backstop.
- Pause watchdog: kept as-is — nobody consumes output while a room is paused,
  freeing the transcode slot is correct, and resume restarts the process. A
  member JOINING a paused room does not wake the suspended transcode: the
  frozen frame renders from already-transcoded segments on disk, and the
  resume gate is party-state-aware — a party-owned session's transcode stays
  suspended until the room's timeline actually plays (MAR-049).
  Idle watchdog: superseded for party-owned sessions — as long as ≥ 1 seat's
  SSE is alive the room is alive, regardless of raw request activity.

## UI (web)

- The shell keeps its chrome during lazy-page chunk loads: the Suspense
  boundary for shell pages lives in the AppShell content column (RouteFallback
  skeleton under the top bar/rail), NOT at the root — a root boundary used to
  replace the WHOLE app with the fallback, flashing the screen black for a
  second on every navigation into a lazy page like the lobby (MAR-049).

- `/party/{id}` lobby under the shell — seat stack with ready states, the
  caller's ready toggle, Start (≥ 2 present seats, all present ready), Leave;
  the "N of M ready" line sits above the ready/Start row (ready one third,
  Start two thirds);
  non-members see Join, with an "already started — join live?" confirm
  before landing at the current position of a Live room. The lobby is a HUB:
  a member who ARRIVES at an already-live room (nav dropdown, direct URL)
  stays on the lobby with a "Back to watching" action — the room never
  auto-punts a cold arrival into the full-bleed player (that black boot was
  the complaint; the auto-punt is kept only for live TRANSITIONS while the
  page is open — another member's Start, or the caller's own live join).
  The hub seat is NOT armed: "Back to watching" re-arms it within the 30 s
  disconnect grace; a member who dawdles longer is swept, and the view
  becomes Join live (one confirm) — a parked member never shows as a watcher
  or keeps the room alive on their own (MAR-049). Browser back/forward is NOT
  intercepted: a traversal out of the pre-live lobby simply leaves, and the
  dropped seat is recoverable by rejoining (the labeled Leave button stays
  direct too).
- The player treats party as a **mode** (`/player/{id}?party=`): it attaches
  to the party's shared HLS session (never mints its own), routes local
  transport actions out as control POSTs, applies server transports to the
  element. In-session chrome:
  - The party's presence (avatar stack + count, synced badge while playing)
    sits in the top bar next to Close — no separate row under the bar.
  - There is NO separate Leave button: Back and Close (X) are exits, and
    leaving is a **confirmed, willing action** — every exit from the party
    surface opens the same confirm dialog ("Leave the party?") and the
    departure fires only on its Leave button, then navigates to the item page.
    One command (`useLeaveParty`) performs every departure: it posts
    best-effort and navigates **even when the POST fails** — closing the room
    stream is the authoritative departure, and a failed POST must never strand
    a member on a dead room. Browser back/forward is NOT intercepted: leaving
    that way just drops the seat, recoverable from the nav indicator within
    the disconnect grace. A room already terminal for the caller
    (evicted / stream-failed overlay) has nothing to leave — Back/Close
    navigate plainly.
  - While a participant paused the room, a two-line card REPLACES the plain
    center play button: "<who> paused the movie 🎬" over the Resume-together
    CTA (solo playback keeps the plain button; no second bottom pill).
  - Failure surfaces rejoin/back copy — never a silent solo retry against a
    dead room.
  - PiP is not a leave: minimizing a party keeps the room playing in the
    mini card (still a connected watcher). The mini-player's close stops
    watching, so it routes through the same leave confirm. Refresh is NOT
    prompted: reload re-enters the same `?party=` room (the disconnect grace
    covers the blip), and closing the tab is the server-side presence
    departure by design.
- Entry: "Watch together" on the item page (or "Join — N watching" when a
  party exists); discovery via the nav indicator
  when any party is active — the round icon **breathes** toward sea-glass
  while parties exist (a color-only pulse; reduced-motion collapses it). The
  player itself has no party-start affordance (MAR-049 feedback) — a party
  starts from the item page or the nav indicator, never mid-playback.
- **Discovery is near-instant for non-members.** Two people agreeing to
  watch the same item must end up in ONE room: a second "Watch together"
  create for an item that already has a room returns that room (atomic under
  the registry write lock — no duplicate room can race the first). And the
  server publishes `party.created` / `party.ended` presence events (party
  id / state only — never item id or transport) on the viewer-scoped
  `/api/v1/events` feed at every create/removal, so the nav indicator and
  the item-page "Join" affordance react near-instantly on OTHER users'
  screens; the 5 s/30 s visible-party poll remains as a backstop (event
  gaps, reconnect windows). The grant-filtered list stays the only source
  of item identity.

## Out of scope (deferred)

Party-driven next-episode/queue, guest participation, host powers, device
handoff, and general presence (full presence is MAR-058). No config fields,
no migrations, no typed EventBus domain events (party presence rides the
`EventEnvelope` broadcast channel directly — deliberately not the typed bus,
so it cannot leak into the activity feed or webhooks; its audience is
`Authenticated`, and the payload carries no item id).

## Known limits & documented decisions

- **End-of-item is not end-of-party (1S).** When the shared session's
  transcode completes, the room stays alive and keeps serving the completed
  dir from disk; members finish on their own media `ended`, and the room
  dissolves with the last member's departure (teardown removes the dir in
  the same step). The idle watchdog never fires for a party-owned session
  whose room exists (live OR completed) — presence is the room's lifecycle.
  Edge case: a party parked at the very end (all tabs open, no interaction)
  outlives the segment-TTL cleanup (1 h), so its completed dir can be reaped
  underneath it; the sweep then re-mints at the parked position (one short
  tail transcode per hour until the room empties or the re-mint ceiling
  ends it) — the cost of "the room is alive until the seats leave", and the
  bounded, documented alternative to ending the party early.
- **Start gate is client-only.** The lobby's Start button requires ≥ 2 seats
  AND every seated member to have pressed Ready (a member still "Waiting",
  or an away seat until the sweep evicts it, blocks the session); the server
  permits a single-seat Start (a party is a room — members can join live,
  and one-seat rooms are the API's natural minimum).
- **Presence means watching.** A seat is armed only while its page is
  watching: the player, or the pre-live lobby. The ALREADY-LIVE lobby hub is
  deliberately passive (detail poll, no room SSE), so a member parked there
  is never counted as a watcher, and a party dissolves at most 30 s after
  the last person leaves the player — even if someone idles on the live
  lobby. A dawdling member is swept and re-enters through the join-live
  confirm (one click); "Back to watching" within the grace re-arms the seat
  without a rejoin. This is what keeps "N watching", the player's presence
  stack, and the item-page affordance honest in mixed player/lobby
  situations (MAR-049).
- **No activity bound on SSE-connected Live rooms.** Party presence (≥ 1
  seat's SSE alive) supersedes the HLS idle watchdog, by design — a long
  pause with buffered players must not kill a live room. The cost is
  bounded: rooms cap at `PARTY_MAX_ROOMS`, a paused room's transcode is
  SIGSTOP'd (slot released), and an abandoned tab eventually closes its SSE,
  starting the disconnect grace.
- **Drift-correction bands.** Followers snap to the server anchor beyond
  2.5 s while playing and 0.5 s while paused (the heartbeat stops while
  paused, so the small band absorbs event timing only).
- **The probed duration can overstate the encodable video end** — the stored
  probe's `duration_seconds` is the CONTAINER duration (`format.duration`),
  which can run past the real video end (an audio track longer than the
  video; observed with a ~19 s audio tail on an episode whose video track
  carried NO duration metadata at all). An HLS session anchored in that gap
  makes ffmpeg seek past the last video frame and exit in ~0.2 s having
  produced no real content — the session "completes" instantly and every
  client stalls at loading (the skip-credits / near-end-forward-seek
  reports, solo AND party). Two server-side guards cover it: a best-effort
  clamp of near-end anchors against the file's video-stream duration when
  ffprobe reports one (`clamp_session_start`, `services/media/hls.rs`), and the
  authoritative **zero-content anchor retry** — when a freshly spawned
  session's transcode exits within the startup window having produced no
  real (positive-duration) segment, the anchor is backed off by
  `ANCHOR_BACKOFF_S` and the session respawned until real content is
  produced (or the anchor reaches 0 / the retries are exhausted). This
  self-corrects without trusting any metadata, for solo far-seeks, party
  re-mints and crash-recovery alike; the effective anchor is returned to
  the caller so session windows, playback rows and the party transport
  agree with where the transcode actually began.
  Two follow-up refinements from the 13RW S01E01 reports:
  - The retry's content predicate requires real VIDEO now, not just a
    positive-`#EXTINF`. Some ffmpeg builds write positive-`#EXTINF`
    AUDIO-ONLY segments for an anchor inside the dead zone (the surviving
    audio tail), which the old EXTINF-only check mistook for content — the
    client was handed a video-less session and stalled at loading anyway
    (the session "completed" instantly at the requested anchor, per the
    server logs). The retry now probes the produced segment for video
    packets (`segment_has_video`, with a playlist-only fallback when the
    probe itself fails) so a dead anchor always backs off into real video.
  - SOLO playback maps media time against the session's EFFECTIVE anchor
    too, exactly like party mode (`sessionWindowStart` in the web player):
    before, a solo near-end session whose anchor was backed off still
    displayed `media + requested-start`, so the counter ran past the true
    end of the window ("continues playing at 53:04 of a 52:57 total") even
    though the video had ended. The window anchor now comes from the mint
    response's `start_seconds`, so the seek bar stops at the real content
    end. The client-side near-end cap (`HLS_END_RUNWAY_S`) and the party
    seek cap stay as the first line of defense.
- **Revocation latency.** A revoked member is cut from room control
  (control POST), reconnects (SSE connect gate), and segments (per-user
  serving-gate window) promptly; the sweep evicts their seat within one
  recheck window + one sweep cadence (~45 s worst case: 30 s
  `PARTY_ENTITLEMENT_RECHECK` + 15 s sweep tick), DB blips excepted (a
  transient failure never evicts, and the seat is re-probed on the next
  sweep).
- **PIN overrides do not lift a shared room's ceiling.** Membership,
  control, connect, and the sweep all enforce the member's STORED
  admin/rating row — the same durable rule Start applies before minting. A
  PIN override lifts only the session that entered it (solo viewing); a room
  is shared across devices, so it cannot rely on any one session's override.
  An override-lifted user who wants a party for an item above their stored
  ceiling must raise the durable rating instead.
- **A paused room is foreground UI even for a still-loading member** (round
  8). The "X paused — Resume together" card is ROOM state; a member who is
  mid re-anchor after a near-end seek (or a live join) sees it instead of a
  loading spinner — a paused room cannot make progress until someone resumes,
  so the spinner would be a dead end. Loading/error/resume-dialog states for
  a PLAYING room keep their usual overlays.
- **The lobby's "ended" screen is only for a definitive gone.** A detail
  fetch that fails transiently (network/5xx) shows a retryable server-error
  state, never the terminal "this session ended" view — a momentary failure
  used to read as the room ending (a dead screen that a refresh "fixed").
  Only a 404/403 is terminal, and it still beats a stale cached row.
- **The nav dropdown refetches on open.** A just-created room's row can be a
  beat stale (the presence-event refetch runs before the creator's seat
  arms, so it shows 0 watching for a second); opening the indicator refetches
  the list so the count is live at read time. The underlying semantics stay:
  counts are CONNECTED seats — a creator mid-navigation is genuinely not
  watching yet.
- **Room limits are bounded for abuse, generous for families.** The registry
  is capped at 64 rooms, one user may hold seats in at most
  `PARTY_MAX_ACTIVE_ROOMS_PER_USER` (3) parties at once (create enforces it
  under the registry write lock; join best-effort — a 409
  `TooManyActiveParties` tells the client to finish or leave one first), and
  a single seat may open at most `PARTY_MAX_CONNECTIONS_PER_SEAT` (8)
  party-SSE connections (excess connects are refused) — a scripted client
  must not be able to fill the registry or multiply every room's broadcast
  fan-out. Real usage (one or two simultaneous watch-parties) never
  approaches these.
- **Presence events are cross-grant but identity-minimal (gauntlet M4/S5).**
  `party.created`/`party.ended` ride the viewer-scoped `/api/v1/events`
  feed with party id / state only — never the item id — visible to every
  authenticated client regardless of library grant. The grant-filtered REST
  list (`list`/`get`/`join`/…) remains the only source of item identity, so
  the event cannot become a hidden-item oracle. The 404 bodies are uniform
  (`"party not found"`) across "no such room" and "room exists on an item
  you cannot see", so the REST surface never doubles as an existence oracle
  either.
