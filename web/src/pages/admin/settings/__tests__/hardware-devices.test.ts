import { describe, expect, it } from "vitest";
import { strings } from "@/lib/strings";
import {
  AUTO_DETECT_OPTION,
  hardwareDriverOptions,
  hardwareDriverToggleKey,
  isHardwareDriverKey,
  mechanismLabel,
  parseHardwareDevices,
  type HardwareDevice,
} from "@/pages/admin/settings/hardware-devices";

const DEVICES: HardwareDevice[] = [
  { id: "nvenc:0", name: "NVIDIA GeForce RTX 3060", mechanism: "nvenc", index: 0, available: true },
  { id: "vaapi:1", name: "AMD GPU (renderD129)", mechanism: "vaapi", index: 1, available: true },
  { id: "nvenc:1", name: "NVIDIA GeForce GTX 1050", mechanism: "nvenc", index: 1, available: false },
];

describe("parseHardwareDevices", () => {
  it("narrows a well-formed snapshot value to the device list", () => {
    const parsed = parseHardwareDevices([
      { id: "nvenc:0", name: "NVIDIA GeForce RTX 3060", mechanism: "nvenc", index: 0, available: true },
    ]);
    expect(parsed).toEqual([
      { id: "nvenc:0", name: "NVIDIA GeForce RTX 3060", mechanism: "nvenc", index: 0, available: true },
    ]);
  });

  it("returns null for malformed payloads instead of throwing", () => {
    expect(parseHardwareDevices(null)).toBeNull();
    expect(parseHardwareDevices("nvenc:0")).toBeNull();
    expect(parseHardwareDevices([{ id: "nvenc:0" }])).toBeNull();
    expect(parseHardwareDevices([{ id: "nvenc:0", name: 3, mechanism: "nvenc", index: 0, available: true }])).toBeNull();
  });
});

describe("mechanismLabel", () => {
  it("maps known mechanisms to display names and passes unknowns through", () => {
    expect(mechanismLabel("nvenc")).toBe("NVENC");
    expect(mechanismLabel("vaapi")).toBe("VAAPI");
    expect(mechanismLabel("videotoolbox")).toBe("VideoToolbox");
    expect(mechanismLabel("future-accel")).toBe("future-accel");
  });
});

describe("hardwareDriverOptions", () => {
  it("lists auto-detect first, then every detected device with availability", () => {
    const options = hardwareDriverOptions(DEVICES, "none");
    expect(options[0]).toEqual(AUTO_DETECT_OPTION);
    expect(options).toContainEqual({
      value: "nvenc:0",
      label: `NVIDIA GeForce RTX 3060 (NVENC) · ${strings.settings.settings.hardwareAvailable}`,
    });
    expect(options).toContainEqual({
      value: "nvenc:1",
      label: `NVIDIA GeForce GTX 1050 (NVENC) · ${strings.settings.settings.hardwareUnavailable}`,
    });
  });

  it("appends the current value when it isn't detected so the select never blanks", () => {
    const options = hardwareDriverOptions(DEVICES, "qsv:2");
    expect(options.some((option) => option.value === "qsv:2")).toBe(true);
  });

  it("does not duplicate auto-detect when the current value is none", () => {
    const options = hardwareDriverOptions(DEVICES, "none");
    expect(options.filter((option) => option.value === "none")).toHaveLength(1);
  });
});

describe("hardware key helpers", () => {
  it("recognizes the driver keys and pairs them with their toggle", () => {
    expect(isHardwareDriverKey("hardware.encoding.device")).toBe(true);
    expect(isHardwareDriverKey("hardware.decoding.device")).toBe(true);
    expect(isHardwareDriverKey("hardware.encoding.enabled")).toBe(false);
    expect(isHardwareDriverKey("server.name")).toBe(false);

    expect(hardwareDriverToggleKey("hardware.encoding.device")).toBe("hardware.encoding.enabled");
    expect(hardwareDriverToggleKey("hardware.decoding.device")).toBe("hardware.decoding.enabled");
    expect(hardwareDriverToggleKey("hardware.encoding.enabled")).toBeNull();
  });
});
