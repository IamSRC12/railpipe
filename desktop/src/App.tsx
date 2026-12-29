import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Cable,
  Check,
  FolderOpen,
  FilePlus2,
  Moon,
  Pause,
  Play,
  QrCode,
  Radar,
  RefreshCw,
  Send,
  Shield,
  ShieldOff,
  Square,
  Sun,
  Trash2,
  Upload,
  Wifi,
  X,
} from "lucide-react";
import type {
  AdbDeviceDto,
  AdbForwardDto,
  DiscoveredPeerDto,
  PairingInfo,
  PathSummaryDto,
  PipeKind,
  SecurityMode,
  SendStartDto,
  SessionOutcomeDto,
  TelemetrySnapshot,
  WlanJoinResult,
} from "./types";
import {
  formatBytes,
  formatDuration,
  formatSpeedMBs,
  isUsbPipe,
  isWifiPipe,
  pct,
  pipeKindLabel,
  securityModeLabel,
} from "./utils";

type NoticeTone = "ok" | "warn" | "err" | "info";
interface Notice {
  tone: NoticeTone;
  text: string;
}

const EMPTY_TELEMETRY: TelemetrySnapshot = {
  session_id_hex: "",
  state: "Idle",
  total_bytes: 0,
  effective_bytes_transferred: 0,
  wire_bytes_sent: 0,
  bytes_saved_compression: 0,
  bytes_saved_delta: 0,
  bytes_saved_dedup: 0,
  combined_wire_bps: 0,
  effective_bps: 0,
  elapsed_ms: 0,
  eta_ms: null,
  tail_race_wins: 0,
  duplicates_discarded: 0,
  failover_requeues: 0,
  pipes: [],
  files: [],
  error_message: null,
};

function getInitialTheme(): "light" | "dark" {
  try {
    const saved = localStorage.getItem("railpipe-theme");
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // ignore storage errors
  }
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

export default function App() {
  const [theme, setTheme] = useState<"light" | "dark">(getInitialTheme);

  // Target & pairing state
  const [qrUri, setQrUri] = useState("");
  const [parsedQr, setParsedQr] = useState<PairingInfo | null>(null);
  const [joiningAp, setJoiningAp] = useState(false);

  const [hostIp, setHostIp] = useState("192.168.49.1");
  const [port, setPort] = useState(47200);
  const [linkMode, setLinkMode] = useState<"direct_ap" | "shared_lan">("direct_ap");
  // Defaults OFF for Direct AP (maximizes 2.4 GHz throughput); auto-ON for Shared LAN.
  const [encryptDirectAp, setEncryptDirectAp] = useState(false);
  const [wifiPipeKind, setWifiPipeKind] = useState<PipeKind>("Wifi5");
  const [qrSecretHex, setQrSecretHex] = useState("");

  // Discovery & ADB
  const [scanningLan, setScanningLan] = useState(false);
  const [peers, setPeers] = useState<DiscoveredPeerDto[]>([]);
  const [adbDevices, setAdbDevices] = useState<AdbDeviceDto[]>([]);
  const [includeUsbOnSend, setIncludeUsbOnSend] = useState(true);
  const [manualUsbPort, setManualUsbPort] = useState(47300);

  // Selected files
  const [selectedPaths, setSelectedPaths] = useState<string[]>([]);
  const [pathSummary, setPathSummary] = useState<PathSummaryDto | null>(null);
  const [dragActive, setDragActive] = useState(false);

  // Transfer telemetry
  const [telemetry, setTelemetry] = useState<TelemetrySnapshot>(EMPTY_TELEMETRY);
  const [busyAction, setBusyAction] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const themeInitialized = useRef(false);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    if (themeInitialized.current) {
      try {
        localStorage.setItem("railpipe-theme", theme);
      } catch {
        // ignore
      }
    }
    themeInitialized.current = true;
  }, [theme]);

  const effectiveSecurityMode: SecurityMode = useMemo(() => {
    if (linkMode === "shared_lan") return "SharedLanEncrypted";
    return encryptDirectAp ? "DirectApEncrypted" : "DirectApNoEncrypt";
  }, [linkMode, encryptDirectAp]);

  const activeAdbForwardPort = useMemo(() => {
    const withPort = adbDevices.find((d) => d.state === "device" && d.local_port != null);
    return withPort?.local_port ?? null;
  }, [adbDevices]);

  const onlineAdbDevices = useMemo(
    () => adbDevices.filter((d) => d.state === "device"),
    [adbDevices]
  );

  const isActive =
    telemetry.state === "Connecting" ||
    telemetry.state === "Transferring" ||
    telemetry.state === "Paused" ||
    telemetry.state === "Verifying";

  const isPaused = telemetry.state === "Paused";

  const refreshAdbDevices = useCallback(async () => {
    try {
      const list = await invoke<AdbDeviceDto[]>("get_adb_devices");
      setAdbDevices(list);
      const fwd = list.find((d) => d.local_port != null);
      if (fwd?.local_port) {
        setManualUsbPort(fwd.local_port);
      }
    } catch {
      // ADB might not be running or installed
      setAdbDevices([]);
    }
  }, []);

  const inspectAndSetPaths = useCallback(async (paths: string[]) => {
    const unique = Array.from(new Set(paths.filter((p) => p.trim().length > 0)));
    setSelectedPaths(unique);
    if (unique.length === 0) {
      setPathSummary(null);
      return;
    }
    try {
      const summary = await invoke<PathSummaryDto>("inspect_paths", { paths: unique });
      setPathSummary(summary);
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  }, []);

  const addPaths = useCallback(
    (incoming: string[]) => {
      if (incoming.length === 0) return;
      void inspectAndSetPaths([...selectedPaths, ...incoming]);
    },
    [inspectAndSetPaths, selectedPaths]
  );

  // Initial load & Tauri event listeners
  useEffect(() => {
    void refreshAdbDevices();
    invoke<TelemetrySnapshot>("get_telemetry")
      .then((snap) => setTelemetry(snap))
      .catch(() => {});

    const unlisteners: Array<() => void> = [];

    listen<TelemetrySnapshot>("telemetry", (evt) => {
      setTelemetry(evt.payload);
    }).then((u) => unlisteners.push(u));

    listen<SessionOutcomeDto>("transfer://outcome", (evt) => {
      const o = evt.payload;
      setNotice({
        tone: "ok",
        text: `Transfer complete: ${o.total_files} file(s), ${formatBytes(
          o.total_bytes
        )} in ${formatDuration(o.elapsed_ms)} (${formatSpeedMBs(
          o.effective_bps
        )} MB/s effective)`,
      });
    }).then((u) => unlisteners.push(u));

    listen<string>("transfer://error", (evt) => {
      setNotice({ tone: "err", text: `Transfer failed: ${evt.payload}` });
    }).then((u) => unlisteners.push(u));

    listen<AdbForwardDto>("adb://attached", (evt) => {
      setManualUsbPort(evt.payload.local_port);
      setNotice({
        tone: "ok",
        text: `USB device attached (${evt.payload.serial}) -> localhost:${evt.payload.local_port}`,
      });
      void refreshAdbDevices();
    }).then((u) => unlisteners.push(u));

    listen<{ serial: string }>("adb://detached", (evt) => {
      setNotice({
        tone: "warn",
        text: `USB device detached (${evt.payload.serial})`,
      });
      void refreshAdbDevices();
    }).then((u) => unlisteners.push(u));

    // Native Tauri drag-and-drop gives full OS absolute paths
    getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "over" || event.payload.type === "enter") {
          setDragActive(true);
        } else if (event.payload.type === "leave") {
          setDragActive(false);
        } else if (event.payload.type === "drop") {
          setDragActive(false);
          const dropped = event.payload.paths;
          if (dropped && dropped.length > 0) {
            setSelectedPaths((prev) => {
              const merged = Array.from(new Set([...prev, ...dropped]));
              void invoke<PathSummaryDto>("inspect_paths", { paths: merged })
                .then((summary) => setPathSummary(summary))
                .catch((err) => setNotice({ tone: "err", text: String(err) }));
              return merged;
            });
          }
        }
      })
      .then((u) => unlisteners.push(u))
      .catch(() => {});

    return () => {
      unlisteners.forEach((u) => u());
    };
  }, [refreshAdbDevices]);

  const handleParseQr = async () => {
    if (!qrUri.trim()) return;
    try {
      const info = await invoke<PairingInfo>("parse_pairing_qr", { uri: qrUri });
      setParsedQr(info);
      setHostIp(info.host_ip);
      setPort(info.port);
      setQrSecretHex(info.secret_hex);
      if (info.security_mode === "SharedLanEncrypted") {
        setLinkMode("shared_lan");
      } else {
        setLinkMode("direct_ap");
        setEncryptDirectAp(info.security_mode === "DirectApEncrypted");
      }
      if (info.band_ghz === "2.4") {
        setWifiPipeKind("Wifi24");
      } else {
        setWifiPipeKind("Wifi5");
      }
      setNotice({
        tone: "info",
        text: `Paired with ${info.device_name} (${info.host_ip}:${info.port}) — ${securityModeLabel(
          info.security_mode
        )}`,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handleJoinDirectAp = async () => {
    if (!parsedQr?.ssid || !parsedQr?.passphrase) {
      setNotice({
        tone: "warn",
        text: "Parsed QR URI does not include Direct AP SSID/passphrase.",
      });
      return;
    }
    setJoiningAp(true);
    try {
      const res = await invoke<WlanJoinResult>("join_direct_ap", {
        ssid: parsedQr.ssid,
        passphrase: parsedQr.passphrase,
      });
      setNotice({ tone: "ok", text: res.message });
    } catch (err) {
      setNotice({ tone: "err", text: `WLAN join failed: ${String(err)}` });
    } finally {
      setJoiningAp(false);
    }
  };

  const handleScanLan = async () => {
    setScanningLan(true);
    try {
      const found = await invoke<DiscoveredPeerDto[]>("scan_lan_peers", {
        timeoutMs: 2200,
      });
      setPeers(found);
      if (found.length === 0) {
        setNotice({ tone: "info", text: "No RailPipe LAN beacons detected." });
      }
    } catch (err) {
      setNotice({ tone: "err", text: `LAN scan failed: ${String(err)}` });
    } finally {
      setScanningLan(false);
    }
  };

  const applyPeer = (peer: DiscoveredPeerDto) => {
    setHostIp(peer.ip);
    setPort(peer.port);
    setWifiPipeKind(peer.pipe_kind);
    if (peer.security_mode === "SharedLanEncrypted") {
      setLinkMode("shared_lan");
    } else {
      setLinkMode("direct_ap");
      setEncryptDirectAp(peer.security_mode === "DirectApEncrypted");
    }
    setNotice({
      tone: "info",
      text: `Selected ${peer.device_name} (${peer.ip}:${peer.port})`,
    });
  };

  const handleSetupForward = async (serial: string) => {
    try {
      const fwd = await invoke<AdbForwardDto>("setup_adb_forward", {
        serial,
        localPort: manualUsbPort || 47300,
      });
      setManualUsbPort(fwd.local_port);
      setNotice({
        tone: "ok",
        text: `ADB tunnel ready: localhost:${fwd.local_port} -> device:${fwd.device_port}`,
      });
      await refreshAdbDevices();
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handlePickFiles = async () => {
    try {
      const result = await open({ multiple: true, directory: false });
      if (Array.isArray(result)) {
        addPaths(result);
      } else if (typeof result === "string") {
        addPaths([result]);
      }
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handlePickFolder = async () => {
    try {
      const result = await open({ multiple: false, directory: true });
      if (typeof result === "string") {
        addPaths([result]);
      }
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handleSend = async () => {
    if (selectedPaths.length === 0) {
      setNotice({ tone: "warn", text: "Add at least one file or folder first." });
      return;
    }
    setBusyAction(true);
    try {
      const adbPort =
        includeUsbOnSend && activeAdbForwardPort != null
          ? activeAdbForwardPort
          : null;
      const res = await invoke<SendStartDto>("send_files", {
        hostIp,
        port,
        paths: selectedPaths,
        securityMode: effectiveSecurityMode,
        qrSecretHex: qrSecretHex.trim() || null,
        adbLocalPort: adbPort,
        wifiPipeKind,
      });
      setNotice({
        tone: res.notice ? "warn" : "info",
        text: res.notice
          ? `Started over ${res.active_pipes.join(" + ")} (${res.notice})`
          : `Sending ${res.file_count} file(s) (${formatBytes(
              res.total_bytes
            )}) via ${res.active_pipes.join(" + ")}`,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setBusyAction(false);
    }
  };

  const handleAttachUsb = async () => {
    const targetPort = activeAdbForwardPort ?? manualUsbPort;
    setBusyAction(true);
    try {
      const pipeId = await invoke<number>("attach_usb_pipe", {
        adbLocalPort: targetPort,
      });
      setNotice({
        tone: "ok",
        text: `USB (ADB) pipe #${pipeId} hot-plugged mid-transfer on :${targetPort}`,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setBusyAction(false);
    }
  };

  const handlePause = async () => {
    const snap = await invoke<TelemetrySnapshot>("pause_transfer");
    setTelemetry(snap);
  };

  const handleResume = async () => {
    const snap = await invoke<TelemetrySnapshot>("resume_transfer");
    setTelemetry(snap);
  };

  const handleCancel = async () => {
    const snap = await invoke<TelemetrySnapshot>("cancel_transfer");
    setTelemetry(snap);
    setNotice({ tone: "warn", text: "Transfer cancelled." });
  };

  // Derive per-pipe speed cards (USB vs Wi-Fi)
  const usbStats = useMemo(() => {
    const matching = telemetry.pipes.filter((p) => isUsbPipe(p.pipe_kind) && p.active);
    return {
      active: matching.length > 0,
      bps: matching.reduce((sum, p) => sum + p.wire_bps, 0),
      rtt: matching[0]?.rtt_ms ?? 0,
      inflight: matching.reduce((sum, p) => sum + p.inflight_chunks, 0),
      window: matching.reduce((sum, p) => sum + p.window_size, 0),
      count: matching.length,
    };
  }, [telemetry.pipes]);

  const wifiStats = useMemo(() => {
    const matching = telemetry.pipes.filter((p) => isWifiPipe(p.pipe_kind) && p.active);
    return {
      active: matching.length > 0,
      label: matching[0] ? pipeKindLabel(matching[0].pipe_kind) : pipeKindLabel(wifiPipeKind),
      bps: matching.reduce((sum, p) => sum + p.wire_bps, 0),
      rtt: matching[0]?.rtt_ms ?? 0,
      inflight: matching.reduce((sum, p) => sum + p.inflight_chunks, 0),
      window: matching.reduce((sum, p) => sum + p.window_size, 0),
    };
  }, [telemetry.pipes, wifiPipeKind]);

  const overallPct = pct(
    telemetry.effective_bytes_transferred,
    telemetry.total_bytes
  );

  const statePillClass =
    telemetry.state === "Completed" || telemetry.state === "Transferring"
      ? "pill pill-ok"
      : telemetry.state === "Paused"
      ? "pill pill-warn"
      : telemetry.state === "Failed" || telemetry.state === "Cancelled"
      ? "pill pill-err"
      : telemetry.state === "Connecting" || telemetry.state === "Verifying"
      ? "pill pill-info"
      : "pill";

  return (
    <div className="app-shell">
      {/* Top Bar */}
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <rect x="2" y="4" width="12" height="2.6" fill="#f1f5f9" />
              <rect x="2" y="9.4" width="12" height="2.6" fill="#10b981" />
            </svg>
          </span>
          <span className="brand-name">RAILPIPE</span>
          <span className="brand-sub">WINDOWS SENDER · OUTBOUND ONLY</span>
        </div>

        <div className="topbar-right">
          {/* Live ADB USB Device Pill */}
          <button
            className={`pill ${onlineAdbDevices.length > 0 ? "pill-ok" : ""}`}
            style={{ cursor: "pointer" }}
            onClick={() => void refreshAdbDevices()}
            title="Refresh ADB USB devices"
          >
            <Cable size={12} />
            {onlineAdbDevices.length > 0 ? (
              <span className="mono">
                USB: {onlineAdbDevices[0].model ?? onlineAdbDevices[0].serial}
                {activeAdbForwardPort ? ` :${activeAdbForwardPort}` : ""}
              </span>
            ) : (
              <span>USB: NONE</span>
            )}
          </button>

          <span className={statePillClass}>
            <span className="dot" />
            {telemetry.state.toUpperCase()}
          </span>

          <button
            className="icon-btn"
            onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
            title={`Switch to ${theme === "dark" ? "light" : "dark"} mode`}
            aria-label="Toggle color theme"
          >
            {theme === "dark" ? <Sun size={14} /> : <Moon size={14} />}
          </button>
        </div>
      </header>

      <div className="workspace">
        {/* Left Sidebar: Pairing, LAN Scan, Target, Security, USB */}
        <aside className="sidebar">
          {/* QR Pairing URI */}
          <section className="side-section">
            <div className="section-head">
              <span className="section-title">
                <QrCode size={12} /> PAIRING URI
              </span>
              {parsedQr && (
                <button
                  className="btn btn-sm"
                  onClick={() => {
                    setParsedQr(null);
                    setQrUri("");
                    setQrSecretHex("");
                  }}
                >
                  Clear
                </button>
              )}
            </div>
            <textarea
              className="textarea mono"
              placeholder="railpipe://pair?sid=...&sec=...&host=..."
              value={qrUri}
              onChange={(e) => setQrUri(e.target.value)}
            />
            <div className="row">
              <button
                className="btn btn-sm"
                style={{ flex: 1 }}
                onClick={() => void handleParseQr()}
                disabled={!qrUri.trim()}
              >
                Parse URI
              </button>
              <button
                className="btn btn-sm btn-ok"
                style={{ flex: 1 }}
                onClick={() => void handleJoinDirectAp()}
                disabled={!parsedQr?.ssid || !parsedQr?.passphrase || joiningAp}
              >
                {joiningAp ? "Joining..." : "Join Direct AP"}
              </button>
            </div>
            {parsedQr && (
              <div className="parsed-box mono">
                <div className="kv-line">
                  <span className="kv-key">PEER</span>
                  <span>{parsedQr.device_name}</span>
                </div>
                <div className="kv-line">
                  <span className="kv-key">ENDPOINT</span>
                  <span>
                    {parsedQr.host_ip}:{parsedQr.port}
                  </span>
                </div>
                {parsedQr.ssid && (
                  <div className="kv-line">
                    <span className="kv-key">AP SSID</span>
                    <span>
                      {parsedQr.ssid}
                      {parsedQr.band_ghz ? ` (${parsedQr.band_ghz} GHz)` : ""}
                    </span>
                  </div>
                )}
                <div className="kv-line">
                  <span className="kv-key">SECURITY</span>
                  <span>{securityModeLabel(parsedQr.security_mode)}</span>
                </div>
              </div>
            )}
          </section>

          {/* Target & Security */}
          <section className="side-section">
            <div className="section-head">
              <span className="section-title">
                <Wifi size={12} /> TARGET & SECURITY
              </span>
            </div>

            <div className="grid-2">
              <div>
                <label className="field-label" htmlFor="host-ip">
                  Host IP
                </label>
                <input
                  id="host-ip"
                  className="input mono"
                  value={hostIp}
                  onChange={(e) => setHostIp(e.target.value)}
                  placeholder="192.168.49.1"
                />
              </div>
              <div>
                <label className="field-label" htmlFor="host-port">
                  Port
                </label>
                <input
                  id="host-port"
                  className="input mono"
                  type="number"
                  min={1}
                  max={65535}
                  value={port}
                  onChange={(e) => setPort(Number(e.target.value) || 47200)}
                />
              </div>
            </div>

            <div>
              <span className="field-label">Link Mode</span>
              <div className="segmented">
                <button
                  className={linkMode === "direct_ap" ? "active" : ""}
                  onClick={() => setLinkMode("direct_ap")}
                >
                  Direct AP
                </button>
                <button
                  className={linkMode === "shared_lan" ? "active" : ""}
                  onClick={() => setLinkMode("shared_lan")}
                >
                  Shared LAN
                </button>
              </div>
            </div>

            <div className="toggle-row">
              <div className="toggle-meta">
                <span className="toggle-title" style={{ display: "flex", alignItems: "center", gap: 5 }}>
                  {effectiveSecurityMode === "DirectApNoEncrypt" ? (
                    <ShieldOff size={12} className="muted" />
                  ) : (
                    <Shield size={12} className="text-ok" />
                  )}
                  Payload Encryption
                </span>
                <span className="toggle-hint">
                  {linkMode === "shared_lan"
                    ? "Auto-ON on Shared LAN (ChaCha20-Poly1305)"
                    : encryptDirectAp
                    ? "ON — ChaCha20-Poly1305 enabled"
                    : "OFF — Max Direct AP 2.4 GHz throughput"}
                </span>
              </div>
              <button
                className={`switch ${
                  linkMode === "shared_lan" || encryptDirectAp ? "on" : ""
                }`}
                role="switch"
                aria-checked={linkMode === "shared_lan" || encryptDirectAp}
                disabled={linkMode === "shared_lan"}
                onClick={() => setEncryptDirectAp((v) => !v)}
              >
                <span className="switch-knob" />
              </button>
            </div>
          </section>

          {/* LAN Peer Scan */}
          <section className="side-section">
            <div className="section-head">
              <span className="section-title">
                <Radar size={12} /> LAN PEERS
              </span>
              <button
                className="btn btn-sm"
                onClick={() => void handleScanLan()}
                disabled={scanningLan}
              >
                <RefreshCw size={11} />
                {scanningLan ? "Scanning..." : "Scan LAN"}
              </button>
            </div>
            {peers.length === 0 ? (
              <div className="empty-note">
                Scan UDP :47201 for nearby RailPipe hosts.
              </div>
            ) : (
              <div className="list-box">
                {peers.map((p) => (
                  <button
                    key={`${p.ip}:${p.port}`}
                    className="list-item-btn"
                    onClick={() => applyPeer(p)}
                  >
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 12 }}>
                        {p.device_name}
                      </div>
                      <div className="mono muted" style={{ fontSize: 10.5 }}>
                        {p.ip}:{p.port} · {pipeKindLabel(p.pipe_kind)}
                      </div>
                    </div>
                    <span className="lane-badge">{p.device_os.toUpperCase()}</span>
                  </button>
                ))}
              </div>
            )}
          </section>

          {/* USB ADB Devices */}
          <section className="side-section" style={{ borderBottom: 0 }}>
            <div className="section-head">
              <span className="section-title">
                <Cable size={12} /> USB (ADB)
              </span>
              <button
                className="btn btn-sm"
                onClick={() => void refreshAdbDevices()}
              >
                <RefreshCw size={11} /> Refresh
              </button>
            </div>

            <div className="toggle-row">
              <div className="toggle-meta">
                <span className="toggle-title">Bond USB on Send</span>
                <span className="toggle-hint">
                  Uses forwarded ADB port when attached
                </span>
              </div>
              <button
                className={`switch ${includeUsbOnSend ? "on" : ""}`}
                role="switch"
                aria-checked={includeUsbOnSend}
                onClick={() => setIncludeUsbOnSend((v) => !v)}
              >
                <span className="switch-knob" />
              </button>
            </div>

            {adbDevices.length === 0 ? (
              <div className="empty-note">
                Plug in Android via USB with USB debugging enabled. Watcher runs every 2s.
              </div>
            ) : (
              <div className="list-box">
                {adbDevices.map((d) => (
                  <div key={d.serial} className="list-item">
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontWeight: 600, fontSize: 12 }}>
                        {d.model ?? d.serial}
                      </div>
                      <div className="mono muted" style={{ fontSize: 10.5 }}>
                        {d.serial} · {d.state}
                        {d.local_port ? ` · :${d.local_port}` : ""}
                      </div>
                    </div>
                    {d.state === "device" && !d.local_port && (
                      <button
                        className="btn btn-sm"
                        onClick={() => void handleSetupForward(d.serial)}
                      >
                        Forward
                      </button>
                    )}
                    {d.local_port && (
                      <span className="lane-badge lane-a">:{d.local_port}</span>
                    )}
                  </div>
                ))}
              </div>
            )}
          </section>
        </aside>

        {/* Right Main Pane */}
        <main className="main-pane">
          {notice && (
            <div
              className={`notice ${
                notice.tone === "ok"
                  ? "notice-ok"
                  : notice.tone === "warn"
                  ? "notice-warn"
                  : notice.tone === "err"
                  ? "notice-err"
                  : "notice-info"
              }`}
            >
              <span>{notice.text}</span>
              <button
                className="icon-btn"
                style={{ width: 20, height: 20, border: 0, background: "transparent" }}
                onClick={() => setNotice(null)}
                aria-label="Dismiss notice"
              >
                <X size={13} />
              </button>
            </div>
          )}

          {/* Drag & Drop File/Folder Picker */}
          <section
            className={`dropzone ${dragActive ? "drag-active" : ""}`}
            onDragOver={(e) => {
              e.preventDefault();
              setDragActive(true);
            }}
            onDragLeave={() => setDragActive(false)}
            onDrop={(e) => {
              e.preventDefault();
              setDragActive(false);
              // HTML5 fallback when Tauri native drop isn't available
              const htmlPaths: string[] = [];
              for (let i = 0; i < e.dataTransfer.files.length; i++) {
                const f = e.dataTransfer.files[i] as File & { path?: string };
                if (f.path) htmlPaths.push(f.path);
              }
              if (htmlPaths.length > 0) addPaths(htmlPaths);
            }}
          >
            <div className="dropzone-left">
              <div className="dropzone-icon">
                <Upload size={16} />
              </div>
              <div>
                <div className="dropzone-title">
                  {pathSummary
                    ? `${pathSummary.file_count} file(s) staged · ${formatBytes(
                        pathSummary.total_bytes
                      )}`
                    : "Drop files or folders here"}
                </div>
                <div className="dropzone-sub">
                  Lane A (&lt; 4 MiB super-blocks + LZ4/Zstd) · Lane B (1 MiB raw chunks)
                </div>
              </div>
            </div>
            <div className="row">
              <button className="btn" onClick={() => void handlePickFiles()}>
                <FilePlus2 size={13} /> Files
              </button>
              <button className="btn" onClick={() => void handlePickFolder()}>
                <FolderOpen size={13} /> Folder
              </button>
              {selectedPaths.length > 0 && (
                <button
                  className="btn"
                  onClick={() => void inspectAndSetPaths([])}
                  disabled={isActive}
                  title="Clear staged queue"
                >
                  <Trash2 size={13} />
                </button>
              )}
            </div>
          </section>

          {/* Controls Bar */}
          <div className="action-bar">
            <div className="action-group">
              <button
                className="btn btn-primary"
                onClick={() => void handleSend()}
                disabled={isActive || busyAction || selectedPaths.length === 0}
              >
                <Send size={13} /> Send Files
              </button>
              {isActive && !isPaused && (
                <button className="btn" onClick={() => void handlePause()}>
                  <Pause size={13} /> Pause
                </button>
              )}
              {isActive && isPaused && (
                <button className="btn btn-ok" onClick={() => void handleResume()}>
                  <Play size={13} /> Resume
                </button>
              )}
              {isActive && (
                <button
                  className="btn btn-danger"
                  onClick={() => void handleCancel()}
                >
                  <Square size={12} /> Cancel
                </button>
              )}
            </div>

            <div className="action-group">
              <span className="muted mono" style={{ fontSize: 11 }}>
                ADB :
              </span>
              <input
                className="input mono"
                style={{ width: 68, height: 30, padding: "0 6px" }}
                type="number"
                value={activeAdbForwardPort ?? manualUsbPort}
                onChange={(e) => setManualUsbPort(Number(e.target.value) || 47300)}
                disabled={!isActive && activeAdbForwardPort != null}
                title="Local ADB forwarded TCP port"
              />
              <button
                className="btn btn-ok"
                onClick={() => void handleAttachUsb()}
                disabled={!isActive || busyAction}
                title="Hot-plug USB (ADB) pipe into the active transfer"
              >
                <Cable size={13} /> Attach USB Mid-Transfer
              </button>
            </div>
          </div>

          {/* 4-Card Telemetry Grid + Efficiency Strip */}
          <div>
            <div className="telemetry-grid">
              <div className="metric-card">
                <div className="metric-label">
                  <span>USB (ADB)</span>
                  <span
                    className={`dot ${usbStats.active ? "text-ok" : "muted"}`}
                    style={{ opacity: usbStats.active ? 1 : 0.35 }}
                  />
                </div>
                <div className="metric-value mono">
                  {formatSpeedMBs(usbStats.bps)}
                  <span className="metric-unit">MB/s</span>
                </div>
                <div className="metric-sub mono">
                  {usbStats.active
                    ? `RTT ${usbStats.rtt.toFixed(1)} ms · W ${usbStats.inflight}/${usbStats.window}`
                    : "Standby"}
                </div>
              </div>

              <div className="metric-card">
                <div className="metric-label">
                  <span>{wifiStats.label}</span>
                  <span
                    className={`dot ${wifiStats.active ? "text-info" : "muted"}`}
                    style={{ opacity: wifiStats.active ? 1 : 0.35 }}
                  />
                </div>
                <div className="metric-value mono">
                  {formatSpeedMBs(wifiStats.bps)}
                  <span className="metric-unit">MB/s</span>
                </div>
                <div className="metric-sub mono">
                  {wifiStats.active
                    ? `RTT ${wifiStats.rtt.toFixed(1)} ms · W ${wifiStats.inflight}/${wifiStats.window}`
                    : "Standby"}
                </div>
              </div>

              <div className="metric-card">
                <div className="metric-label">COMBINED WIRE</div>
                <div className="metric-value mono">
                  {formatSpeedMBs(telemetry.combined_wire_bps)}
                  <span className="metric-unit">MB/s</span>
                </div>
                <div className="metric-sub mono">
                  Wire: {formatBytes(telemetry.wire_bytes_sent)}
                </div>
              </div>

              <div className="metric-card">
                <div className="metric-label">
                  <span>EFFECTIVE</span>
                  <span className="mono">{overallPct.toFixed(0)}%</span>
                </div>
                <div className="metric-value mono">
                  {formatSpeedMBs(telemetry.effective_bps)}
                  <span className="metric-unit">MB/s</span>
                </div>
                <div className="metric-sub mono">
                  ETA {formatDuration(telemetry.eta_ms)} ·{" "}
                  {formatBytes(telemetry.effective_bytes_transferred)} /{" "}
                  {formatBytes(telemetry.total_bytes)}
                </div>
              </div>
            </div>

            <div className="progress-track">
              <div
                className={`progress-fill ${
                  telemetry.state === "Completed" ? "progress-fill-ok" : ""
                }`}
                style={{ width: `${overallPct}%` }}
              />
            </div>

            <div className="stats-strip mono">
              <div className="stat-cell">
                <span className="stat-key">Compression</span>
                <span className="stat-val">
                  {formatBytes(telemetry.bytes_saved_compression)}
                </span>
              </div>
              <div className="stat-cell">
                <span className="stat-key">Delta Saved</span>
                <span className="stat-val">
                  {formatBytes(telemetry.bytes_saved_delta)}
                </span>
              </div>
              <div className="stat-cell">
                <span className="stat-key">Dedup Saved</span>
                <span className="stat-val">
                  {formatBytes(telemetry.bytes_saved_dedup)}
                </span>
              </div>
              <div className="stat-cell">
                <span className="stat-key">Tail-Race Wins</span>
                <span className="stat-val">{telemetry.tail_race_wins}</span>
              </div>
              <div className="stat-cell">
                <span className="stat-key">Dups Discarded</span>
                <span className="stat-val">{telemetry.duplicates_discarded}</span>
              </div>
              <div className="stat-cell">
                <span className="stat-key">Failovers</span>
                <span className="stat-val">{telemetry.failover_requeues}</span>
              </div>
            </div>
          </div>

          {/* Per-File Progress Table */}
          <section className="panel" style={{ flex: 1 }}>
            <div className="panel-header">
              <span className="section-title">
                {telemetry.files.length > 0
                  ? `TRANSFER FILES (${telemetry.files.length})`
                  : `STAGED QUEUE (${pathSummary?.file_count ?? 0})`}
              </span>
              <span className="mono muted" style={{ fontSize: 11 }}>
                {telemetry.session_id_hex
                  ? `SID ${telemetry.session_id_hex.slice(0, 12)}`
                  : securityModeLabel(effectiveSecurityMode)}
              </span>
            </div>

            <div className="scroll-area">
              {telemetry.files.length > 0 ? (
                <table className="file-table">
                  <thead>
                    <tr>
                      <th style={{ width: 76 }}>Lane</th>
                      <th>File</th>
                      <th style={{ width: 170 }}>Progress</th>
                      <th style={{ width: 130, textAlign: "right" }}>Bytes</th>
                      <th style={{ width: 92, textAlign: "right" }}>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {telemetry.files.map((fp) => {
                      const p = pct(fp.transferred_bytes, fp.total_bytes);
                      return (
                        <tr key={fp.file_id}>
                          <td>
                            <span
                              className={`lane-badge ${
                                fp.lane === "LaneA" ? "lane-a" : "lane-b"
                              }`}
                            >
                              {fp.lane === "LaneA" ? "LANE A" : "LANE B"}
                            </span>
                          </td>
                          <td className="file-name" title={fp.rel_path}>
                            {fp.rel_path}
                          </td>
                          <td>
                            <div className="progress-track" style={{ height: 5 }}>
                              <div
                                className={`progress-fill ${
                                  fp.verified || fp.dedup_skipped
                                    ? "progress-fill-ok"
                                    : fp.lane === "LaneB"
                                    ? "progress-fill-wifi"
                                    : ""
                                }`}
                                style={{ width: `${p}%` }}
                              />
                            </div>
                          </td>
                          <td className="mono" style={{ textAlign: "right", fontSize: 11 }}>
                            {formatBytes(fp.transferred_bytes)} /{" "}
                            {formatBytes(fp.total_bytes)}
                          </td>
                          <td style={{ textAlign: "right" }}>
                            {fp.dedup_skipped ? (
                              <span className="lane-badge lane-a">DEDUP</span>
                            ) : fp.verified ? (
                              <span
                                className="lane-badge lane-a"
                                style={{ gap: 3 }}
                              >
                                <Check size={9} /> VERIFIED
                              </span>
                            ) : fp.completed ? (
                              <span className="lane-badge lane-b">DONE</span>
                            ) : (
                              <span className="lane-badge">
                                {p > 0 ? `${p.toFixed(0)}%` : "QUEUED"}
                              </span>
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              ) : pathSummary && pathSummary.files.length > 0 ? (
                <table className="file-table">
                  <thead>
                    <tr>
                      <th style={{ width: 76 }}>Lane</th>
                      <th>Staged File</th>
                      <th style={{ width: 120, textAlign: "right" }}>Size</th>
                    </tr>
                  </thead>
                  <tbody>
                    {pathSummary.files.map((f) => (
                      <tr key={f.rel_path}>
                        <td>
                          <span
                            className={`lane-badge ${
                              f.lane === "LaneA" ? "lane-a" : "lane-b"
                            }`}
                          >
                            {f.lane === "LaneA" ? "LANE A" : "LANE B"}
                          </span>
                        </td>
                        <td className="file-name" title={f.path}>
                          {f.rel_path}
                        </td>
                        <td className="mono" style={{ textAlign: "right", fontSize: 11 }}>
                          {formatBytes(f.size)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              ) : (
                <div
                  className="muted"
                  style={{
                    padding: "42px 16px",
                    textAlign: "center",
                    fontSize: 12,
                  }}
                >
                  No files staged. Drop files/folders above or pick them to inspect lanes.
                </div>
              )}
            </div>
          </section>
        </main>
      </div>
    </div>
  );
}
