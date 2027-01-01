import type { components } from "@/types/api";
import { mutationId } from "@/lib/playback-sync";

type Snapshot = components["schemas"]["PlaybackSyncResponse"];
type Command = Extract<components["schemas"]["PlaybackSyncRequest"], { intent: "progress" | "replay" }>;
const MAX_BOUNDARIES = 16;
export interface PositionSample {
  positionSeconds: number;
  durationSeconds: number;
  /** Local queue metadata only. The server still decides completion. */
  naturalEnd?: true;
}

/** One launch owns one revision chain. Only its own acknowledgements may
 * advance it. The pending sample isn't a command until the prior one settles. */
export function playbackWriter(
  initial: Snapshot,
  send: (body: Command) => Promise<Snapshot | undefined>,
  changed: (snapshot: Snapshot) => void,
  events?: { overflow: () => void; settled: () => void; failed?: () => void },
) {
  let revision = initial.revision;
  let launch = initial.launch_id;
  let exactOnly = false;
  let retired = false;
  let failureReported = false;
  function reportFailure() {
    if (!retired && !failureReported) events?.failed?.();
    failureReported = true;
  }
  let renewal: Promise<void> | undefined;
  type Checkpoint = { sample: PositionSample; generation: number };
  let resumedSample: Checkpoint | undefined;
  let resumedOffline = false;
  let replay = initial.state?.completed === true;
  let completed = false;
  let started = false;
  let fenced = false;
  // Retirement may happen across either await, even inside the drain loop.
  const isFenced = () => fenced;
  let running: Promise<void> | undefined;
  let reconnectRequested = false;
  let saturated = false;
  let generation = 0;
  let renewalGeneration = 0;
  let commandGeneration = 0;
  // Only coalesce within a viewing. Preserve each prior viewing's final
  // sample until its acknowledgement decides the next command's intent.
  const boundaries: Checkpoint[] = [];
  // Keep new viewings separate while the preceding pause is still draining.
  const resumedBoundaries: typeof boundaries = [];
  let pending: Checkpoint | undefined;
  let uncertain: Command | undefined;
  const hasQueuedWork = () => !fenced && Boolean(uncertain || pending || boundaries.length);

  function nextCommand(): Command | undefined {
    if (uncertain) return uncertain;
    const boundary = boundaries.shift();
    const checkpoint = boundary ?? pending;
    if (!checkpoint) return;
    const { sample } = checkpoint;
    const body: Command = {
      intent: replay ? "replay" : "progress",
      mutation_id: mutationId(),
      ...(launch && !exactOnly ? { launch_id: launch } : {}),
      base_revision: revision,
      position_seconds: sample.positionSeconds,
      duration_seconds: sample.durationSeconds,
    };
    commandGeneration = checkpoint.generation;
    if (!boundary) pending = undefined;
    uncertain = body;
    return body;
  }

  async function deliver(body: Command) {
    let automaticRetry = true;
    for (;;) {
      try {
        return await send(body);
      } catch (error) {
        if (fenced) return;
        if (automaticRetry) {
          automaticRetry = false;
        } else if (reconnectRequested) {
          // Coalesce online events during a send. A closed item has no
          // future tick, so spend the latch only after both attempts fail.
          reconnectRequested = false;
        } else {
          throw error;
        }
      }
    }
  }

  async function drain() {
    try {
      while (!fenced && !completed) {
        const body = nextCommand();
        if (!body) return;
        // A transport failure may mean the server committed. Keep that
        // command ahead of later samples until an unambiguous response.
        const ack = await deliver(body);
        reconnectRequested = false;
        if (isFenced()) return;
        uncertain = undefined;
        if (!ack || ack.version !== 1 || !ack.transport_read_only) {
          fenced = true;
        } else if (ack.outcome === "below_floor" && (ack.revision === revision || (body.launch_id && ack.revision > revision))) {
          // A pending start may still overtake an older online writer. Keep
          // its original base until an eligible save actually commits.
          continue;
        } else if (
          (ack.outcome === "applied" || ack.outcome === "duplicate") &&
          (ack.revision === revision + 1 || (body.launch_id && ack.revision > revision)) && ack.state
        ) {
          revision = ack.revision;
          if (ack.state.completed) {
            if (pending?.generation === commandGeneration) pending = undefined;
            if (resumedSample?.generation === commandGeneration) resumedSample = undefined;
            for (const queue of [boundaries, resumedBoundaries]) {
              while (queue[0]?.generation === commandGeneration) queue.shift();
            }
          }
          // A restart while this command was in flight owns the pending
          // sample. Only the finishing generation's own tail is obsolete.
          replay = ack.state.completed && commandGeneration !== generation;
          completed = ack.state.completed && !replay;
        } else {
          fenced = true;
        }
        if (fenced) reportFailure();
        else failureReported = false;
        if (ack) changed(ack);
      }
    } catch {
      // Another tick, keepalive or online event can retry this identity.
      reportFailure();
    } finally {
      running = undefined;
      if (!renewal && (!uncertain || fenced)) events?.settled();
    }
  }

  function retry() {
    if (renewal) return renewal;
    if (!running && hasQueuedWork()) running = drain();
    return running ?? Promise.resolve();
  }

  return {
    begin: () => { started = true; },
    resume(discover: () => Promise<Snapshot>) {
      if (retired || !launch || saturated || !navigator.onLine) return;
      // Start discovery at the click, independently of media attachment.
      // Finish the preceding pause save before adopting the new base.
      if (!renewal) renewalGeneration = generation;
      const request = discover().catch(() => undefined);
      const previous = retry();
      const task = Promise.all([request, previous]).then(([fresh]) => {
        if (retired || renewal !== task) return;
        renewal = undefined;
        // A launch registered before the preceding save commits is tied to
        // its older base. Keep the acknowledged owner and replay intent together.
        const confirmedBase = resumedOffline ? fresh?.revision === revision : true;
        if (fresh?.launch_id && confirmedBase && fresh.revision >= revision && (fenced || !uncertain)) {
          // A remote completion covers the old viewing, never an explicit
          // restart made while discovery was in flight.
          const restarted = generation > renewalGeneration;
          const continuingReplay = replay && fresh.revision === revision;
          if (fresh.state?.completed && !continuingReplay && resumedBoundaries[0]?.generation === renewalGeneration) {
            resumedBoundaries.shift();
          }
          replay = fresh.state?.completed === true && (restarted || continuingReplay);
          completed = fresh.state?.completed === true && !replay;
          launch = fresh.launch_id;
          exactOnly = resumedOffline || !navigator.onLine;
          revision = fresh.revision;
          fenced = false;
          boundaries.length = 0;
          pending = uncertain = undefined;
        }
        if (!fenced && !completed) {
          boundaries.push(...resumedBoundaries);
          if (resumedSample) pending = resumedSample;
        }
        resumedBoundaries.length = 0;
        resumedOffline = false;
        resumedSample = undefined;
        if (hasQueuedWork()) return retry();
        events?.settled();
      });
      renewal = task;
    },
    retry,
    reconnect: () => {
      if (running) reconnectRequested = true;
      else void retry();
    },
    retire: () => { retired = fenced = true; },
    outstanding: () => Boolean(renewal) || hasQueuedWork(),
    restart: (playing: boolean) => {
      if (saturated || (fenced && !renewal)) return;
      if (!renewal && !completed && !uncertain && !pending) return;
      // The old writer may still have a finish behind an ambiguous command.
      // Seal both tails before the new viewing can replace either of them.
      const count = boundaries.length + resumedBoundaries.length + Number(!!pending) + Number(!!resumedSample);
      if (count > MAX_BOUNDARIES) {
        saturated = true;
        events?.overflow();
        return;
      }
      if (pending) boundaries.push(pending);
      if (resumedSample) resumedBoundaries.push(resumedSample);
      generation++;
      pending = resumedSample = undefined;
      if (completed) replay = true;
      completed = false;
      started = playing;
    },
    mutate: (sample: PositionSample) => {
      // Offline samples cannot use launch priority to cross a newer revision.
      // Keep any already-dispatched command immutable for receipt matching.
      if (!navigator.onLine) exactOnly = true;
      // Replacement can emit a pause at zero before the new video plays.
      // A real zero is eligible only after this viewing actually starts.
      if (retired || saturated || completed || ((replay || generation > 0 || sample.positionSeconds === 0) && !started) ||
          !Number.isFinite(sample.durationSeconds) || sample.durationSeconds <= 0 ||
          !Number.isFinite(sample.positionSeconds) || sample.positionSeconds < 0) return;
      // Pause, close and teardown may report an older clock after ended.
      // Restart moves these tails to the prior generation's boundaries.
      // A late sample can still retry a failed send without replacing the end.
      if (pending?.sample.naturalEnd || resumedSample?.sample.naturalEnd) {
        void retry();
        return;
      }
      if (renewal) {
        if (!navigator.onLine) resumedOffline = true;
        resumedSample = { sample, generation };
        return;
      }
      if (fenced) return;
      pending = { sample, generation };
      void retry();
    },
  };
}
