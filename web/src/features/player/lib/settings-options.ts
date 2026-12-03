/** A subtitle track as presented in the settings drawer, mapped from the API
 *  track list. Unlike the resolver it keeps unservable bitmap tracks so the UI
 *  can be honest about why they can't be shown. */
export interface SubtitleTrackOption {
  id: string;
  label: string;
  languageName: string;
  language: string;
  detail?: string | null;
  forced: boolean;
  /** False for bitmap formats the server can't convert to WebVTT — the row is
   *  rendered disabled. */
  servable: boolean;
  hearingImpaired: boolean;
}

/** A selectable audio track. The HLS ladder muxes a single shared audio stream
 *  into every rendition, so the list is empty today; the tab stays for the day
 *  the master playlist carries audio renditions. */
export interface AudioTrackOption {
  id: string;
  label: string;
  channels: string;
}
