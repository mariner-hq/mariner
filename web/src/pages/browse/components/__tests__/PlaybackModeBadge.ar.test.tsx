import { fireEvent, render, screen } from "@testing-library/react";
import { afterAll, expect, it, vi } from "vitest";
import { PlaybackModeBadge } from "@/pages/browse/components/PlaybackModeBadge";
import { arStrings } from "@/lib/i18n/ar";

vi.hoisted(() => {
  vi.stubGlobal("__MARINER_LOCALE__", {
    profileLanguage: "ar",
    acceptLanguage: "en",
    serverDefault: "en",
  });
});

afterAll(() => vi.unstubAllGlobals());

it("shows the Arabic playback method and explanation on an English device", () => {
  render(
    <PlaybackModeBadge summary={{
      container: "matroska",
      video_codec: "h264",
      video_pix_fmt: "yuv420p10le",
      audio_codec: "aac",
      created_at: 0,
      updated_at: 0,
    }} />,
  );
  expect(screen.getByText("تحويل الترميز")).toBeInTheDocument();
  fireEvent.focus(screen.getByRole("button", { name: arStrings.common.moreInfo }));
  expect(screen.getByRole("tooltip")).toHaveTextContent(arStrings.player.reasonHighBitDepth);
});
