/**
 * Remux-target classification.
 *
 * This mirrors the server's `TranscodeService::can_remux` decision
 * (`crates/core/src/services/media/transcode.rs` +
 * `crates/media/src/transcode.rs`): a remux is possible only when the source
 * container is remuxable but not mp4/mov, the source video codec is in the
 * remux whitelist, and the (video, audio) pair can ride in an MP4.
 *
 * The harness asks for `container=mp4` + the source's exact codecs, which
 * makes `can_direct_play` false (container mismatch) and `can_remux` true —
 * i.e. it deterministically targets the remux path instead of guessing.
 */

export const REMUXABLE_SOURCE_CONTAINERS = ['matroska', 'webm', 'avi', 'flv'];
export const REMUXABLE_VIDEO_CODECS = ['h264', 'hevc', 'av1', 'vp9'];

/**
 * @param {string} video
 * @param {string | null} audio
 */
export function remuxablePair(video, audio) {
  const v = String(video).toLowerCase();
  if (audio === null || audio === undefined) return true;
  const a = String(audio).toLowerCase();
  return (
    (v === 'h264' && (a === 'aac' || a === 'mp3')) ||
    (v === 'hevc' && a === 'aac') ||
    ((v === 'av1' || v === 'vp9') && a === 'opus')
  );
}

/**
 * @param {{ container?: string | null, video_codec?: string | null, audio_codec?: string | null } | null | undefined} tech
 * @returns {{ container: string, videoCodec: string, audioCodec: string | null } | null}
 */
export function remuxProfileFor(tech) {
  if (!tech) return null;

  const tokens = String(tech.container ?? '')
    .toLowerCase()
    .split(',')
    .map((token) => token.trim())
    .filter(Boolean);
  if (tokens.length === 0) return null;
  if (tokens.some((token) => token === 'mp4' || token === 'mov')) return null;
  if (!tokens.some((token) => REMUXABLE_SOURCE_CONTAINERS.includes(token))) {
    return null;
  }

  const video = String(tech.video_codec ?? '').toLowerCase();
  if (!REMUXABLE_VIDEO_CODECS.includes(video)) return null;

  const audio = tech.audio_codec ? String(tech.audio_codec).toLowerCase() : null;
  if (!remuxablePair(video, audio)) return null;

  return { container: 'mp4', videoCodec: video, audioCodec: audio };
}

/** Serialize a remux profile into stream query parameters. */
export function remuxQuery(profile) {
  const query = new URLSearchParams({ container: profile.container });
  query.set('video_codec', profile.videoCodec);
  if (profile.audioCodec) query.set('audio_codec', profile.audioCodec);
  return query;
}
