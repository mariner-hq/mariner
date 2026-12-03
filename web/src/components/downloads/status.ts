/** Badge tone per download state, shared by the user and admin download tables. */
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
