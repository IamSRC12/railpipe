import type { PipeKind, SecurityMode } from "./types";

const MIB = 1024 * 1024;
const KIB = 1024;
const GIB = 1024 * 1024 * 1024;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= GIB) return `${(bytes / GIB).toFixed(2)} GiB`;
  if (bytes >= MIB) return `${(bytes / MIB).toFixed(1)} MiB`;
  if (bytes >= KIB) return `${(bytes / KIB).toFixed(1)} KiB`;
  return `${Math.round(bytes)} B`;
}

export function formatSpeedMBs(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0.0";
  return (bps / MIB).toFixed(1);
}

export function formatDuration(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms) || ms < 0) return "--";
  const totalSec = Math.ceil(ms / 1000);
  if (totalSec < 60) return `${totalSec}s`;
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  if (m < 60) return `${m}m ${s.toString().padStart(2, "0")}s`;
  const h = Math.floor(m / 60);
  return `${h}h ${(m % 60).toString().padStart(2, "0")}m`;
}

export function pipeKindLabel(kind: PipeKind): string {
  switch (kind) {
    case "Wifi24":
      return "Wi-Fi 2.4 GHz";
    case "Wifi5":
      return "Wi-Fi 5 GHz";
    case "UsbAdb":
      return "USB (ADB)";
    case "Usb3":
      return "USB 3.x";
    case "Ethernet":
      return "Ethernet";
    case "LoopbackSim":
      return "Loopback";
  }
}

export function securityModeLabel(mode: SecurityMode): string {
  switch (mode) {
    case "DirectApNoEncrypt":
      return "Direct AP (Plain)";
    case "DirectApEncrypted":
      return "Direct AP (Encrypted)";
    case "SharedLanEncrypted":
      return "Shared LAN (Encrypted)";
  }
}

export function pct(done: number, total: number): number {
  if (total <= 0) return 0;
  return Math.max(0, Math.min(100, (done / total) * 100));
}

export function isWifiPipe(kind: PipeKind): boolean {
  return kind === "Wifi24" || kind === "Wifi5";
}

export function isUsbPipe(kind: PipeKind): boolean {
  return kind === "UsbAdb" || kind === "Usb3";
}
