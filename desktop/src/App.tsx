import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Cable,
  Check,
  FilePlus2,
  FolderOpen,
  Gauge,
  KeyRound,
  Moon,
  Pause,
  Play,
  QrCode,
  Radar,
  RefreshCw,
  Send,
  Settings,
  Shield,
  ShieldOff,
  Smartphone,
  Square,
  Sun,
  Trash2,
  Upload,
  Wifi,
  X,
  Zap,
} from "lucide-react";
import type {
  AdbDeviceDto,
  AdbForwardDto,
  DiscoveredPeerDto,
  PairingInfo,
  PathSummaryDto,
  PingPeerDto,
  PipeKind,
  SecurityMode,
  SendStartDto,
  SessionOutcomeDto,
  SpeedTestReportDto,
  TelemetrySnapshot,
  WlanJoinResult,
} from "./types";
import {
  formatBytes,
  formatDuration,
  formatPairingCodeInput,
  formatSeconds,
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

interface ConnectedTarget {
  id: string;
  name: string;
  hostIp: string;
  port: number;
  adbPort: number | null;
  pairingCode: string | null;
  wifiPipeKind: PipeKind;
  securityMode: SecurityMode;
  qrSecretHex: string;
  wifiOk: boolean;
  usbOk: boolean;
  rttMs: number | null;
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

const AUTO_CONNECT_KEY = "railpipe-autoconnect-ids";

function loadAutoConnectIds(): string[] {
  try {
    const raw = localStorage.getItem(AUTO_CONNECT_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function saveAutoConnectIds(ids: string[]) {
  try {
    localStorage.setItem(AUTO_CONNECT_KEY, JSON.stringify(ids));
  } catch {
    // ignore
  }
}

function getInitialTheme(): "light" | "dark" {
  try {
    const saved = localStorage.getItem("railpipe-theme");
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // ignore
  }
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

export default function App() {
  const [theme, setTheme] = useState<"light" | "dark">(getInitialTheme);
  const [settingsOpen, setSettingsOpen] = useState(false);

  // Instant Pairing Code
  const [pairingCodeInput, setPairingCodeInput] = useState("");
  const [connectingCode, setConnectingCode] = useState(false);

  // Auto-detect Nearby Devices & Auto-Connect
  const [peers, setPeers] = useState<DiscoveredPeerDto[]>([]);
  const [adbDevices, setAdbDevices] = useState<AdbDeviceDto[]>([]);
  const [scanningLan, setScanningLan] = useState(false);
  const [autoConnectIds, setAutoConnectIds] = useState<string[]>(loadAutoConnectIds);

  // Active Connected Peer
  const [connected, setConnected] = useState<ConnectedTarget | null>(null);
  const [connectingId, setConnectingId] = useState<string | null>(null);

  // Built-in Speed Test
  const [testingSpeed, setTestingSpeed] = useState(false);
  const [speedReport, setSpeedReport] = useState<SpeedTestReportDto | null>(null);

  // Advanced / Settings options
  const [qrUri, setQrUri] = useState("");
  const [parsedQr, setParsedQr] = useState<PairingInfo | null>(null);
  const [joiningAp, setJoiningAp] = useState(false);
  const [manualIp, setManualIp] = useState("192.168.49.1");
  const [manualPort, setManualPort] = useState(47200);
  const [linkMode, setLinkMode] = useState<"direct_ap" | "shared_lan">("shared_lan");
  const [encryptDirectAp, setEncryptDirectAp] = useState(false);
  const [wifiPipeKind, setWifiPipeKind] = useState<PipeKind>("Wifi5");
  const [includeUsbOnSend, setIncludeUsbOnSend] = useState(true);

  // Files & Transfer state
  const [selectedPaths, setSelectedPaths] = useState<string[]>([]);
  const [pathSummary, setPathSummary] = useState<PathSummaryDto | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const [telemetry, setTelemetry] = useState<TelemetrySnapshot>(EMPTY_TELEMETRY);
  const [busySend, setBusySend] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const themeInitialized = useRef(false);
  const autoConnectAttemptedRef = useRef<Set<string>>(new Set());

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

  const onlineAdbDevices = useMemo(
    () => adbDevices.filter((d) => d.state === "device"),
    [adbDevices]
  );

  const activeAdbPort = useMemo(() => {
    const dev = onlineAdbDevices.find((d) => d.local_port != null);
    return dev?.local_port ?? null;
  }, [onlineAdbDevices]);

  const isActive =
    telemetry.state === "Connecting" ||
    telemetry.state === "Transferring" ||
    telemetry.state === "Paused" ||
    telemetry.state === "Verifying";

  const isPaused = telemetry.state === "Paused";

  const toggleAutoConnect = (deviceKey: string) => {
    setAutoConnectIds((prev) => {
      const next = prev.includes(deviceKey)
        ? prev.filter((k) => k !== deviceKey)
        : [...prev, deviceKey];
      saveAutoConnectIds(next);
      return next;
    });
  };

  const refreshAdbDevices = useCallback(async () => {
    try {
      const list = await invoke<AdbDeviceDto[]>("get_adb_devices");
      setAdbDevices(list);
    } catch {
      setAdbDevices([]);
    }
  }, []);

  const scanLanOnce = useCallback(async (quiet: boolean) => {
    if (!quiet) setScanningLan(true);
    try {
      const found = await invoke<DiscoveredPeerDto[]>("scan_lan_peers", {
        timeoutMs: quiet ? 1600 : 2200,
      });
      setPeers(found);
      if (!quiet && found.length === 0) {
        setNotice({
          tone: "info",
          text: "No nearby devices found yet. Open Receive / Host on your Android phone.",
        });
      }
    } catch (err) {
      if (!quiet) {
        setNotice({ tone: "err", text: `Scan failed: ${String(err)}` });
      }
    } finally {
      if (!quiet) setScanningLan(false);
    }
  }, []);

  const connectTarget = useCallback(
    async (opts: {
      id: string;
      name: string;
      hostIp: string;
      port: number;
      adbPort: number | null;
      pairingCode: string | null;
      wifiPipeKind: PipeKind;
      securityMode: SecurityMode;
      qrSecretHex?: string;
      silent?: boolean;
    }) => {
      setConnectingId(opts.id);
      try {
        const ping = await invoke<PingPeerDto>("ping_peer", {
          hostIp: opts.hostIp,
          port: opts.port,
          adbLocalPort: includeUsbOnSend ? opts.adbPort : null,
        });
        setConnected({
          id: opts.id,
          name: opts.name,
          hostIp: opts.hostIp,
          port: opts.port,
          adbPort: opts.adbPort,
          pairingCode: opts.pairingCode,
          wifiPipeKind: opts.wifiPipeKind,
          securityMode: opts.securityMode,
          qrSecretHex: opts.qrSecretHex ?? "",
          wifiOk: ping.wifi_ok,
          usbOk: ping.usb_ok,
          rttMs: ping.rtt_ms,
        });
        setManualIp(opts.hostIp);
        setManualPort(opts.port);
        setWifiPipeKind(opts.wifiPipeKind);
        setSpeedReport(null);
        if (!opts.silent) {
          setNotice({
            tone: ping.reachable ? "ok" : "warn",
            text: `${opts.name}: ${ping.message}`,
          });
        }
      } catch (err) {
        if (!opts.silent) {
          setNotice({ tone: "err", text: `Connection check failed: ${String(err)}` });
        }
      } finally {
        setConnectingId(null);
      }
    },
    [includeUsbOnSend]
  );

  // Live background auto-detect (LAN every 4s + ADB events)
  useEffect(() => {
    void refreshAdbDevices();
    void scanLanOnce(true);

    const lanTimer = window.setInterval(() => {
      if (!isActive) {
        void scanLanOnce(true);
      }
    }, 4000);

    return () => window.clearInterval(lanTimer);
  }, [isActive, refreshAdbDevices, scanLanOnce]);

  // Keep connected target updated when USB hot-plugs in or out
  useEffect(() => {
    if (!connected) return;
    if (connected.adbPort !== activeAdbPort) {
      setConnected((prev) =>
        prev
          ? {
              ...prev,
              adbPort: activeAdbPort,
              usbOk: activeAdbPort != null,
            }
          : null
      );
    }
  }, [activeAdbPort, connected]);

  // Auto-Connect when a trusted device is detected on LAN or USB
  useEffect(() => {
    if (connected || isActive) return;
    for (const peer of peers) {
      const key = `lan:${peer.device_name}`;
      if (autoConnectIds.includes(key) && !autoConnectAttemptedRef.current.has(key)) {
        autoConnectAttemptedRef.current.add(key);
        void connectTarget({
          id: key,
          name: peer.device_name,
          hostIp: peer.ip,
          port: peer.port,
          adbPort: activeAdbPort,
          pairingCode: peer.pairing_code,
          wifiPipeKind: peer.pipe_kind,
          securityMode: peer.security_mode,
          silent: false,
        });
        return;
      }
    }
    for (const dev of onlineAdbDevices) {
      const key = `usb:${dev.serial}`;
      if (
        dev.local_port != null &&
        autoConnectIds.includes(key) &&
        !autoConnectAttemptedRef.current.has(key)
      ) {
        autoConnectAttemptedRef.current.add(key);
        void connectTarget({
          id: key,
          name: dev.model ?? dev.serial,
          hostIp: "",
          port: 47200,
          adbPort: dev.local_port,
          pairingCode: null,
          wifiPipeKind: "UsbAdb",
          securityMode: "DirectApNoEncrypt",
          silent: false,
        });
        return;
      }
    }
  }, [peers, onlineAdbDevices, autoConnectIds, connected, isActive, activeAdbPort, connectTarget]);

  // Tauri event listeners & drag-and-drop
  useEffect(() => {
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
        text: `Done: ${o.total_files} file(s), ${formatBytes(o.total_bytes)} in ${formatDuration(
          o.elapsed_ms
        )} (${formatSpeedMBs(o.effective_bps)} MB/s effective)`,
      });
    }).then((u) => unlisteners.push(u));

    listen<string>("transfer://error", (evt) => {
      setNotice({ tone: "err", text: `Transfer failed: ${evt.payload}` });
    }).then((u) => unlisteners.push(u));

    listen<AdbForwardDto>("adb://attached", (evt) => {
      setNotice({
        tone: "ok",
        text: `USB phone detected (${evt.payload.serial}) — bonded USB pipe ready`,
      });
      void refreshAdbDevices();
    }).then((u) => unlisteners.push(u));

    listen<{ serial: string }>("adb://detached", (evt) => {
      setNotice({ tone: "warn", text: `USB cable detached (${evt.payload.serial})` });
      void refreshAdbDevices();
    }).then((u) => unlisteners.push(u));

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

  const handleConnectPairingCode = async () => {
    const digits = pairingCodeInput.replace(/\D/g, "");
    if (digits.length !== 6) {
      setNotice({ tone: "warn", text: "Enter all 6 digits shown on your Android device." });
      return;
    }
    const formatted = `${digits.slice(0, 3)}-${digits.slice(3)}`;
    // Fast-path: check already-discovered LAN peers first
    const cached = peers.find((p) => p.pairing_code === formatted);
    if (cached) {
      await connectTarget({
        id: `lan:${cached.device_name}`,
        name: cached.device_name,
        hostIp: cached.ip,
        port: cached.port,
        adbPort: activeAdbPort,
        pairingCode: cached.pairing_code,
        wifiPipeKind: cached.pipe_kind,
        securityMode: cached.security_mode,
      });
      return;
    }

    setConnectingCode(true);
    try {
      const matched = await invoke<DiscoveredPeerDto>("connect_by_pairing_code", {
        code: formatted,
        timeoutMs: 3200,
      });
      await connectTarget({
        id: `lan:${matched.device_name}`,
        name: matched.device_name,
        hostIp: matched.ip,
        port: matched.port,
        adbPort: activeAdbPort,
        pairingCode: matched.pairing_code,
        wifiPipeKind: matched.pipe_kind,
        securityMode: matched.security_mode,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setConnectingCode(false);
    }
  };

  const handleRunSpeedTest = async () => {
    if (!connected) {
      setNotice({ tone: "warn", text: "Connect to a device first to test transfer speed." });
      return;
    }
    setTestingSpeed(true);
    setSpeedReport(null);
    try {
      const report = await invoke<SpeedTestReportDto>("run_speed_test", {
        hostIp: connected.hostIp,
        port: connected.port,
        adbLocalPort: includeUsbOnSend ? connected.adbPort : null,
        wifiPipeKind: connected.wifiPipeKind,
        durationMs: 2500,
      });
      setSpeedReport(report);
      setNotice({
        tone: "ok",
        text: `Speed Test complete: ${report.combined_mb_per_sec.toFixed(1)} MB/s (${
          report.detected_link_summary
        })`,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setTestingSpeed(false);
    }
  };

  const handleParseQr = async () => {
    if (!qrUri.trim()) return;
    try {
      const info = await invoke<PairingInfo>("parse_pairing_qr", { uri: qrUri });
      setParsedQr(info);
      setManualIp(info.host_ip);
      setManualPort(info.port);
      const wkind: PipeKind = info.band_ghz === "2.4" ? "Wifi24" : "Wifi5";
      setWifiPipeKind(wkind);
      if (info.security_mode === "SharedLanEncrypted") {
        setLinkMode("shared_lan");
      } else {
        setLinkMode("direct_ap");
        setEncryptDirectAp(info.security_mode === "DirectApEncrypted");
      }
      await connectTarget({
        id: `qr:${info.device_name}`,
        name: info.device_name,
        hostIp: info.host_ip,
        port: info.port,
        adbPort: activeAdbPort,
        pairingCode: null,
        wifiPipeKind: wkind,
        securityMode: info.security_mode,
        qrSecretHex: info.secret_hex,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handleJoinDirectAp = async () => {
    if (!parsedQr?.ssid || !parsedQr?.passphrase) {
      setNotice({ tone: "warn", text: "Paste a Direct AP QR URI first." });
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

  const handleManualConnect = async () => {
    await connectTarget({
      id: `manual:${manualIp}`,
      name: `Peer (${manualIp})`,
      hostIp: manualIp.trim(),
      port: manualPort || 47200,
      adbPort: activeAdbPort,
      pairingCode: null,
      wifiPipeKind,
      securityMode: effectiveSecurityMode,
    });
    setSettingsOpen(false);
  };

  const handlePickFiles = async () => {
    try {
      const result = await open({ multiple: true, directory: false });
      if (Array.isArray(result)) addPaths(result);
      else if (typeof result === "string") addPaths([result]);
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handlePickFolder = async () => {
    try {
      const result = await open({ multiple: false, directory: true });
      if (typeof result === "string") addPaths([result]);
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handleSend = async () => {
    if (!connected) {
      setNotice({ tone: "warn", text: "Connect to a device first." });
      return;
    }
    if (selectedPaths.length === 0) {
      setNotice({ tone: "warn", text: "Drop or add files to send." });
      return;
    }
    setBusySend(true);
    try {
      const res = await invoke<SendStartDto>("send_files", {
        hostIp: connected.hostIp,
        port: connected.port,
        paths: selectedPaths,
        securityMode: connected.securityMode,
        qrSecretHex: connected.qrSecretHex || null,
        adbLocalPort: includeUsbOnSend ? connected.adbPort : null,
        wifiPipeKind: connected.wifiPipeKind,
      });
      setNotice({
        tone: "info",
        text: `Sending ${res.file_count} file(s) (${formatBytes(res.total_bytes)}) over ${res.active_pipes.join(
          " + "
        )}`,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setBusySend(false);
    }
  };

  const handleHotPlugUsb = async () => {
    if (activeAdbPort == null) {
      setNotice({ tone: "warn", text: "Plug in an Android phone with USB debugging enabled." });
      return;
    }
    try {
      const pid = await invoke<number>("attach_usb_pipe", { adbLocalPort: activeAdbPort });
      setNotice({ tone: "ok", text: `Hot-plugged USB pipe #${pid} into active transfer!` });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const overallPct = pct(telemetry.effective_bytes_transferred, telemetry.total_bytes);

  return (
    <div className="app-shell">
      {/* Top Bar */}
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark">
            <Zap size={14} color="#38bdf8" />
          </span>
          <span className="brand-name">RAILPIPE</span>
          <span className="brand-sub">Fast Local Transfer</span>
        </div>

        <div className="topbar-right">
          {connected ? (
            <span className={`pill ${connected.wifiOk || connected.usbOk ? "pill-ok" : "pill-warn"}`}>
              <span className="dot" />
              {connected.name}
              {connected.wifiOk && connected.usbOk
                ? " • Wi-Fi + USB"
                : connected.usbOk
                ? " • USB"
                : connected.wifiOk
                ? " • Wi-Fi"
                : " • Waiting"}
            </span>
          ) : (
            <span className="pill">
              <Radar size={12} />
              Searching nearby...
            </span>
          )}

          <button
            className={`btn ${settingsOpen ? "btn-primary" : ""}`}
            onClick={() => setSettingsOpen((v) => !v)}
            title="Advanced & Manual Settings"
          >
            <Settings size={14} />
            Settings
          </button>

          <button
            className="btn"
            onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
            title="Toggle Light / Dark theme"
          >
            {theme === "dark" ? <Sun size={14} /> : <Moon size={14} />}
          </button>
        </div>
      </header>

      {/* Toast / Notice Banner */}
      {notice && (
        <div className={`notice notice-${notice.tone}`}>
          <span>{notice.text}</span>
          <button className="icon-btn" onClick={() => setNotice(null)} aria-label="Dismiss">
            <X size={14} />
          </button>
        </div>
      )}

      {/* Main Content */}
      <main className="main-grid">
        {/* LEFT COLUMN: Connect (Pairing Code + Auto-Detect) */}
        <section className="panel">
          <div className="panel-header">
            <div className="panel-title">
              <KeyRound size={15} />
              <span>1. Instant Connect</span>
            </div>
            <button
              className="btn btn-sm"
              onClick={() => {
                void scanLanOnce(false);
                void refreshAdbDevices();
              }}
              disabled={scanningLan}
            >
              <RefreshCw size={12} className={scanningLan ? "spin" : ""} />
              Refresh
            </button>
          </div>

          {/* 6-Digit Pairing Code Box */}
          <div className="code-card">
            <div className="code-label">Enter 6-Digit Pairing Code from Android</div>
            <div className="code-row">
              <input
                type="text"
                className="code-input mono"
                placeholder="482-917"
                maxLength={7}
                value={pairingCodeInput}
                onChange={(e) => setPairingCodeInput(formatPairingCodeInput(e.target.value))}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void handleConnectPairingCode();
                }}
              />
              <button
                className="btn btn-primary"
                onClick={() => void handleConnectPairingCode()}
                disabled={connectingCode || pairingCodeInput.replace(/\D/g, "").length !== 6}
              >
                {connectingCode ? "Finding..." : "Connect"}
              </button>
            </div>
            <div className="hint-text">
              Open <strong>Receive / Host</strong> on your Android phone to see its 6-digit code.
            </div>
          </div>

          {/* Auto-Detected Nearby Devices */}
          <div className="section-subhead">
            <span>Nearby Devices (Auto-Detect)</span>
            <span className="muted-tag">
              {peers.length} Wi-Fi • {onlineAdbDevices.length} USB
            </span>
          </div>

          <div className="device-list">
            {peers.map((peer) => {
              const key = `lan:${peer.device_name}`;
              const isSelected = connected?.id === key;
              const isAuto = autoConnectIds.includes(key);
              return (
                <div key={`${peer.ip}:${peer.port}`} className={`device-card ${isSelected ? "selected" : ""}`}>
                  <div className="device-info">
                    <div className="device-name-row">
                      <Smartphone size={14} />
                      <strong>{peer.device_name}</strong>
                      {peer.pairing_code && (
                        <span className="code-pill mono">{peer.pairing_code}</span>
                      )}
                    </div>
                    <div className="device-meta">
                      <span className="chip chip-wifi">
                        <Wifi size={11} /> {pipeKindLabel(peer.pipe_kind)}
                      </span>
                      {activeAdbPort != null && (
                        <span className="chip chip-usb">
                          <Cable size={11} /> + USB Bonded
                        </span>
                      )}
                    </div>
                  </div>
                  <div className="device-actions">
                    <label className="auto-toggle" title="Auto-connect whenever detected">
                      <input
                        type="checkbox"
                        checked={isAuto}
                        onChange={() => toggleAutoConnect(key)}
                      />
                      <span>Auto</span>
                    </label>
                    <button
                      className={`btn btn-sm ${isSelected ? "btn-ok" : "btn-primary"}`}
                      disabled={connectingId === key}
                      onClick={() =>
                        void connectTarget({
                          id: key,
                          name: peer.device_name,
                          hostIp: peer.ip,
                          port: peer.port,
                          adbPort: activeAdbPort,
                          pairingCode: peer.pairing_code,
                          wifiPipeKind: peer.pipe_kind,
                          securityMode: peer.security_mode,
                        })
                      }
                    >
                      {isSelected ? (
                        <>
                          <Check size={12} /> Connected
                        </>
                      ) : connectingId === key ? (
                        "..."
                      ) : (
                        "Connect"
                      )}
                    </button>
                  </div>
                </div>
              );
            })}

            {onlineAdbDevices.map((dev) => {
              const key = `usb:${dev.serial}`;
              const isSelected = connected?.id === key;
              const isAuto = autoConnectIds.includes(key);
              return (
                <div key={dev.serial} className={`device-card ${isSelected ? "selected" : ""}`}>
                  <div className="device-info">
                    <div className="device-name-row">
                      <Cable size={14} />
                      <strong>{dev.model ?? dev.serial}</strong>
                    </div>
                    <div className="device-meta">
                      <span className="chip chip-usb">
                        USB Wired {dev.local_port ? `(:${dev.local_port})` : "(Ready)"}
                      </span>
                    </div>
                  </div>
                  <div className="device-actions">
                    <label className="auto-toggle" title="Auto-connect whenever plugged in">
                      <input
                        type="checkbox"
                        checked={isAuto}
                        onChange={() => toggleAutoConnect(key)}
                      />
                      <span>Auto</span>
                    </label>
                    <button
                      className={`btn btn-sm ${isSelected ? "btn-ok" : "btn-primary"}`}
                      disabled={connectingId === key || dev.local_port == null}
                      onClick={() =>
                        void connectTarget({
                          id: key,
                          name: dev.model ?? dev.serial,
                          hostIp: "",
                          port: 47200,
                          adbPort: dev.local_port,
                          pairingCode: null,
                          wifiPipeKind: "UsbAdb",
                          securityMode: "DirectApNoEncrypt",
                        })
                      }
                    >
                      {isSelected ? (
                        <>
                          <Check size={12} /> Connected
                        </>
                      ) : (
                        "Connect USB"
                      )}
                    </button>
                  </div>
                </div>
              );
            })}

            {peers.length === 0 && onlineAdbDevices.length === 0 && (
              <div className="empty-box">
                <p>No devices detected yet.</p>
                <span>
                  1. Open RailPipe on Android and tap <strong>Start Receive / Host</strong>.<br />
                  2. Keep both on the same Wi-Fi, or plug in a USB cable (silently auto-detected).
                </span>
              </div>
            )}
          </div>

          {/* Built-In Speed Test Panel */}
          <div className="speed-box">
            <div className="speed-box-head">
              <div className="panel-title">
                <Gauge size={15} />
                <span>2. Link Speed Test</span>
              </div>
              <button
                className="btn btn-primary btn-sm"
                disabled={!connected || testingSpeed || isActive}
                onClick={() => void handleRunSpeedTest()}
              >
                <Gauge size={13} />
                {testingSpeed ? "Testing..." : "Test Speed"}
              </button>
            </div>

            {!connected && (
              <div className="hint-text">
                Connect a device above, then click <strong>Test Speed</strong> to measure Wi-Fi, USB,
                and bonded throughput.
              </div>
            )}

            {connected && !speedReport && !testingSpeed && (
              <div className="hint-text">
                Ready to measure <strong>{connected.name}</strong> (
                {connected.wifiOk && connected.usbOk
                  ? "Wi-Fi + USB Bonded"
                  : connected.usbOk
                  ? "USB Wired"
                  : "Wi-Fi Wireless"}
                ).
              </div>
            )}

            {testingSpeed && (
              <div className="hint-text">
                Running zero-disk burst test across active pipes (~3–6 seconds)...
              </div>
            )}

            {speedReport && (
              <div className="speed-results">
                <div className="speed-hero">
                  <div>
                    <div className="speed-big mono">
                      {speedReport.combined_mb_per_sec.toFixed(1)} <span>MB/s</span>
                    </div>
                    <div className="speed-sub">{speedReport.detected_link_summary}</div>
                  </div>
                  <div className="speed-pipes">
                    {speedReport.pipes.map((p) => (
                      <div key={p.label} className="speed-pipe-row mono">
                        <span>{p.label}</span>
                        <strong>{p.mb_per_sec.toFixed(1)} MB/s</strong>
                      </div>
                    ))}
                  </div>
                </div>

                <div className="est-grid">
                  <div className="est-cell">
                    <span>1 GB File</span>
                    <strong className="mono">~{formatSeconds(speedReport.est_1gb_sec)}</strong>
                  </div>
                  <div className="est-cell">
                    <span>5 GB Video</span>
                    <strong className="mono">~{formatSeconds(speedReport.est_5gb_sec)}</strong>
                  </div>
                  <div className="est-cell">
                    <span>10 GB Video</span>
                    <strong className="mono">~{formatSeconds(speedReport.est_10gb_sec)}</strong>
                  </div>
                </div>

                <div className="speed-tip">{speedReport.recommendation}</div>
              </div>
            )}
          </div>
        </section>

        {/* RIGHT COLUMN: Files & Live Multi-Path Transfer */}
        <section className="panel">
          <div className="panel-header">
            <div className="panel-title">
              <Upload size={15} />
              <span>3. Send Files & Folders</span>
            </div>
            <div className="btn-group">
              <button className="btn btn-sm" onClick={() => void handlePickFiles()} disabled={isActive}>
                <FilePlus2 size={13} /> Files
              </button>
              <button className="btn btn-sm" onClick={() => void handlePickFolder()} disabled={isActive}>
                <FolderOpen size={13} /> Folder
              </button>
              {selectedPaths.length > 0 && !isActive && (
                <button
                  className="btn btn-sm"
                  onClick={() => {
                    setSelectedPaths([]);
                    setPathSummary(null);
                  }}
                >
                  <Trash2 size={13} /> Clear
                </button>
              )}
            </div>
          </div>

          {/* Drag & Drop Zone */}
          <div
            className={`dropzone ${dragActive ? "dropzone-active" : ""}`}
            onClick={() => {
              if (!isActive) void handlePickFiles();
            }}
          >
            <Upload size={22} />
            <div className="dropzone-title">
              {selectedPaths.length === 0
                ? "Drop videos, APKs, code folders, or backups here"
                : `${pathSummary?.file_count ?? selectedPaths.length} file(s) ready • ${formatBytes(
                    pathSummary?.total_bytes ?? 0
                  )}`}
            </div>
            <div className="dropzone-sub">
              Large videos stream raw across Wi-Fi + USB • Small code/docs get Zstd/LZ4 + Delta sync
            </div>
          </div>

          {/* Primary Action Bar */}
          <div className="action-bar">
            {!isActive ? (
              <button
                className="btn btn-primary btn-lg"
                disabled={!connected || selectedPaths.length === 0 || busySend}
                onClick={() => void handleSend()}
              >
                <Send size={14} />
                {busySend
                  ? "Starting..."
                  : connected
                  ? `Send to ${connected.name}`
                  : "Connect a Device First"}
              </button>
            ) : (
              <div className="btn-group">
                {isPaused ? (
                  <button
                    className="btn btn-primary"
                    onClick={() => void invoke("resume_transfer")}
                  >
                    <Play size={14} /> Resume
                  </button>
                ) : (
                  <button className="btn" onClick={() => void invoke("pause_transfer")}>
                    <Pause size={14} /> Pause
                  </button>
                )}
                <button className="btn btn-danger" onClick={() => void invoke("cancel_transfer")}>
                  <Square size={14} /> Cancel
                </button>
                {activeAdbPort != null && (
                  <button className="btn" onClick={() => void handleHotPlugUsb()}>
                    <Cable size={14} /> Boost w/ USB
                  </button>
                )}
              </div>
            )}

            <label className="auto-toggle">
              <input
                type="checkbox"
                checked={includeUsbOnSend}
                onChange={(e) => setIncludeUsbOnSend(e.target.checked)}
                disabled={isActive}
              />
              <span>Bond USB + Wi-Fi when plugged in</span>
            </label>
          </div>

          {/* Live Telemetry Progress */}
          {(isActive || telemetry.total_bytes > 0) && (
            <div className="telemetry-card">
              <div className="telemetry-top">
                <div>
                  <div className="telemetry-speed mono">
                    {formatSpeedMBs(telemetry.combined_wire_bps)} <span>MB/s wire</span>
                    {telemetry.effective_bps > telemetry.combined_wire_bps * 1.05 && (
                      <em className="eff-tag">
                        ({formatSpeedMBs(telemetry.effective_bps)} MB/s effective)
                      </em>
                    )}
                  </div>
                  <div className="hint-text">
                    {formatBytes(telemetry.effective_bytes_transferred)} /{" "}
                    {formatBytes(telemetry.total_bytes)} • ETA {formatDuration(telemetry.eta_ms)} •{" "}
                    {telemetry.state}
                  </div>
                </div>
                <strong className="mono">{overallPct.toFixed(0)}%</strong>
              </div>

              <div className="progress-track">
                <div className="progress-fill" style={{ width: `${overallPct}%` }} />
              </div>

              {telemetry.pipes.length > 0 && (
                <div className="pipe-bars">
                  {telemetry.pipes.map((p) => (
                    <div key={p.pipe_id} className="pipe-bar-row">
                      <span className="pipe-tag">
                        {isUsbPipe(p.pipe_kind) ? (
                          <Cable size={12} />
                        ) : isWifiPipe(p.pipe_kind) ? (
                          <Wifi size={12} />
                        ) : (
                          <Zap size={12} />
                        )}
                        {p.label}
                      </span>
                      <span className="mono">{formatSpeedMBs(p.wire_bps)} MB/s</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {/* Selected / Active File List */}
          <div className="file-list">
            {(telemetry.files.length > 0
              ? telemetry.files.slice(0, 40).map((f) => ({
                  key: String(f.file_id),
                  name: f.rel_path,
                  size: f.total_bytes,
                  done: f.transferred_bytes,
                  badge: f.dedup_skipped
                    ? "Skipped (Exact Match)"
                    : f.completed
                    ? "Done"
                    : `${pct(f.transferred_bytes, f.total_bytes).toFixed(0)}%`,
                }))
              : (pathSummary?.files ?? []).slice(0, 40).map((f) => ({
                  key: f.rel_path,
                  name: f.rel_path,
                  size: f.size,
                  done: 0,
                  badge: f.lane === "LaneA" ? "Compressed" : "Raw Stream",
                }))
            ).map((row) => (
              <div key={row.key} className="file-row">
                <span className="file-name" title={row.name}>
                  {row.name}
                </span>
                <span className="file-meta mono">
                  {formatBytes(row.size)} • {row.badge}
                </span>
              </div>
            ))}
          </div>
        </section>
      </main>

      {/* Collapsible Settings / Advanced Drawer */}
      {settingsOpen && (
        <div className="drawer-backdrop" onClick={() => setSettingsOpen(false)}>
          <aside className="drawer" onClick={(e) => e.stopPropagation()}>
            <div className="panel-header">
              <div className="panel-title">
                <Settings size={15} />
                <span>Advanced & Offline Direct AP</span>
              </div>
              <button className="icon-btn" onClick={() => setSettingsOpen(false)}>
                <X size={16} />
              </button>
            </div>

            <div className="drawer-body">
              <div className="field-group">
                <label>Offline QR / Direct AP URI (Optional)</label>
                <div className="code-row">
                  <input
                    className="text-input mono"
                    placeholder="railpipe://pair?..."
                    value={qrUri}
                    onChange={(e) => setQrUri(e.target.value)}
                  />
                  <button className="btn btn-sm" onClick={() => void handleParseQr()}>
                    <QrCode size={13} /> Pair
                  </button>
                </div>
                {parsedQr?.ssid && (
                  <button
                    className="btn btn-primary btn-sm"
                    onClick={() => void handleJoinDirectAp()}
                    disabled={joiningAp}
                  >
                    {joiningAp ? "Joining Wi-Fi..." : `Join Direct AP (${parsedQr.ssid})`}
                  </button>
                )}
              </div>

              <div className="field-group">
                <label>Manual Host IP & Port</label>
                <div className="code-row">
                  <input
                    className="text-input mono"
                    value={manualIp}
                    onChange={(e) => setManualIp(e.target.value)}
                    placeholder="192.168.49.1"
                  />
                  <input
                    className="text-input mono"
                    style={{ width: 90 }}
                    type="number"
                    value={manualPort}
                    onChange={(e) => setManualPort(Number(e.target.value) || 47200)}
                  />
                  <button className="btn btn-primary btn-sm" onClick={() => void handleManualConnect()}>
                    Use
                  </button>
                </div>
              </div>

              <div className="field-group">
                <label>Security Mode ({securityModeLabel(effectiveSecurityMode)})</label>
                <div className="btn-group">
                  <button
                    className={`btn btn-sm ${linkMode === "shared_lan" ? "btn-primary" : ""}`}
                    onClick={() => setLinkMode("shared_lan")}
                  >
                    <Shield size={12} /> Shared LAN (Encrypted)
                  </button>
                  <button
                    className={`btn btn-sm ${linkMode === "direct_ap" ? "btn-primary" : ""}`}
                    onClick={() => setLinkMode("direct_ap")}
                  >
                    <ShieldOff size={12} /> Direct AP (Fast)
                  </button>
                </div>
                {linkMode === "direct_ap" && (
                  <label className="auto-toggle" style={{ marginTop: 8 }}>
                    <input
                      type="checkbox"
                      checked={encryptDirectAp}
                      onChange={(e) => setEncryptDirectAp(e.target.checked)}
                    />
                    <span>Force extra ChaCha20 encryption on Direct AP</span>
                  </label>
                )}
              </div>

              <div className="field-group">
                <label>Wi-Fi Band Hint</label>
                <div className="btn-group">
                  <button
                    className={`btn btn-sm ${wifiPipeKind === "Wifi24" ? "btn-primary" : ""}`}
                    onClick={() => setWifiPipeKind("Wifi24")}
                  >
                    2.4 GHz (2-4 chunks)
                  </button>
                  <button
                    className={`btn btn-sm ${wifiPipeKind === "Wifi5" ? "btn-primary" : ""}`}
                    onClick={() => setWifiPipeKind("Wifi5")}
                  >
                    5 GHz (8-16 chunks)
                  </button>
                </div>
              </div>
            </div>
          </aside>
        </div>
      )}
    </div>
  );
}
