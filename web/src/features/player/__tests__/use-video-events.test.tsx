import { describe, expect, it, vi } from "vitest";
import { act, render } from "@testing-library/react";
import { useRef } from "react";
import { useVideoEvents } from "@/features/player/hooks/use-video-events";
import { BASE_LIVE, type LiveState } from "@/features/player/lib/player-utils";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

function Harness({
  nextUp,
  nextUpFetched = true,
  onFinished,
}: {
  nextUp: ItemResponse | null;
  nextUpFetched?: boolean;
  onFinished: () => void;
}) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const liveRef = useRef<LiveState>({ ...BASE_LIVE, nextUp, nextUpFetched });
  const refs = useRef({
    persistPosition: vi.fn(),
    dispatch: vi.fn(),
    volumeRef: { current: 100 },
    mutedRef: { current: false },
    positionRef: { current: 0 },
    totalDurationRef: { current: 0 },
    modeRef: { current: "direct" as const },
    pendingSeekRef: { current: null as number | null },
    autoPlayRef: { current: false },
    setNextUpVisible: vi.fn(),
    seekHoldRef: { current: null as number | null },
    seekHoldUntilRef: { current: 0 },
  }).current;

  useVideoEvents({
    videoRef,
    activeItemId: "item-1",
    persistPosition: refs.persistPosition,
    dispatch: refs.dispatch,
    volumeRef: refs.volumeRef,
    mutedRef: refs.mutedRef,
    positionRef: refs.positionRef,
    liveRef,
    totalDurationRef: refs.totalDurationRef,
    modeRef: refs.modeRef,
    pendingSeekRef: refs.pendingSeekRef,
    autoPlayRef: refs.autoPlayRef,
    setNextUpVisible: refs.setNextUpVisible,
    onFinished,
    seekHoldRef: refs.seekHoldRef,
    seekHoldUntilRef: refs.seekHoldUntilRef,
  });

  return <video ref={videoRef} data-testid="video" />;
}

describe("useVideoEvents ended handling", () => {
  it("invokes the finish action when playback ends with no next episode", () => {
    const onFinished = vi.fn();
    const { getByTestId } = render(<Harness nextUp={null} onFinished={onFinished} />);

    act(() => {
      getByTestId("video").dispatchEvent(new Event("ended"));
    });

    expect(onFinished).toHaveBeenCalledTimes(1);
  });

  it("does not invoke the finish action when a next episode exists", () => {
    const onFinished = vi.fn();
    const { getByTestId } = render(
      <Harness nextUp={{ id: "ep-2" } as ItemResponse} onFinished={onFinished} />,
    );

    act(() => {
      getByTestId("video").dispatchEvent(new Event("ended"));
    });

    expect(onFinished).not.toHaveBeenCalled();
  });

  it("does not route to a finish action while the up-next lookup is still in flight", () => {
    const onFinished = vi.fn();
    const { getByTestId } = render(
      <Harness nextUp={null} nextUpFetched={false} onFinished={onFinished} />,
    );

    act(() => {
      getByTestId("video").dispatchEvent(new Event("ended"));
    });

    expect(onFinished).not.toHaveBeenCalled();
  });
});
