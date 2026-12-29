import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import {
  ArrowLeftRight,
  Cable,
  Check,
  FileArchive,
  FileCode2,
  FileVideo,
  FolderOpen,
  Gauge,
  KeyRound,
  Link2,
  Moon,
  Pause,
  Play,
  Plus,
  QrCode,
  RefreshCw,
  Send,
  Settings,
  Shield,
  ShieldOff,
  Smartphone,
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

type NavTab = "transfers" | "devices" | "links" | "speedtest" | "settings";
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
    const saved = localStorage.getItem("railpipe-theme-v3");
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // ignore
  }
  return "light"; // Warm linen organic paper default
}

function fileExtBadge(name: string): { ext: string; kind: "media" | "archive" | "code" } {
  const clean = name.split("/").pop() ?? name;
  const parts = clean.split(".");
  const ext = (parts.length > 1 ? parts[parts.length - 1] : "FILE").toUpperCase().slice(0, 4);
  if (["MP4", "MKV", "MOV", "AVI", "WEBM", "M4V"].includes(ext)) return { ext, kind: "media" };
  if (["ZIP", "TAR", "GZ", "7Z", "RAR", "APK", "APKS", "XAPK"].includes(ext))
    return { ext, kind: "archive" };
  return { ext, kind: "code" };
}

function buildSparklinePaths(samples: number[], width: number, height: number) {
  const padY = 8;
  const maxVal = Math.max(...samples, 10);
  const stepX = width / Math.max(samples.length - 1, 1);
  const pts = samples.map((v, i) => ({
    x: i * stepX,
    y: height - padY - (Math.max(0, v) / maxVal) * (height - padY * 2),
  }));
  if (pts.length === 0) return { line: "", area: "" };
  let d = `M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)}`;
  for (let i = 1; i < pts.length; i++) {
    const prev = pts[i - 1];
    const cur = pts[i];
    const cx = ((prev.x + cur.x) / 2).toFixed(1);
    d += ` C ${cx} ${prev.y.toFixed(1)}, ${cx} ${cur.y.toFixed(1)}, ${cur.x.toFixed(1)} ${cur.y.toFixed(1)}`;
  }
  const area = `${d} L ${width} ${height} L 0 ${height} Z`;
  return { line: d, area };
}

export default function App() {
  const [theme, setTheme] = useState<"light" | "dark">(getInitialTheme);
  const [activeTab, setActiveTab] = useState<NavTab>("transfers");

  // Instant Pairing Code & Auto-Detect
  const [pairingCodeInput, setPairingCodeInput] = useState("");
  const [connectingCode, setConnectingCode] = useState(false);
  const [peers, setPeers] = useState<DiscoveredPeerDto[]>([]);
  const [adbDevices, setAdbDevices] = useState<AdbDeviceDto[]>([]);
  const [scanningLan, setScanningLan] = useState(false);
  const [autoConnectIds, setAutoConnectIds] = useState<string[]>(loadAutoConnectIds);

  // Active Peer
  const [connected, setConnected] = useState<ConnectedTarget | null>(null);
  const [connectingId, setConnectingId] = useState<string | null>(null);

  // Speed Test
  const [testingSpeed, setTestingSpeed] = useState(false);
  const [speedReport, setSpeedReport] = useState<SpeedTestReportDto | null>(null);

  // Live 30-point throughput sparkline history (MB/s)
  const [speedHistory, setSpeedHistory] = useState<number[]>(() => Array(24).fill(0));

  // Settings / Manual / Direct AP
  const [qrUri, setQrUri] = useState("");
  const [parsedQr, setParsedQr] = useState<PairingInfo | null>(null);
  const [joiningAp, setJoiningAp] = useState(false);
  const [manualIp, setManualIp] = useState("192.168.49.1");
  const [manualPort, setManualPort] = useState(47200);
  const [linkMode, setLinkMode] = useState<"direct_ap" | "shared_lan">("shared_lan");
  const [encryptDirectAp, setEncryptDirectAp] = useState(false);
  const [wifiPipeKind, setWifiPipeKind] = useState<PipeKind>("Wifi24");
  const [includeUsbOnSend, setIncludeUsbOnSend] = useState(true);

  // Queue & Telemetry
  const [selectedPaths, setSelectedPaths] = useState<string[]>([]);
  const [pathSummary, setPathSummary] = useState<PathSummaryDto | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const [telemetry, setTelemetry] = useState<TelemetrySnapshot>(EMPTY_TELEMETRY);
  const [busySend, setBusySend] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const themeInitialized = useRef(false);
  const autoConnectAttemptedRef = useRef<Set<string>>(new Set());
  const selectedPathsRef = useRef<string[]>(selectedPaths);
  useEffect(() => {
    selectedPathsRef.current = selectedPaths;
  }, [selectedPaths]);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    if (themeInitialized.current) {
      try {
        localStorage.setItem("railpipe-theme-v3", theme);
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
        timeoutMs: quiet ? 1500 : 2200,
      });
      setPeers(found);
      if (!quiet && found.length === 0) {
        setNotice({
          tone: "info",
          text: "No nearby devices found yet. Tap Start Receive on your Android phone.",
        });
      }
    } catch (err) {
      if (!quiet) setNotice({ tone: "err", text: `Scan failed: ${String(err)}` });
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

  // Background Auto-Detect (LAN every 4s + Silent ADB daemon socket)
  useEffect(() => {
    void refreshAdbDevices();
    void scanLanOnce(true);
    const lanTimer = window.setInterval(() => {
      if (!isActive) void scanLanOnce(true);
    }, 4000);
    return () => window.clearInterval(lanTimer);
  }, [isActive, refreshAdbDevices, scanLanOnce]);

  // Keep USB status synced on connected peer
  useEffect(() => {
    if (!connected) return;
    if (connected.adbPort !== activeAdbPort) {
      setConnected((prev) =>
        prev ? { ...prev, adbPort: activeAdbPort, usbOk: activeAdbPort != null } : null
      );
    }
  }, [activeAdbPort, connected]);

  // Auto-Connect trusted devices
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
        });
        return;
      }
    }
  }, [peers, onlineAdbDevices, autoConnectIds, connected, isActive, activeAdbPort, connectTarget]);

  // Events & Drag-and-Drop
  useEffect(() => {
    invoke<TelemetrySnapshot>("get_telemetry")
      .then((snap) => setTelemetry(snap))
      .catch(() => {});

    const unlisteners: Array<() => void> = [];

    listen<TelemetrySnapshot>("telemetry", (evt) => {
      const snap = evt.payload;
      setTelemetry(snap);
      const mbs = snap.combined_wire_bps / (1024 * 1024);
      if (mbs > 0) {
        setSpeedHistory((prev) => [...prev.slice(1), mbs]);
      }
    }).then((u) => unlisteners.push(u));

    listen<SessionOutcomeDto>("transfer://outcome", (evt) => {
      const o = evt.payload;
      setNotice({
        tone: "ok",
        text: `Transfer complete: ${o.total_files} file(s), ${formatBytes(
          o.total_bytes
        )} in ${formatDuration(o.elapsed_ms)} (${formatSpeedMBs(o.effective_bps)} MB/s effective)`,
      });
    }).then((u) => unlisteners.push(u));

    listen<string>("transfer://error", (evt) => {
      setNotice({ tone: "err", text: `Transfer failed: ${evt.payload}` });
    }).then((u) => unlisteners.push(u));

    listen<AdbForwardDto>("adb://attached", (evt) => {
      setNotice({
        tone: "ok",
        text: `USB cable attached (${evt.payload.serial}) — USB ADB pipe ready for bonding`,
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
            const merged = Array.from(new Set([...selectedPathsRef.current, ...dropped]));
            setSelectedPaths(merged);
            selectedPathsRef.current = merged;
            setTelemetry((t) =>
              t.state === "Completed" || t.state === "Cancelled" || t.state === "Failed"
                ? EMPTY_TELEMETRY
                : t
            );
            void invoke<PathSummaryDto>("inspect_paths", { paths: merged })
              .then((summary) => setPathSummary(summary))
              .catch((err) => setNotice({ tone: "err", text: String(err) }));
            setActiveTab("transfers");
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
      setTelemetry((t) =>
        t.state === "Completed" || t.state === "Cancelled" || t.state === "Failed"
          ? EMPTY_TELEMETRY
          : t
      );
      void inspectAndSetPaths([...selectedPathsRef.current, ...incoming]);
    },
    [inspectAndSetPaths]
  );

  const handleConnectPairingCode = async () => {
    const digits = pairingCodeInput.replace(/\D/g, "");
    if (digits.length !== 6) {
      setNotice({ tone: "warn", text: "Enter all 6 digits shown on your Android device." });
      return;
    }
    const formatted = `${digits.slice(0, 3)}-${digits.slice(3)}`;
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
      setActiveTab("transfers");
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
      setActiveTab("transfers");
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setConnectingCode(false);
    }
  };

  const handleRunSpeedTest = async () => {
    if (!connected) {
      setActiveTab("devices");
      setNotice({ tone: "warn", text: "Connect a device first to run Speed Test." });
      return;
    }
    setTestingSpeed(true);
    try {
      const report = await invoke<SpeedTestReportDto>("run_speed_test", {
        hostIp: connected.hostIp,
        port: connected.port,
        adbLocalPort: includeUsbOnSend ? connected.adbPort : null,
        wifiPipeKind: connected.wifiPipeKind,
        durationMs: 2500,
      });
      setSpeedReport(report);
      // Push actual measured throughput points (zero synthetic sine waves)
      const measuredPoints = report.pipes
        .map((p) => p.mb_per_sec)
        .filter((v) => v > 0.05);
      measuredPoints.push(report.combined_mb_per_sec);
      setSpeedHistory((prev) => [...prev.slice(measuredPoints.length), ...measuredPoints]);
      setNotice({
        tone: "ok",
        text: `Speed Test: ${report.combined_mb_per_sec.toFixed(1)} MB/s — ${
          report.detected_link_summary
        }`,
      });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    } finally {
      setTestingSpeed(false);
    }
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
      setActiveTab("devices");
      setNotice({ tone: "warn", text: "Connect to a nearby device first." });
      return;
    }
    if (selectedPaths.length === 0) {
      setNotice({ tone: "warn", text: "Add at least one file or folder first." });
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
      setNotice({ tone: "warn", text: "Plug in an Android phone with USB Debugging enabled." });
      return;
    }
    try {
      const pid = await invoke<number>("attach_usb_pipe", { adbLocalPort: activeAdbPort });
      setNotice({ tone: "ok", text: `Hot-plugged USB pipe #${pid} into active transfer!` });
    } catch (err) {
      setNotice({ tone: "err", text: String(err) });
    }
  };

  const handleParseQr = async () => {
    if (!qrUri.trim()) return;
    try {
      const info = await invoke<PairingInfo>("parse_pairing_qr", { uri: qrUri });
      setParsedQr(info);
      setManualIp(info.host_ip);
      setManualPort(info.port);
      const wkind: PipeKind = info.band_ghz === "5" || info.band_ghz === "6" ? "Wifi5" : "Wifi24";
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
    setActiveTab("transfers");
  };

  // Derived Telemetry Display Values
  const liveWireMBs = telemetry.combined_wire_bps / (1024 * 1024);
  const displayMBs =
    isActive || liveWireMBs > 0.05
      ? liveWireMBs
      : speedReport
      ? speedReport.combined_mb_per_sec
      : 0;

  const wifiPipe = telemetry.pipes.find((p) => isWifiPipe(p.pipe_kind));
  const usbPipe = telemetry.pipes.find((p) => isUsbPipe(p.pipe_kind));

  const wifiSpeedDisplay = wifiPipe
    ? wifiPipe.wire_bps / (1024 * 1024)
    : speedReport?.pipes.find((p) => isWifiPipe(p.pipe_kind))?.mb_per_sec ?? 0;

  const usbSpeedDisplay = usbPipe
    ? usbPipe.wire_bps / (1024 * 1024)
    : speedReport?.pipes.find((p) => isUsbPipe(p.pipe_kind))?.mb_per_sec ?? 0;

  const sumLinkSpeed = wifiSpeedDisplay + usbSpeedDisplay;
  const wifiSharePct =
    sumLinkSpeed > 0
      ? Math.round((wifiSpeedDisplay / sumLinkSpeed) * 100)
      : connected?.wifiOk && connected?.usbOk
      ? 50
      : connected?.wifiOk
      ? 100
      : 0;
  const usbSharePct =
    sumLinkSpeed > 0
      ? usbSpeedDisplay > 0
        ? Math.max(0, 100 - wifiSharePct)
        : 0
      : connected?.wifiOk && connected?.usbOk
      ? 50
      : connected?.usbOk
      ? 100
      : 0;

  const activeLinkCount = (connected?.wifiOk ? 1 : 0) + (connected?.usbOk ? 1 : 0);
  const gaugeMax = Math.max(100, displayMBs * 1.15);
  const gaugeProgress = Math.min(1, displayMBs / gaugeMax);
  const donutRadius = 46;
  const donutCircumference = 2 * Math.PI * donutRadius;
  const donutOffset = donutCircumference * (1 - Math.max(0.04, gaugeProgress));

  const spark = useMemo(() => buildSparklinePaths(speedHistory, 220, 74), [speedHistory]);
  const peakSpark = useMemo(() => Math.max(...speedHistory, displayMBs), [speedHistory, displayMBs]);

  const queueItems = useMemo(() => {
    if (telemetry.files.length > 0) {
      return telemetry.files.slice(0, 40).map((f) => ({
        key: `t-${f.file_id}`,
        path: "",
        name: f.rel_path,
        totalBytes: f.total_bytes,
        doneBytes: f.transferred_bytes,
        pctVal: f.completed || f.dedup_skipped ? 100 : pct(f.transferred_bytes, f.total_bytes),
        tag: f.dedup_skipped
          ? "BLAKE3 Exact Match"
          : f.lane === "LaneB"
          ? "Media Bypass"
          : "Compressed (LZ4/Zstd)",
        sub: f.dedup_skipped
          ? "Skipped (already on device)"
          : `${formatBytes(f.transferred_bytes)} of ${formatBytes(f.total_bytes)}`,
      }));
    }
    return (pathSummary?.files ?? []).slice(0, 40).map((f) => ({
      key: `s-${f.rel_path}`,
      path: f.path,
      name: f.rel_path,
      totalBytes: f.size,
      doneBytes: 0,
      pctVal: 0,
      tag: f.lane === "LaneB" ? "Media Bypass" : "Compressed (LZ4/Zstd)",
      sub: `${formatBytes(f.size)} · Ready to send`,
    }));
  }, [telemetry.files, pathSummary]);

  return (
    <div className="rp-window">
      {/* Top Header Bar */}
      <header className="rp-topbar">
        <div className="rp-brand">
          <div className="rp-logo" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M4 18L11 6M13 18L20 6" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" />
              <path d="M6.5 14H15.5M8.5 10H17.5" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            </svg>
          </div>
          <div>
            <div className="rp-brand-title">RailPipe</div>
            <div className="rp-brand-sub">v0.1.0 · Tauri v2</div>
          </div>
        </div>

        {/* Center Peer Status Pill */}
        <button
          className={`rp-peer-pill ${connected ? "is-connected" : ""}`}
          onClick={() => setActiveTab("devices")}
          title="Click to switch device or enter 6-digit PIN"
        >
          <span className={`rp-dot ${connected?.wifiOk || connected?.usbOk ? "ok" : "idle"}`} />
          {connected ? (
            <span>
              <strong>{connected.name}</strong>
              {" · "}
              {autoConnectIds.includes(connected.id) ? "Trusted" : "Connected"}
              {connected.pairingCode ? ` · PIN ${connected.pairingCode}` : ""}
            </span>
          ) : (
            <span>
              {peers.length + onlineAdbDevices.length > 0
                ? `${peers.length + onlineAdbDevices.length} nearby device(s) — Click to Connect`
                : "No device connected · Click to Pair"}
            </span>
          )}
        </button>

        {/* Right Speed Test Pill & Theme Toggle */}
        <div className="rp-top-actions">
          <button
            className="rp-pill-btn"
            onClick={() => void handleRunSpeedTest()}
            disabled={testingSpeed || isActive}
          >
            <Gauge size={14} />
            <span>{testingSpeed ? "Testing..." : "Speed Test"}</span>
          </button>
          <button
            className="rp-icon-pill"
            onClick={() => setTheme((t) => (t === "light" ? "dark" : "light"))}
            title="Switch Light / Dark theme"
          >
            {theme === "light" ? <Moon size={14} /> : <Sun size={14} />}
          </button>
        </div>
      </header>

      {/* Subtle Toast Notice */}
      {notice && (
        <div className={`rp-notice rp-notice-${notice.tone}`}>
          <span>{notice.text}</span>
          <button className="rp-close-sm" onClick={() => setNotice(null)}>
            <X size={13} />
          </button>
        </div>
      )}

      {/* Body: Left Navigation Rail + Main Content */}
      <div className="rp-body">
        <aside className="rp-rail">
          <div className="rp-rail-top">
            <button
              className={`rp-rail-item ${activeTab === "transfers" ? "active" : ""}`}
              onClick={() => setActiveTab("transfers")}
            >
              <ArrowLeftRight size={17} />
              <span>Transfers</span>
            </button>
            <button
              className={`rp-rail-item ${activeTab === "devices" ? "active" : ""}`}
              onClick={() => setActiveTab("devices")}
            >
              <Smartphone size={17} />
              <span>Devices</span>
              {peers.length + onlineAdbDevices.length > 0 && (
                <em className="rp-rail-badge">{peers.length + onlineAdbDevices.length}</em>
              )}
            </button>
            <button
              className={`rp-rail-item ${activeTab === "links" ? "active" : ""}`}
              onClick={() => setActiveTab("links")}
            >
              <Link2 size={17} />
              <span>Links</span>
            </button>
            <button
              className={`rp-rail-item ${activeTab === "speedtest" ? "active" : ""}`}
              onClick={() => setActiveTab("speedtest")}
            >
              <Gauge size={17} />
              <span>Speed</span>
            </button>
          </div>
          <div className="rp-rail-bottom">
            <button
              className={`rp-rail-item ${activeTab === "settings" ? "active" : ""}`}
              onClick={() => setActiveTab("settings")}
            >
              <Settings size={17} />
              <span>Settings</span>
            </button>
          </div>
        </aside>

        <main className="rp-main">
          {/* ========================================================== */}
          {/* VIEW 1: TRANSFERS (Matches Desktop Mockup image_6360e1.jpg) */}
          {/* ========================================================== */}
          {activeTab === "transfers" && (
            <div className="rp-stack">
              {/* Top 3-Column Hero Telemetry Card */}
              <section className="rp-card rp-hero-grid">
                {/* Col 1: Aggregate Speed Donut */}
                <div className="rp-hero-col rp-hero-donut-col">
                  <div className="rp-col-title">Aggregate Speed</div>
                  <div className="rp-donut-wrap">
                    <svg width="114" height="114" viewBox="0 0 114 114">
                      <circle
                        cx="57"
                        cy="57"
                        r={donutRadius}
                        fill="none"
                        stroke="var(--ring-track)"
                        strokeWidth="8"
                      />
                      <circle
                        cx="57"
                        cy="57"
                        r={donutRadius}
                        fill="none"
                        stroke="var(--sage)"
                        strokeWidth="8"
                        strokeLinecap="round"
                        strokeDasharray={donutCircumference}
                        strokeDashoffset={donutOffset}
                        transform="rotate(-90 57 57)"
                        style={{ transition: "stroke-dashoffset 0.35s ease" }}
                      />
                    </svg>
                    <div className="rp-donut-center">
                      <div className="rp-donut-val">{displayMBs.toFixed(1)}</div>
                      <div className="rp-donut-unit">MB/s</div>
                    </div>
                  </div>
                  <div className="rp-donut-meta">
                    {connected?.rttMs != null
                      ? `latency ${connected.rttMs.toFixed(0)}ms`
                      : "latency --"}
                    {" · "}
                    {telemetry.effective_bps > telemetry.combined_wire_bps * 1.05
                      ? `${formatSpeedMBs(telemetry.effective_bps)} MB/s eff.`
                      : activeLinkCount > 1
                      ? "bonded active"
                      : "ready"}
                  </div>
                </div>

                {/* Col 2: Throughput Live Sparkline */}
                <div className="rp-hero-col rp-hero-spark-col">
                  <div className="rp-col-head-row">
                    <span className="rp-col-title">Throughput Live</span>
                    <span className="rp-muted-sm">{peakSpark.toFixed(1)} MB/s</span>
                  </div>
                  <div className="rp-spark-wrap">
                    <svg viewBox="0 0 220 74" preserveAspectRatio="none" className="rp-spark-svg">
                      <defs>
                        <linearGradient id="rpSparkGrad" x1="0" y1="0" x2="0" y2="1">
                          <stop offset="0%" stopColor="var(--sage)" stopOpacity="0.28" />
                          <stop offset="100%" stopColor="var(--sage)" stopOpacity="0.02" />
                        </linearGradient>
                      </defs>
                      {spark.area && <path d={spark.area} fill="url(#rpSparkGrad)" />}
                      {spark.line && (
                        <path
                          d={spark.line}
                          fill="none"
                          stroke="var(--sage)"
                          strokeWidth="2.2"
                          strokeLinecap="round"
                        />
                      )}
                    </svg>
                  </div>
                  <div className="rp-spark-axis">
                    <span>30s ago</span>
                    <span>···</span>
                    <span>Now</span>
                  </div>
                </div>

                {/* Col 3: Live Telemetry Links */}
                <div className="rp-hero-col rp-hero-links-col">
                  <div className="rp-col-title">Live Telemetry Links</div>
                  <div className="rp-link-cards">
                    <div className="rp-mini-link">
                      <div className="rp-mini-link-top">
                        <Wifi size={14} className="rp-sage-icon" />
                        <strong>
                          {connected ? pipeKindLabel(connected.wifiPipeKind) : "Wi-Fi LAN"} ·{" "}
                          {wifiSpeedDisplay.toFixed(1)} MB/s
                        </strong>
                      </div>
                      <div className="rp-mini-link-sub">
                        {connected?.wifiOk ? `Active · ${connected.hostIp}` : "Standby"}
                      </div>
                      <div className="rp-share-row">
                        <span>{wifiSharePct}% share</span>
                        <div className="rp-mini-bar">
                          <div style={{ width: `${wifiSharePct}%` }} />
                        </div>
                      </div>
                    </div>

                    <div className="rp-mini-link">
                      <div className="rp-mini-link-top">
                        <Cable size={14} className="rp-sage-icon" />
                        <strong>USB ADB Tunnel · {usbSpeedDisplay.toFixed(1)} MB/s</strong>
                      </div>
                      <div className="rp-mini-link-sub">
                        {activeAdbPort != null
                          ? `Active · USB (:${activeAdbPort})`
                          : "Plug USB cable to bond (+35 MB/s)"}
                      </div>
                      <div className="rp-share-row">
                        <span>{usbSharePct}% share</span>
                        <div className="rp-mini-bar">
                          <div style={{ width: `${usbSharePct}%` }} />
                        </div>
                      </div>
                    </div>
                  </div>
                  <div className="rp-link-footer">
                    <span>
                      RailPipe Core v0.1.0 · {activeLinkCount} link(s) · {telemetry.failover_requeues} requeue(s)
                    </span>
                    {isActive && activeAdbPort != null && (
                      <button className="rp-text-btn" onClick={() => void handleHotPlugUsb()}>
                        + Boost USB
                      </button>
                    )}
                  </div>
                </div>
              </section>

              {/* Quick Connect Strip if Not Connected Yet */}
              {!connected && (
                <section className="rp-card rp-quick-connect">
                  <div className="rp-qc-left">
                    <KeyRound size={16} className="rp-sage-icon" />
                    <div>
                      <strong>Connect your Android phone</strong>
                      <div className="rp-muted-sm">
                        Enter the 6-digit PIN from Android or pick an auto-detected device.
                      </div>
                    </div>
                  </div>
                  <div className="rp-qc-right">
                    <input
                      className="rp-code-input"
                      placeholder="491-572"
                      maxLength={7}
                      value={pairingCodeInput}
                      onChange={(e) => setPairingCodeInput(formatPairingCodeInput(e.target.value))}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void handleConnectPairingCode();
                      }}
                    />
                    <button
                      className="rp-btn-forest"
                      onClick={() => void handleConnectPairingCode()}
                      disabled={connectingCode || pairingCodeInput.replace(/\D/g, "").length !== 6}
                    >
                      {connectingCode ? "Finding..." : "Connect"}
                    </button>
                    {peers.length > 0 && (
                      <button className="rp-btn-soft" onClick={() => setActiveTab("devices")}>
                        {peers.length} Nearby
                      </button>
                    )}
                  </div>
                </section>
              )}

              {/* Middle Transfer Queue Card */}
              <section className="rp-card rp-queue-card">
                <div className="rp-queue-header">
                  <div className="rp-queue-title-row">
                    <h2>Transfer Queue</h2>
                    <span className="rp-soft-pill">
                      {isActive
                        ? `${telemetry.files.filter((f) => !f.completed).length} active`
                        : `${queueItems.length} staged`}
                    </span>
                  </div>
                  <div className="rp-btn-row">
                    {!isActive && (selectedPaths.length > 0 || telemetry.files.length > 0) && (
                      <button
                        className="rp-btn-ghost"
                        onClick={() => {
                          setSelectedPaths([]);
                          setPathSummary(null);
                          setTelemetry(EMPTY_TELEMETRY);
                        }}
                      >
                        <Trash2 size={13} /> Clear
                      </button>
                    )}
                    <button
                      className="rp-btn-outline"
                      onClick={() => void handlePickFolder()}
                      disabled={isActive}
                    >
                      <FolderOpen size={13} /> Folder
                    </button>
                    <button
                      className="rp-btn-outline"
                      onClick={() => void handlePickFiles()}
                      disabled={isActive}
                    >
                      <Plus size={14} /> Add Files
                    </button>
                    {!isActive && selectedPaths.length > 0 && (
                      <button
                        className="rp-btn-forest"
                        disabled={!connected || busySend}
                        onClick={() => void handleSend()}
                      >
                        <Send size={13} /> {busySend ? "Starting..." : "Send Now"}
                      </button>
                    )}
                  </div>
                </div>

                {queueItems.length === 0 ? (
                  <div className="rp-empty-queue">
                    No files queued yet. Drop videos, APKs, code folders, or backups below to start a
                    multi-path transfer.
                  </div>
                ) : (
                  <div className="rp-queue-list">
                    {queueItems.map((item) => {
                      const badge = fileExtBadge(item.name);
                      return (
                        <div key={item.key} className="rp-queue-row">
                          <div className="rp-file-badge">
                            {badge.kind === "media" ? (
                              <FileVideo size={15} />
                            ) : badge.kind === "archive" ? (
                              <FileArchive size={15} />
                            ) : (
                              <FileCode2 size={15} />
                            )}
                            <span>{badge.ext}</span>
                          </div>

                          <div className="rp-file-main">
                            <div className="rp-file-title-row">
                              <strong title={item.name}>{item.name}</strong>
                              <span className="rp-tag-pill">
                                {formatBytes(item.totalBytes)} ({item.tag})
                              </span>
                            </div>
                            <div className="rp-file-sub">{item.sub}</div>
                          </div>

                          <div className="rp-file-progress">
                            <div className="rp-prog-track">
                              <div
                                className="rp-prog-fill"
                                style={{ width: `${item.pctVal.toFixed(0)}%` }}
                              />
                            </div>
                            <span className="rp-pct">{item.pctVal.toFixed(0)}%</span>
                          </div>

                          <div className="rp-row-actions">
                            {isActive ? (
                              <>
                                <button
                                  className="rp-sq-btn"
                                  onClick={() => {
                                    void invoke<TelemetrySnapshot>(
                                      isPaused ? "resume_transfer" : "pause_transfer"
                                    )
                                      .then((snap) => setTelemetry(snap))
                                      .catch(() => {});
                                  }}
                                  title={isPaused ? "Resume" : "Pause"}
                                >
                                  {isPaused ? <Play size={13} /> : <Pause size={13} />}
                                </button>
                                <button
                                  className="rp-sq-btn"
                                  onClick={() => {
                                    void invoke<TelemetrySnapshot>("cancel_transfer")
                                      .then((snap) => setTelemetry(snap))
                                      .catch(() => {});
                                  }}
                                  title="Cancel"
                                >
                                  <X size={13} />
                                </button>
                              </>
                            ) : telemetry.files.length === 0 ? (
                              <button
                                className="rp-sq-btn"
                                onClick={() => {
                                  const targetNorm = item.path.replace(/\\/g, "/");
                                  const next = selectedPaths.filter(
                                    (p) => p !== item.path && p.replace(/\\/g, "/") !== targetNorm
                                  );
                                  if (next.length === selectedPaths.length) {
                                    setNotice({
                                      tone: "info",
                                      text: "This file is inside a selected folder. Use Clear to remove the folder.",
                                    });
                                    return;
                                  }
                                  void inspectAndSetPaths(next);
                                }}
                                title="Remove"
                              >
                                <X size={13} />
                              </button>
                            ) : null}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </section>

              {/* Bottom Dashed Drag & Drop Strip */}
              <div
                className={`rp-dropbar ${dragActive ? "is-dragging" : ""}`}
                onClick={() => {
                  if (!isActive) void handlePickFiles();
                }}
              >
                <Upload size={15} />
                <span>Drag files here to transfer, or click to browse files</span>
              </div>
            </div>
          )}

          {/* ========================================================== */}
          {/* VIEW 2: DEVICES (6-Digit PIN + Auto-Detect + Auto-Connect) */}
          {/* ========================================================== */}
          {activeTab === "devices" && (
            <div className="rp-stack">
              <section className="rp-card">
                <div className="rp-queue-header">
                  <h2>Instant 6-Digit Pairing Code</h2>
                  <button
                    className="rp-btn-outline"
                    onClick={() => {
                      void scanLanOnce(false);
                      void refreshAdbDevices();
                    }}
                    disabled={scanningLan}
                  >
                    <RefreshCw size={13} className={scanningLan ? "spin" : ""} /> Refresh
                  </button>
                </div>
                <p className="rp-muted-sm">
                  Open <strong>RailPipe</strong> on your Android phone and tap{" "}
                  <strong>Receive</strong> to display its 6-digit code.
                </p>
                <div className="rp-inline-form">
                  <input
                    className="rp-code-input rp-code-lg"
                    placeholder="491-572"
                    maxLength={7}
                    value={pairingCodeInput}
                    onChange={(e) => setPairingCodeInput(formatPairingCodeInput(e.target.value))}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void handleConnectPairingCode();
                    }}
                  />
                  <button
                    className="rp-btn-forest"
                    onClick={() => void handleConnectPairingCode()}
                    disabled={connectingCode || pairingCodeInput.replace(/\D/g, "").length !== 6}
                  >
                    {connectingCode ? "Finding..." : "Connect Instantly"}
                  </button>
                </div>
              </section>

              <section className="rp-card">
                <div className="rp-queue-header">
                  <h2>Nearby Devices (Auto-Detect)</h2>
                  <span className="rp-soft-pill">
                    {peers.length} Wi-Fi · {onlineAdbDevices.length} USB
                  </span>
                </div>

                <div className="rp-device-list">
                  {peers.map((peer) => {
                    const key = `lan:${peer.device_name}`;
                    const isSelected = connected?.id === key;
                    const isAuto = autoConnectIds.includes(key);
                    return (
                      <div
                        key={`${peer.ip}:${peer.port}`}
                        className={`rp-device-row ${isSelected ? "is-selected" : ""}`}
                      >
                        <div className="rp-device-left">
                          <div className="rp-file-badge">
                            <Smartphone size={16} />
                          </div>
                          <div>
                            <div className="rp-file-title-row">
                              <strong>{peer.device_name}</strong>
                              {peer.pairing_code && (
                                <span className="rp-soft-pill">PIN {peer.pairing_code}</span>
                              )}
                            </div>
                            <div className="rp-file-sub">
                              {pipeKindLabel(peer.pipe_kind)} · {peer.ip}
                              {activeAdbPort != null ? " · + USB Cable Ready" : ""}
                            </div>
                          </div>
                        </div>
                        <div className="rp-device-right">
                          <label className="rp-check-label">
                            <input
                              type="checkbox"
                              checked={isAuto}
                              onChange={() => toggleAutoConnect(key)}
                            />
                            <span>Auto-Connect</span>
                          </label>
                          <button
                            className={isSelected ? "rp-btn-soft" : "rp-btn-forest"}
                            disabled={connectingId === key}
                            onClick={async () => {
                              await connectTarget({
                                id: key,
                                name: peer.device_name,
                                hostIp: peer.ip,
                                port: peer.port,
                                adbPort: activeAdbPort,
                                pairingCode: peer.pairing_code,
                                wifiPipeKind: peer.pipe_kind,
                                securityMode: peer.security_mode,
                              });
                              setActiveTab("transfers");
                            }}
                          >
                            {isSelected ? (
                              <>
                                <Check size={13} /> Connected
                              </>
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
                      <div
                        key={dev.serial}
                        className={`rp-device-row ${isSelected ? "is-selected" : ""}`}
                      >
                        <div className="rp-device-left">
                          <div className="rp-file-badge">
                            <Cable size={16} />
                          </div>
                          <div>
                            <strong>{dev.model ?? dev.serial}</strong>
                            <div className="rp-file-sub">
                              USB ADB Tunnel {dev.local_port ? `(:${dev.local_port})` : "(Ready)"}
                            </div>
                          </div>
                        </div>
                        <div className="rp-device-right">
                          <label className="rp-check-label">
                            <input
                              type="checkbox"
                              checked={isAuto}
                              onChange={() => toggleAutoConnect(key)}
                            />
                            <span>Auto-Connect</span>
                          </label>
                          <button
                            className={isSelected ? "rp-btn-soft" : "rp-btn-forest"}
                            disabled={connectingId === key || dev.local_port == null}
                            onClick={async () => {
                              await connectTarget({
                                id: key,
                                name: dev.model ?? dev.serial,
                                hostIp: "",
                                port: 47200,
                                adbPort: dev.local_port,
                                pairingCode: null,
                                wifiPipeKind: "UsbAdb",
                                securityMode: "DirectApNoEncrypt",
                              });
                              setActiveTab("transfers");
                            }}
                          >
                            {isSelected ? "Connected" : "Connect USB"}
                          </button>
                        </div>
                      </div>
                    );
                  })}

                  {peers.length === 0 && onlineAdbDevices.length === 0 && (
                    <div className="rp-empty-queue">
                      Listening for nearby Android devices on Wi-Fi and USB...
                    </div>
                  )}
                </div>
              </section>
            </div>
          )}

          {/* ========================================================== */}
          {/* VIEW 3: LINKS (Bonding + Offline Direct 5 GHz AP Join)     */}
          {/* ========================================================== */}
          {activeTab === "links" && (
            <div className="rp-stack">
              <section className="rp-card">
                <h2>Multi-Path Bonding (Wi-Fi + USB)</h2>
                <p className="rp-muted-sm">
                  Plug in your phone over USB while connected on Wi-Fi. RailPipe splits 1 MB video
                  chunks across both pipes simultaneously (e.g., 13 MB/s 2.4 GHz Wi-Fi + 35 MB/s USB
                  2.0 = ~48 MB/s).
                </p>
                <label className="rp-check-label">
                  <input
                    type="checkbox"
                    checked={includeUsbOnSend}
                    onChange={(e) => setIncludeUsbOnSend(e.target.checked)}
                    disabled={isActive}
                  />
                  <span>Automatically bond USB ADB tunnel with Wi-Fi whenever plugged in</span>
                </label>
              </section>

              <section className="rp-card">
                <h2>Bypass 2.4 GHz Router — Join Android Direct 5 GHz AP</h2>
                <p className="rp-muted-sm">
                  Start <strong>Offline Direct 5 GHz AP</strong> on Android, copy its QR URI, and
                  paste it below to connect Windows directly at 5 GHz speeds (60–120 MB/s).
                </p>
                <div className="rp-inline-form">
                  <input
                    className="rp-text-input"
                    placeholder="railpipe://pair?..."
                    value={qrUri}
                    onChange={(e) => setQrUri(e.target.value)}
                  />
                  <button className="rp-btn-outline" onClick={() => void handleParseQr()}>
                    <QrCode size={14} /> Parse URI
                  </button>
                  {parsedQr?.ssid && (
                    <button
                      className="rp-btn-forest"
                      onClick={() => void handleJoinDirectAp()}
                      disabled={joiningAp}
                    >
                      {joiningAp ? "Joining..." : `Join ${parsedQr.ssid}`}
                    </button>
                  )}
                </div>
              </section>
            </div>
          )}

          {/* ========================================================== */}
          {/* VIEW 4: SPEED TEST                                         */}
          {/* ========================================================== */}
          {activeTab === "speedtest" && (
            <div className="rp-stack">
              <section className="rp-card">
                <div className="rp-queue-header">
                  <div>
                    <h2>Built-In Link Speed Test</h2>
                    <div className="rp-muted-sm">
                      Runs a zero-disk RAM-to-socket burst across each active link and bonded together.
                    </div>
                  </div>
                  <button
                    className="rp-btn-forest"
                    onClick={() => void handleRunSpeedTest()}
                    disabled={!connected || testingSpeed || isActive}
                  >
                    <Gauge size={14} /> {testingSpeed ? "Running..." : "Run Speed Test"}
                  </button>
                </div>

                {speedReport ? (
                  <div className="rp-speed-panel">
                    <div className="rp-speed-headline">
                      <div className="rp-big-num">
                        {speedReport.combined_mb_per_sec.toFixed(1)} <span>MB/s</span>
                      </div>
                      <span className="rp-soft-pill">{speedReport.detected_link_summary}</span>
                    </div>

                    <div className="rp-est-row">
                      <div className="rp-est-box">
                        <span>1 GB File</span>
                        <strong>~{formatSeconds(speedReport.est_1gb_sec)}</strong>
                      </div>
                      <div className="rp-est-box">
                        <span>5 GB Video</span>
                        <strong>~{formatSeconds(speedReport.est_5gb_sec)}</strong>
                      </div>
                      <div className="rp-est-box">
                        <span>10 GB Video</span>
                        <strong>~{formatSeconds(speedReport.est_10gb_sec)}</strong>
                      </div>
                    </div>

                    <div className="rp-tip-box">{speedReport.recommendation}</div>
                  </div>
                ) : (
                  <div className="rp-empty-queue">
                    {connected
                      ? `Ready to test ${connected.name}. Click Run Speed Test above.`
                      : "Connect to a device under Devices first."}
                  </div>
                )}
              </section>
            </div>
          )}

          {/* ========================================================== */}
          {/* VIEW 5: SETTINGS                                           */}
          {/* ========================================================== */}
          {activeTab === "settings" && (
            <div className="rp-stack">
              <section className="rp-card">
                <h2>Manual Host Connection</h2>
                <div className="rp-inline-form">
                  <input
                    className="rp-text-input"
                    value={manualIp}
                    onChange={(e) => setManualIp(e.target.value)}
                    placeholder="192.168.49.1"
                  />
                  <input
                    className="rp-text-input"
                    style={{ maxWidth: 100 }}
                    type="number"
                    value={manualPort}
                    onChange={(e) => setManualPort(Number(e.target.value) || 47200)}
                  />
                  <button className="rp-btn-forest" onClick={() => void handleManualConnect()}>
                    Connect
                  </button>
                </div>
              </section>

              <section className="rp-card">
                <h2>Security & Band Preference</h2>
                <div className="rp-muted-sm">
                  Active mode: <strong>{securityModeLabel(effectiveSecurityMode)}</strong>
                </div>
                <div className="rp-btn-row">
                  <button
                    className={linkMode === "shared_lan" ? "rp-btn-forest" : "rp-btn-outline"}
                    onClick={() => setLinkMode("shared_lan")}
                  >
                    <Shield size={13} /> Shared LAN (Encrypted)
                  </button>
                  <button
                    className={linkMode === "direct_ap" ? "rp-btn-forest" : "rp-btn-outline"}
                    onClick={() => setLinkMode("direct_ap")}
                  >
                    <ShieldOff size={13} /> Direct AP (Fast Plain)
                  </button>
                </div>
                {linkMode === "direct_ap" && (
                  <label className="rp-check-label">
                    <input
                      type="checkbox"
                      checked={encryptDirectAp}
                      onChange={(e) => setEncryptDirectAp(e.target.checked)}
                    />
                    <span>Force extra ChaCha20 encryption over Direct AP</span>
                  </label>
                )}
              </section>
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
