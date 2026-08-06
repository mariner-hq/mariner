# 00 — Design Context (read this first)

One shared identity so every prompt stays consistent. All sketches assume
these defaults unless a prompt says otherwise — do not re-describe them per
prompt.

## Mariner in one paragraph

A **self-hosted media server** (movies, TV shows, music, home videos) built
in Rust. Point it at your media folders; it scans, fetches posters and
metadata, and streams to any screen — home network or anywhere, no vendor
login, no subscription, no paywall ever. Users of Jellyfin/Plex should feel
instantly at home, but the tone is warmer and more personal. It's a legacy
project ("Your media. Your server. Your rules, forever."), funded by
donations, never by gating features.

## Who uses it

| Persona | Sees |
|---|---|
| **Admin** (the server owner) | Everything: libraries, users, webhooks, shares, settings |
| **Standard user** (family/household) | Browse, search, play, collections, requests — no admin |
| **Kid** (parental controls) | Restricted catalog, simplified home, PIN gate for over-limit content |
| **Guest** (share link, no account) | A single token-scoped page: one item or one library, play only |

## Creative direction (proposed)

- **Dark-first, cinematic, calm.** Deep ocean navy backgrounds, soft foam
  whites, one restrained accent (warm amber or sea-glass). Think premium
  night-time viewing, not corporate dashboards, not gamer neon.
- **Poster-forward.** Artwork is the hero: portrait poster cards in
  horizontal rows, hero backdrops on detail pages. Missing art gets a quiet,
  tasteful placeholder (a simple wave/compass motif — no invented logo).
- **Approachable.** Plain language everywhere ("We matched this automatically",
  not "needs_review"). Errors explain and offer a next step.
- **Familiar media-server layout** (Plex/Jellyfin-like) so migration feels
  effortless — the *feel* is familiar, the *craft* is ours.

## Global patterns to keep consistent

- **Dark theme is the default**; light theme is a later variant, never
  designed first.
- **Chrome:** slim top bar (logo, search, activity bell, profile avatar) +
  left rail on desktop; bottom nav on mobile.
- **Cards:** rounded corners, soft shadows, hover reveals quick actions
  (play, favorite, menu).
- **Continue-watching** cards carry a slim progress bar.
- **Loading** = skeleton poster cards (never spinners in grids).
- **Empty states** are friendly, illustrated, and actionable.
- **Errors** are plain-language with a retry/next step.
- **Avatars** (not initials-only) for profiles; display names over usernames
  where possible.
- **Responsive:** every desktop screen has a tablet and mobile variant —
  generate them from the same prompt with a different viewport descriptor.

## How to use the prompts

Each prompt is written to be pasted into Google Stitch as-is: it describes
the frame (view, regions, mood) without pinning typography or pixel specs.
Append a viewport when you need a variant: *"mobile portrait view",
"tablet", "4K TV screen"*. When a prompt lists variants, generate them
separately rather than cramming them into one frame.
