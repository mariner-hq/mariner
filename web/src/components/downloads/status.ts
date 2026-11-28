/** Badge tone per download state — shared by the user manager and the admin
 *  storage table so both read the same: in-progress is neutral, success is
 *  the positive accent, failures are destructive. */
export type DownloadStatusTone =
  | "muted"
  | "accent"
  | "warning"
  | "destructive"
  | "outline"
  | "default";

export const DOWNLOAD_STATUS_TONE: Record<string, DownloadStatusTone> = {
  queued: "outline",
  waiting: "outline",
  preparing: "default",
  ready: "accent",
  failed: "destructive",
  cancelled: "muted",
};
