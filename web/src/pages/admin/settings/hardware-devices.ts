import type { SelectOption } from "@/components/ui/Select";
import { strings } from "@/lib/strings";

/** One detected acceleration device from the `hardware.devices` read-only setting. */
export interface HardwareDevice {
  /** Stable id stored in config: "<mechanism>:<index>" (e.g. "nvenc:0"). */
  id: string;
  mechanism: string;
  /** Device index within the mechanism — resolved by Mariner, never shown. */
  index: number;
  name: string;
  /** Whether the device node currently exists on the host. */
  available: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Narrow the read-only `hardware.devices` snapshot value to a device list,
 *  or null when the shape doesn't match (older server, malformed payload). */
export function parseHardwareDevices(value: unknown): HardwareDevice[] | null {
  if (!Array.isArray(value)) return null;
  const devices: HardwareDevice[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) return null;
    if (
      typeof entry.id !== "string" ||
      typeof entry.mechanism !== "string" ||
      typeof entry.index !== "number" ||
      typeof entry.name !== "string" ||
      typeof entry.available !== "boolean"
    ) {
      return null;
    }
    devices.push({
      id: entry.id,
      mechanism: entry.mechanism,
      index: entry.index,
      name: entry.name,
      available: entry.available,
    });
  }
  return devices;
}

export const MECHANISM_LABELS: Record<string, string> = {
  nvenc: "NVENC",
  vaapi: "VAAPI",
  qsv: "QSV",
  videotoolbox: "VideoToolbox",
  vulkan: "Vulkan",
  v4l2m2m: "V4L2M2M",
};

export function mechanismLabel(mechanism: string): string {
  return MECHANISM_LABELS[mechanism] ?? mechanism;
}

/** The always-present first option: let Mariner pick the best available GPU. */
export const AUTO_DETECT_OPTION: SelectOption = {
  value: "none",
  label: strings.settings.settings.hardwareAutoDetect,
};

/** Dropdown options for one direction: auto-detect first, then each detected
 *  device. A current value missing from the list (e.g. a TOML-set device not
 *  detected right now) is appended so the select never renders blank. */
export function hardwareDriverOptions(devices: HardwareDevice[], current: string): SelectOption[] {
  const options: SelectOption[] = [AUTO_DETECT_OPTION];
  for (const device of devices) {
    const status = device.available
      ? strings.settings.settings.hardwareAvailable
      : strings.settings.settings.hardwareUnavailable;
    options.push({
      value: device.id,
      label: `${device.name} (${mechanismLabel(device.mechanism)}) · ${status}`,
    });
  }
  if (current !== "none" && !options.some((option) => option.value === current)) {
    options.push({ value: current, label: current });
  }
  return options;
}

export function isHardwareDriverKey(key: string): boolean {
  return key === "hardware.encoding.device" || key === "hardware.decoding.device";
}

/** The enabled-toggle key paired with a driver key ("…device" → "…enabled");
 *  the driver row only shows while its toggle is on. */
export function hardwareDriverToggleKey(key: string): string | null {
  if (key === "hardware.encoding.device") return "hardware.encoding.enabled";
  if (key === "hardware.decoding.device") return "hardware.decoding.enabled";
  return null;
}
