/** A subtitle track as presented in the settings drawer — mapped from the API
 *  track list by the page. Unlike the resolver (which only ever selects a
 *  servable track), the list keeps unservable bitmap tracks so the UI can be
 *  honest about why they can't be shown. */
export interface SubtitleTrackOption {
  id: string;
  /** Primary human-readable label (language name, or a raw/default fallback). */
  label: string;
  /** Human-readable language name ("English"); empty when unknown. */
  languageName: string;
  /** Raw ISO 639 code ("en"); empty when unknown. */
  language: string;
  /** Secondary line — the track/release file name when the server reports one. */
  detail?: string | null;
  forced: boolean;
  /** False for bitmap formats the server can't convert to WebVTT — the row is
   *  rendered disabled. */
  servable: boolean;
  /** SDH/CC track — gets a distinct badge. */
  hearingImpaired: boolean;
}

/** A selectable audio track. The HLS ladder muxes a single shared audio
 *  stream into every rendition, so the list is empty today; the tab stays
 *  for the day the master playlist carries audio renditions. */
export interface AudioTrackOption {
  id: string;
  label: string;
  channels: string;
}
