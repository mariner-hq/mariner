import type { components } from "@/types/api";

type Snapshot = components["schemas"]["PlaybackSyncResponse"];
type Command = components["schemas"]["PlaybackSyncRequest"];
export interface PositionSample {
  positionSeconds: number;
  durationSeconds: number;
}

// randomUUID is unavailable on plain HTTP LAN origins.
function mutationId() {
  if (window.isSecureContext) return crypto.randomUUID();
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (digit) => {
    const value = crypto.getRandomValues(new Uint8Array(1))[0];
    return (digit === "x" ? value & 15 : (value & 3) | 8).toString(16);
  });
}

/** One launch owns one revision chain. Only its own acknowledgements may
 * advance it. The pending sample isn't a command until the prior one settles. */
export function playbackWriter(
  initial: Snapshot,
  send: (body: Command) => Promise<Snapshot | undefined>,
  changed: () => void,
) {
  let revision = initial.revision;
  let replay = initial.state?.completed === true;
  let completed = false;
  let started = false;
  let fenced = false;
  let busy = false;
  let generation = 0;
  let commandGeneration = 0;
  // One fixed boundary slot in addition to the in-flight command and latest
  // sample. A queued end must settle before the next viewing can start.
  let boundary: { sample: PositionSample; generation: number } | undefined;
  let pending: PositionSample | undefined;
  let uncertain: Command | undefined;

  function nextCommand(): Command | undefined {
    if (uncertain) return uncertain;
    const sample = boundary?.sample ?? pending;
    if (!sample) return;
    const body: Command = {
      intent: replay ? "replay" : "progress",
      mutation_id: mutationId(),
      base_revision: revision,
      position_seconds: sample.positionSeconds,
      duration_seconds: sample.durationSeconds,
    };
    commandGeneration = boundary?.generation ?? generation;
    if (boundary) boundary = undefined;
    else pending = undefined;
    uncertain = body;
    return body;
  }

  async function drain() {
    busy = true;
    try {
      while (!fenced && !completed) {
        const body = nextCommand();
        if (!body) return;
        // A transport failure may mean the server committed. Keep that
        // command ahead of later samples until an unambiguous response.
        const ack = await send(body).catch(() => send(body));
        uncertain = undefined;
        if (!ack || ack.version !== 1 || !ack.transport_read_only) {
          fenced = true;
        } else if (ack.outcome === "below_floor" && ack.revision === revision) {
          continue;
        } else if (
          (ack.outcome === "applied" || ack.outcome === "duplicate") &&
          ack.revision === revision + 1 && ack.state
        ) {
          revision = ack.revision;
          if (ack.state.completed && boundary?.generation === commandGeneration) boundary = undefined;
          // A restart while this command was in flight owns the pending
          // sample. Only the finishing generation's own tail is obsolete.
          replay = ack.state.completed && commandGeneration !== generation;
          completed = ack.state.completed && !replay;
          if (completed) pending = undefined;
        } else {
          fenced = true;
        }
        changed();
      }
    } catch {
      // Another tick, keepalive or online event can retry this identity.
    } finally {
      busy = false;
    }
  }

  return {
    begin: () => { started = true; },
    retry: () => {
      if (uncertain && !busy) void drain();
    },
    restart: (playing: boolean) => {
      if (fenced || (!completed && !uncertain)) return;
      if (pending && !boundary) boundary = { sample: pending, generation };
      generation++;
      pending = undefined;
      if (completed) replay = true;
      completed = false;
      started = playing;
    },
    mutate: (sample: PositionSample) => {
      if (fenced || completed || ((replay || generation > 0) && !started) || !(sample.durationSeconds > 0) ||
          !(sample.positionSeconds > 0)) return;
      pending = sample;
      if (!busy) void drain();
    },
  };
}
