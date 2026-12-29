export type SecurityMode =
  | "DirectApNoEncrypt"
  | "DirectApEncrypted"
  | "SharedLanEncrypted";

export type PipeKind =
  | "Wifi24"
  | "Wifi5"
  | "UsbAdb"
  | "Usb3"
  | "Ethernet"
  | "LoopbackSim";

export type LaneKind = "LaneA" | "LaneB";

export type TransferState =
  | "Idle"
  | "Discovering"
  | "Pairing"
  | "Connecting"
  | "Transferring"
  | "Paused"
  | "Verifying"
  | "Completed"
  | "Cancelled"
  | "Failed";

export interface AdbDeviceDto {
  serial: string;
  state: string;
  model: string | null;
  local_port: number | null;
}

export interface AdbForwardDto {
  serial: string;
  local_port: number;
  device_port: number;
}

export interface DiscoveredPeerDto {
  ip: string;
  port: number;
  device_name: string;
  device_os: string;
  pipe_kind: PipeKind;
  security_mode: SecurityMode;
  session_hint: string | null;
  pairing_code: string | null;
}

export interface PingPeerDto {
  reachable: boolean;
  wifi_ok: boolean;
  usb_ok: boolean;
  rtt_ms: number | null;
  message: string;
}

export interface PipeSpeedDto {
  label: string;
  pipe_kind: PipeKind;
  mb_per_sec: number;
  elapsed_ms: number;
  bytes_transferred: number;
}

export interface SpeedTestReportDto {
  pipes: PipeSpeedDto[];
  combined_mb_per_sec: number;
  est_1gb_sec: number;
  est_5gb_sec: number;
  est_10gb_sec: number;
  detected_link_summary: string;
  recommendation: string;
}

export interface PairingInfo {
  session_id_hex: string;
  secret_hex: string;
  host_ip: string;
  port: number;
  ssid: string | null;
  passphrase: string | null;
  band_ghz: string | null;
  security_mode: SecurityMode;
  device_name: string;
}

export interface WlanJoinResult {
  ok: boolean;
  ssid: string;
  message: string;
  output: string;
}

export interface InspectedFileDto {
  path: string;
  rel_path: string;
  size: number;
  lane: LaneKind;
}

export interface PathSummaryDto {
  file_count: number;
  total_bytes: number;
  files: InspectedFileDto[];
}

export interface SendStartDto {
  started: boolean;
  file_count: number;
  total_bytes: number;
  active_pipes: string[];
  notice: string | null;
}

export interface PipeTelemetry {
  pipe_id: number;
  pipe_kind: PipeKind;
  label: string;
  wire_bps: number;
  rtt_ms: number;
  inflight_chunks: number;
  window_size: number;
  bytes_sent: number;
  chunks_completed: number;
  active: boolean;
}

export interface FileProgress {
  file_id: number;
  rel_path: string;
  total_bytes: number;
  transferred_bytes: number;
  lane: LaneKind;
  completed: boolean;
  dedup_skipped: boolean;
  verified: boolean;
}

export interface TelemetrySnapshot {
  session_id_hex: string;
  state: TransferState;
  total_bytes: number;
  effective_bytes_transferred: number;
  wire_bytes_sent: number;
  bytes_saved_compression: number;
  bytes_saved_delta: number;
  bytes_saved_dedup: number;
  combined_wire_bps: number;
  effective_bps: number;
  elapsed_ms: number;
  eta_ms: number | null;
  tail_race_wins: number;
  duplicates_discarded: number;
  failover_requeues: number;
  pipes: PipeTelemetry[];
  files: FileProgress[];
  error_message: string | null;
}

export interface SessionOutcomeDto {
  session_id_hex: string;
  total_files: number;
  total_bytes: number;
  wire_bytes_sent: number;
  effective_bytes_transferred: number;
  bytes_saved_compression: number;
  bytes_saved_delta: number;
  bytes_saved_dedup: number;
  dedup_skipped_files: number;
  elapsed_ms: number;
  combined_wire_bps: number;
  effective_bps: number;
  tail_race_wins: number;
  duplicates_discarded: number;
  failover_requeues: number;
}
