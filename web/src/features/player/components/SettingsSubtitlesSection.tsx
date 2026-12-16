import { useEffect, useId, useState } from "react";
import { Check, ChevronDown, Info } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Tooltip } from "@/components/ui/Tooltip";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { SubtitleStyle } from "@/features/player/hooks/use-player";
import type { SubtitleTrackOption } from "@/features/player/lib/settings-options";

export interface SettingsSubtitlesSectionProps {
  subtitleTracks: SubtitleTrackOption[];
  activeSubtitle: string | null;
  onSubtitleChange: (id: string | null) => void;
  /** Manual subtitle sync offset in seconds (positive = subtitles early). */
  subtitleOffset: number;
  onSubtitleOffsetChange: (seconds: number) => void;
  subtitleStyle: SubtitleStyle;
  onSubtitleStyleChange: (style: SubtitleStyle) => void;
  /** Party-only: the room's shared burned-in bitmap track, when active. */
  sharedBurnTrackId?: string | null;
  /** Party-only: explicit control to clear the shared burn-in track. */
  onClearSharedBurn?: () => void;
}

function StyleGroup({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: { id: string; label: string }[];
  value: string;
  onChange: (id: string) => void;
}) {
  return (
    <div>
      <p className="mb-1 text-xs uppercase tracking-wider text-on-surface-variant">{label}</p>
      <div className="flex flex-wrap gap-1">
        {options.map((option) => (
          <button
            key={option.id}
            type="button"
            onClick={() => onChange(option.id)}
            className={cn(
              "rounded-lg px-2.5 py-1 text-xs transition-colors",
              value === option.id
                ? "bg-secondary-container text-on-secondary-container"
                : "text-on-surface hover:bg-surface-container",
            )}
          >
            {option.label}
          </button>
        ))}
      </div>
    </div>
  );
}

function SubtitleTrackRow({
  track,
  selected,
  onSelect,
}: {
  track: SubtitleTrackOption;
  selected: boolean;
  onSelect: () => void;
}) {
  const secondary =
    track.servable || track.burnable
      ? (track.detail ??
        (track.language && track.label !== track.language ? track.language : null))
      : strings.player.subtitleNotSupported;
  return (
    <li>
      <button
        type="button"
        onClick={onSelect}
        disabled={!track.selectable}
        aria-pressed={selected}
        className={cn(
          "flex w-full items-center justify-between gap-2 rounded-lg px-3 py-2.5 text-start text-sm transition-colors",
          selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
          !track.selectable && "cursor-not-allowed opacity-50 hover:bg-transparent",
        )}
      >
        <span className="flex min-w-0 items-center gap-2">
          <span className="flex min-w-0 flex-col">
            <span className="flex min-w-0 items-center gap-2">
              <span className="truncate">{track.label}</span>
              {track.forced && <Badge variant="muted">{strings.player.forced}</Badge>}
              {track.hearingImpaired && <Badge variant="muted">{strings.player.sdh}</Badge>}
            </span>
            {secondary && (
              <span className="truncate text-xs text-on-surface-variant">{secondary}</span>
            )}
          </span>
        </span>
        {selected && <Check className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />}
      </button>
    </li>
  );
}

function SubtitleGroup({
  title,
  open,
  onToggle,
  tooltip,
  tracks,
  activeSubtitle,
  onSubtitleChange,
}: {
  title: string;
  open: boolean;
  onToggle: () => void;
  tooltip?: string;
  tracks: SubtitleTrackOption[];
  activeSubtitle: string | null;
  onSubtitleChange: (id: string | null) => void;
}) {
  const listId = useId();
  return (
    <div>
      <div className="flex items-center gap-1">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={listId}
          onClick={onToggle}
          className="flex flex-1 items-center gap-2 rounded-lg px-3 py-2 text-start text-xs font-semibold uppercase tracking-wider text-on-surface-variant transition-colors hover:bg-surface-container"
        >
          <ChevronDown
            className={cn("h-4 w-4 shrink-0 transition-transform", !open && "-rotate-90 rtl:rotate-90")}
            aria-hidden="true"
          />
          <span>{title}</span>
        </button>
        {tooltip && (
          <Tooltip content={tooltip}>
            <button
              type="button"
              aria-label={`${strings.common.moreInfo}: ${title}`}
              className="rounded-lg p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container"
            >
              <Info className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
      </div>
      <ul id={listId} hidden={!open} className={cn("mt-1 space-y-1", !open && "hidden")}>
        {tracks.map((track) => (
          <SubtitleTrackRow
            key={track.id}
            track={track}
            selected={track.id === activeSubtitle}
            onSelect={() => onSubtitleChange(track.id)}
          />
        ))}
      </ul>
    </div>
  );
}

/** Subtitles tab: Off, collapsible text/image track lists, sync offset, and style
 *  pickers. Sync and style hide for tracks-less items since there is nothing to display. */
export function SettingsSubtitlesSection({
  subtitleTracks,
  activeSubtitle,
  onSubtitleChange,
  subtitleOffset,
  onSubtitleOffsetChange,
  subtitleStyle,
  onSubtitleStyleChange,
  sharedBurnTrackId = null,
  onClearSharedBurn,
}: SettingsSubtitlesSectionProps) {
  const textTracks = subtitleTracks.filter((track) => track.servable);
  const imageTracks = subtitleTracks.filter((track) => !track.servable);
  const [openGroups, setOpenGroups] = useState<{ text: boolean; image: boolean }>(() => {
    const activeTrack = subtitleTracks.find((track) => track.id === activeSubtitle);
    const activeGroup = activeTrack ? (activeTrack.servable ? "text" : "image") : null;
    return {
      text: activeGroup === "text" || (activeGroup === null && textTracks.length > 0),
      image:
        activeGroup === "image" ||
        (activeGroup === null && textTracks.length === 0 && imageTracks.length > 0),
    };
  });

  useEffect(() => {
    const activeTrack = subtitleTracks.find((track) => track.id === activeSubtitle);
    if (!activeTrack) return;
    const group = activeTrack.servable ? "text" : "image";
    setOpenGroups((previous) =>
      previous[group] ? previous : { ...previous, [group]: true },
    );
  }, [activeSubtitle, subtitleTracks]);

  const toggleGroup = (group: "text" | "image") =>
    setOpenGroups((previous) => ({ ...previous, [group]: !previous[group] }));

  return (
    <section aria-label={strings.player.subtitles}>
      {subtitleTracks.length === 0 ? (
        <p className="text-sm text-on-surface-variant">{strings.player.noSubtitles}</p>
      ) : (
        <div className="space-y-1">
          <button
            type="button"
            onClick={() => onSubtitleChange(null)}
            aria-pressed={activeSubtitle === null}
            className={cn(
              "flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-start text-sm transition-colors",
              activeSubtitle === null ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
            )}
          >
            <span>{strings.player.off}</span>
            {activeSubtitle === null && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
          </button>
          {textTracks.length > 0 && (
            <SubtitleGroup
              title={strings.player.subtitleTextGroup}
              open={openGroups.text}
              onToggle={() => toggleGroup("text")}
              tracks={textTracks}
              activeSubtitle={activeSubtitle}
              onSubtitleChange={onSubtitleChange}
            />
          )}
          {imageTracks.length > 0 && (
            <SubtitleGroup
              title={strings.player.subtitleImageGroup}
              open={openGroups.image}
              onToggle={() => toggleGroup("image")}
              tooltip={strings.player.subtitleImageHint}
              tracks={imageTracks}
              activeSubtitle={activeSubtitle}
              onSubtitleChange={onSubtitleChange}
            />
          )}
          {sharedBurnTrackId && onClearSharedBurn && (
            <button
              type="button"
              onClick={onClearSharedBurn}
              className="mt-1 w-full rounded-lg border border-outline-variant/40 px-3 py-2 text-xs font-medium text-on-surface-variant transition-colors hover:bg-surface-container"
            >
              {strings.player.subtitleClearSharedBurn}
            </button>
          )}
        </div>
      )}

      {subtitleTracks.length > 0 && (
        <>
          <div className="mt-4 flex items-center justify-between rounded-lg border border-outline-variant/40 bg-surface-container p-3">
            <div className="min-w-0">
              <p className="text-sm font-medium text-on-surface">{strings.player.subtitleSync}</p>
              <p className="truncate text-xs text-on-surface-variant">
                {strings.player.subtitleSyncHint(strings.player.subtitleOffsetLabel(subtitleOffset))}
              </p>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                aria-label={strings.player.subtitleSyncLater}
                onClick={() => onSubtitleOffsetChange(subtitleOffset - 0.5)}
                className="rounded-lg px-2.5 py-1 text-sm text-on-surface transition-colors hover:bg-surface-variant/50"
              >
                −
              </button>
              <span className="w-12 text-center text-numeral-data text-on-surface-variant">
                {strings.player.subtitleOffsetLabel(subtitleOffset)}
              </span>
              <button
                type="button"
                aria-label={strings.player.subtitleSyncEarlier}
                onClick={() => onSubtitleOffsetChange(subtitleOffset + 0.5)}
                className="rounded-lg px-2.5 py-1 text-sm text-on-surface transition-colors hover:bg-surface-variant/50"
              >
                +
              </button>
              <button
                type="button"
                aria-label={strings.player.subtitleSyncReset}
                onClick={() => onSubtitleOffsetChange(0)}
                disabled={subtitleOffset === 0}
                className="ms-1 rounded-lg px-2 py-1 text-xs text-on-surface-variant transition-colors hover:bg-surface-variant/50 disabled:opacity-40"
              >
                {strings.player.subtitleSyncReset}
              </button>
            </div>
          </div>

          <div className="mt-3 space-y-3 rounded-lg border border-outline-variant/40 bg-surface-container p-3">
            <p className="text-sm font-medium text-on-surface">{strings.player.subtitleStyle}</p>
            <StyleGroup
              label={strings.player.subtitleSize}
              value={subtitleStyle.size}
              onChange={(id) => onSubtitleStyleChange({ ...subtitleStyle, size: id as SubtitleStyle["size"] })}
              options={[
                { id: "sm", label: strings.player.subtitleSizeSmall },
                { id: "md", label: strings.player.subtitleSizeMedium },
                { id: "lg", label: strings.player.subtitleSizeLarge },
              ]}
            />
            <StyleGroup
              label={strings.player.subtitleColor}
              value={subtitleStyle.color}
              onChange={(id) => onSubtitleStyleChange({ ...subtitleStyle, color: id as SubtitleStyle["color"] })}
              options={[
                { id: "white", label: strings.player.subtitleColorWhite },
                { id: "yellow", label: strings.player.subtitleColorYellow },
              ]}
            />
            <StyleGroup
              label={strings.player.subtitleBackground}
              value={subtitleStyle.background}
              onChange={(id) =>
                onSubtitleStyleChange({ ...subtitleStyle, background: id as SubtitleStyle["background"] })
              }
              options={[
                { id: "translucent", label: strings.player.subtitleBackgroundTranslucent },
                { id: "solid", label: strings.player.subtitleBackgroundSolid },
                { id: "none", label: strings.player.subtitleBackgroundNone },
              ]}
            />
            <StyleGroup
              label={strings.player.subtitlePosition}
              value={subtitleStyle.position}
              onChange={(id) =>
                onSubtitleStyleChange({ ...subtitleStyle, position: id as SubtitleStyle["position"] })
              }
              options={[
                { id: "low", label: strings.player.subtitlePositionLow },
                { id: "high", label: strings.player.subtitlePositionHigh },
              ]}
            />
          </div>
        </>
      )}
    </section>
  );
}
