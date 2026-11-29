/**
 * API gaps the harness works around instead of inventing endpoints.
 * Mirrored in `load/README.md`; also written into every summary artifact so
 * a recorded run carries the caveats with it.
 */
export const API_GAPS = Object.freeze([
  'No endpoint lists active HLS/remux sessions or free transcode slots. The harness reads the configured caps from GET /api/v1/settings (admin only) and treats 503 Busy as saturation.',
  'No generic job-enqueue endpoint exists. The job burst uses POST /api/v1/items/{id}/download and observes GET /api/v1/admin/jobs/summary.',
  'GET /api/v1/settings is admin-only, so a standard-user run must set sessionCaps in the config file.',
  'Item listings expose no container/codec fields. Discovery reads GET /api/v1/items/{id}/technical-info for a bounded number of items (discovery.probeItems) to classify remux/HLS targets.',
  'No endpoint reports remux cache state per item; the harness treats a chunked 200 (growing remux) and a 206 (finalized) as expected.',
]);
