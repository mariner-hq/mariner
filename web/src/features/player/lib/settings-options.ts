/** A selectable subtitle track — mapped from the API track list by the page. */
export interface SubtitleTrackOption {
  id: string;
  label: string;
  language: string;
  forced: boolean;
}

/** A selectable audio track. The HLS ladder muxes a single shared audio
 *  stream into every rendition, so the list is empty today; the tab stays
 *  for the day the master playlist carries audio renditions. */
export interface AudioTrackOption {
  id: string;
  label: string;
  channels: string;
}
