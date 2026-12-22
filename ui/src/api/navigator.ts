import { Channel, invoke } from "@tauri-apps/api/core";

/** Mirrors `lcmm_navigator::LinkState`. */
export type LinkState =
  | { state: "waiting_for_game" }
  | { state: "connecting" }
  | { state: "connected"; modVersion: string; gameVersion: number | null }
  | { state: "rejected"; code: string }
  | { state: "discovery_invalid" }
  | { state: "lost" };

/** The bridge's `status` message (docs/contracts/navigator-bridge.md). */
export interface RadarStatus {
  phase: "menu" | "orbit" | "transit" | "landed" | string;
  radarTarget: string | null;
  screenMode:
    | "exclusive_fullscreen"
    | "fullscreen_window"
    | "maximized_window"
    | "windowed"
    | string;
  runInBackground: boolean;
  capture: { width: number; height: number; maxFps: number } | null;
}

export interface FrameMeta {
  seq: number;
  width: number;
  height: number;
  format: string;
  capturedAtMs: number;
}

export type RadarUpdate =
  | { kind: "state"; link: LinkState }
  | { kind: "status"; status: RadarStatus }
  | { kind: "frame"; frame: FrameMeta; jpeg: Uint8Array<ArrayBuffer> };

/** Whether a profile has the in-game companion mod the radar needs. */
export type BridgeStatus =
  "installed" | "missing" | "outdated" | "profile_incomplete" | "unavailable";

export const readNavigatorBridge = (profileId: string) =>
  invoke<BridgeStatus>("navigator_bridge_status", { profileId });

export const installNavigatorBridge = (profileId: string) =>
  invoke<void>("navigator_bridge_install", { profileId });

export const openNavigatorRadar = (profileId: string) =>
  invoke<void>("navigator_open", { profileId });

export const disconnectNavigator = () => invoke<void>("navigator_disconnect");

export function connectNavigator(
  profileId: string,
  onUpdate: (update: RadarUpdate) => void,
) {
  const channel = new Channel<unknown>();
  channel.onmessage = (message) => {
    const bytes = toBytes(message);
    const update = bytes && decodeUpdate(bytes);
    if (update) onUpdate(update);
  };
  return invoke<void>("navigator_connect", { profileId, channel });
}

// Large raw channel messages arrive as ArrayBuffer; small ones may arrive as a byte array.
function toBytes(message: unknown): Uint8Array<ArrayBuffer> | null {
  if (message instanceof ArrayBuffer) return new Uint8Array(message);
  if (ArrayBuffer.isView(message))
    return new Uint8Array(
      message.buffer.slice(
        message.byteOffset,
        message.byteOffset + message.byteLength,
      ) as ArrayBuffer,
    );
  if (Array.isArray(message)) return Uint8Array.from(message as number[]);
  return null;
}

/** A little-endian u32 JSON length, the JSON header, then the JPEG for frames. */
export function decodeUpdate(
  bytes: Uint8Array<ArrayBuffer>,
): RadarUpdate | null {
  if (bytes.length < 4) return null;
  const length = new DataView(
    bytes.buffer,
    bytes.byteOffset,
    bytes.byteLength,
  ).getUint32(0, true);
  if (4 + length > bytes.length) return null;
  let header: Record<string, unknown>;
  try {
    header = JSON.parse(
      new TextDecoder().decode(bytes.subarray(4, 4 + length)),
    );
  } catch {
    return null;
  }
  switch (header.kind) {
    case "state":
      return { kind: "state", link: header.link as LinkState };
    case "status":
      return { kind: "status", status: header.status as RadarStatus };
    case "frame":
      return {
        kind: "frame",
        frame: header.frame as FrameMeta,
        jpeg: bytes.subarray(4 + length),
      };
    default:
      return null;
  }
}
