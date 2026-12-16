import { invoke } from "@tauri-apps/api/core";
import type { PackageRef } from "./catalog";

export interface ProtocolStatus {
  state: "off" | "active" | "moved" | "other" | "unsupported";
  handler: string | null;
  canDisable: boolean;
}

export const takeProtocolRequest = () =>
  invoke<PackageRef | null>("protocol_take");
export const readProtocolStatus = () =>
  invoke<ProtocolStatus>("protocol_status");
export const setProtocolEnabled = (enabled: boolean) =>
  invoke<ProtocolStatus>("protocol_set_enabled", { enabled });
