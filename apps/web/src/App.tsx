import React, { useEffect, useRef, useState } from "react";
import {
  api,
  ConflictItem,
  DefaultsResponse,
  isTauriDesktop,
  JobStatusEnvelope,
  LiveProgress
} from "./api";
import { Lang, STRINGS } from "./i18n";
import { PathPicker } from "./PathPicker";

type View = "wizard" | "history" | "advanced";
type Step = 1 | 2 | 3 | 4 | 5;

function formatBytes(n: number | null | undefined): string {
  if (n === null || n === undefined) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

function formatDuration(sec: number | null | undefined): string {
  if (sec === null || sec === undefined || !Number.isFinite(sec)) return "—";
  const s = Math.max(0, Math.round(sec));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  const remS = s % 60;
  if (m < 60) return `${m}m ${String(remS).padStart(2, "0")}s`;
  const h = Math.floor(m / 60);
  const remM = m % 60;
  return `${h}h ${String(remM).padStart(2, "0")}m`;
}

function phaseLabel(phase: string | undefined, t: Record<string, string>): string {
  switch (phase) {
    case "starting":
      return t.phaseStarting;
    case "scanning":
      return t.phaseScanning;
    case "reconciling":
      return t.phaseReconciling;
    case "assigning-layout":
      return t.phaseLayout;
    case "preflight-check":
      return t.phasePreflight;
    case "copying-and-verifying":
      return t.phaseCopying;
    case "verifying":
      return t.phaseVerifying;
    case "restoring-metadata":
      return t.phaseRestoring;
    case "completed":
      return t.phaseCompleted;
    default:
      return phase || t.phaseStarting;
  }
}

function LiveProgressPanel({
  progress,
  pct,
  indeterminate,
  filesLabel,
  t
}: {
  progress?: LiveProgress;
  pct: number;
  indeterminate: boolean;
  filesLabel: string;
  t: Record<string, string>;
}) {
  const logRef = useRef<HTMLPreElement | null>(null);
  const logs = progress?.logs ?? [];

  useEffect(() => {
    if (logRef.current) {
      logRef.current.scrollTop = logRef.current.scrollHeight;
    }
  }, [logs.length]);

  const rawBytesDone = progress?.bytes_done ?? 0;
  const bytesTotal = progress?.bytes_total ?? 0;
  const bytesDone = bytesTotal > 0 ? Math.min(rawBytesDone, bytesTotal) : rawBytesDone;
  const speed = progress?.bytes_per_sec ?? 0;

  return (
    <div>
      <div className="live-phase-row">
        <span className="live-phase-pill">
          <span className="pulse-dot" />
          <span>{phaseLabel(progress?.phase, t)}</span>
        </span>
        {!indeterminate && <strong>{pct}%</strong>}
      </div>

      <div className="progress-track" aria-label="Progress">
        <div
          className={`progress-fill ${indeterminate ? "indeterminate" : ""}`}
          style={indeterminate ? undefined : { width: `${pct}%` }}
        />
      </div>

      <div className="stat-grid" style={{ marginTop: "0.9rem" }}>
        <div className="stat">
          <div className="s-label">{t.liveFiles}</div>
          <div className="s-val" style={{ fontSize: "1.15rem" }}>
            {filesLabel}
          </div>
        </div>
        <div className="stat">
          <div className="s-label">{t.liveData}</div>
          <div className="s-val" style={{ fontSize: "1.15rem" }}>
            {bytesTotal > 0
              ? `${formatBytes(bytesDone)} / ${formatBytes(bytesTotal)}`
              : formatBytes(bytesDone)}
          </div>
        </div>
        <div className="stat">
          <div className="s-label">{t.liveSpeed}</div>
          <div className="s-val" style={{ fontSize: "1.15rem" }}>
            {speed > 0 ? `${formatBytes(speed)}/s` : "—"}
          </div>
        </div>
        <div className="stat">
          <div className="s-label">
            {progress?.eta_seconds != null ? t.liveEta : t.liveElapsed}
          </div>
          <div className="s-val" style={{ fontSize: "1.15rem" }}>
            {progress?.eta_seconds != null
              ? formatDuration(progress.eta_seconds)
              : formatDuration(progress?.elapsed_seconds ?? 0)}
          </div>
        </div>
      </div>

      {progress?.current_item && (
        <div className="current-file-box">
          <div className="cf-label">{t.liveCurrentFile}</div>
          <div className="cf-path" title={progress.current_item}>
            {progress.current_item}
          </div>
        </div>
      )}

      <div className="live-log-wrap">
        <div className="live-log-head">{t.liveLogTitle}</div>
        <pre ref={logRef} className="live-log">
          {logs.length > 0 ? logs.join("\n") : t.liveWaitingLog}
        </pre>
      </div>
    </div>
  );
}

function baseName(p: string): string {
  const clean = p.replace(/\/+$/, "");
  const parts = clean.split("/");
  return parts[parts.length - 1] || clean;
}

function downloadTextFile(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function App() {
  const desktop = isTauriDesktop();
  const [lang, setLang] = useState<Lang>(() =>
    navigator.language?.toLowerCase().startsWith("en") ? "en" : "es"
  );
  const [theme, setTheme] = useState<"light" | "dark">(() =>
    window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light"
  );
  const [view, setView] = useState<View>("wizard");
  const [step, setStep] = useState<Step>(1);
  const [token, setToken] = useState<string>(() => sessionStorage.getItem("af_token") ?? "");

  // Environment defaults & history
  const [defaults, setDefaults] = useState<DefaultsResponse | null>(null);
  const [history, setHistory] = useState<JobStatusEnvelope[]>([]);
  const [webPicker, setWebPicker] = useState<"source-files" | "source-folder" | "dest" | null>(
    null
  );

  // Wizard state
  const [sourceKind, setSourceKind] = useState<"google-takeout" | "local" | "apple-photos">(
    "google-takeout"
  );
  const [inputs, setInputs] = useState<string[]>([]);
  const [manualInput, setManualInput] = useState("");
  const [account, setAccount] = useState("Familia");
  const [destination, setDestination] = useState("");
  const [job, setJob] = useState("");
  const [previousJob, setPreviousJob] = useState("");
  const [template, setTemplate] = useState("year-month");
  const [profile, setProfile] = useState("balanced");
  const [consolidateExact, setConsolidateExact] = useState(false);
  const [quarantineErrors, setQuarantineErrors] = useState(true);
  const [continueOnError, setContinueOnError] = useState(false);
  const [fastPreflight, setFastPreflight] = useState(true);
  const [maxBandwidthMbps, setMaxBandwidthMbps] = useState<string>("");

  // Optional push targets (Step 5)
  const [immichUrl, setImmichUrl] = useState("");
  const [immichKey, setImmichKey] = useState("");
  const [immichAlbums, setImmichAlbums] = useState(true);
  const [sftpHost, setSftpHost] = useState("");
  const [sftpPort, setSftpPort] = useState("22");
  const [sftpDir, setSftpDir] = useState("");

  // Live job state
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ kind: "ok" | "err" | "warn"; text: string } | null>(null);
  const [statusEnv, setStatusEnv] = useState<JobStatusEnvelope | null>(null);
  const [conflicts, setConflicts] = useState<ConflictItem[]>([]);
  const [dedupSummary, setDedupSummary] = useState<Record<string, unknown> | null>(null);
  const [confirmDeleteJob, setConfirmDeleteJob] = useState<string | null>(null);

  // Advanced panel state
  const [doctorJson, setDoctorJson] = useState<Record<string, unknown> | null>(null);
  const [reportFormat, setReportFormat] = useState("markdown");
  const [redact, setRedact] = useState(false);
  const [advOutput, setAdvOutput] = useState("");

  const t = STRINGS[lang];

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  // Load defaults & past jobs automatically on startup (or when token is entered in Web mode)
  const loadEnvironment = async (tok: string) => {
    if (!desktop && tok.trim().length < 8) return;
    try {
      const [defs, jobsRes] = await Promise.all([api.defaults(tok), api.listJobs(tok)]);
      setDefaults(defs);
      if (!job && defs.suggested_job) setJob(defs.suggested_job);
      setHistory(jobsRes.jobs);
    } catch {
      // Ignore until user enters a valid web token
    }
  };

  useEffect(() => {
    void loadEnvironment(token);
  }, [token]);

  // Live polling while any background job (`plan`, `migrate`, `verify`, `restore-batch`) is running
  const activeTask = statusEnv?.active_task ?? null;
  const isRunning = activeTask?.state === "running";
  const isPlanning = isRunning && activeTask?.operation === "plan";
  const isMigrating = isRunning && activeTask?.operation === "migrate";
  const isPostRunning =
    isRunning && (activeTask?.operation === "verify" || activeTask?.operation === "restore-batch");

  useEffect(() => {
    if (!isRunning || !job) return;
    let cancelled = false;
    const poll = async () => {
      try {
        const next = await api.status(token, job);
        if (cancelled) return;
        setStatusEnv(next);
        const task = next.active_task;
        if (!task || task.state === "running") return;

        if (task.operation === "plan") {
          if (task.state === "completed") {
            setStep(3);
            try {
              const c = await api.conflicts(token, job);
              if (!cancelled) setConflicts(c.conflicts);
            } catch {
              if (!cancelled) setConflicts([]);
            }
            void loadEnvironment(token);
          } else if (task.state === "error") {
            const errText = task.error ?? "Analysis stopped with an error.";
            const userCancelled = errText.toLowerCase().includes("cancelled by user");
            setNotice({
              kind: userCancelled ? "warn" : "err",
              text: userCancelled ? t.cancelledMsg : errText
            });
            if (defaults?.state_root) {
              const secs = Math.floor(Date.now() / 1000);
              setJob(`${defaults.state_root}/migracion-${secs}`);
            }
          }
        } else if (task.operation === "migrate") {
          if (task.state === "completed") {
            setNotice({ kind: "ok", text: t.s5Title });
            setStep(5);
            void loadEnvironment(token);
          } else if (task.state === "error") {
            const errText = task.error ?? "Migration stopped with an error.";
            const userCancelled = errText.toLowerCase().includes("cancelled by user");
            setNotice({
              kind: userCancelled ? "warn" : "err",
              text: userCancelled ? t.pauseSafeNote : errText
            });
          }
        } else if (task.operation === "verify") {
          if (task.state === "completed") {
            setNotice({
              kind: "ok",
              text:
                lang === "es"
                  ? "Comprobación SHA-256 superada: todos los archivos coinciden."
                  : "SHA-256 check passed: every file matches."
            });
            void loadEnvironment(token);
          } else if (task.state === "error") {
            const errText = task.error ?? "Verification failed.";
            const userCancelled = errText.toLowerCase().includes("cancelled by user");
            setNotice({
              kind: userCancelled ? "warn" : "err",
              text: userCancelled ? t.cancelledMsg : errText
            });
          }
        } else if (task.operation === "restore-batch") {
          if (task.state === "completed") {
            const res = task.result ?? {};
            const emb = Number(res.restored_embedded ?? 0);
            const xmp = Number(res.exported_xmp_fallback ?? 0);
            setNotice({
              kind: "ok",
              text:
                lang === "es"
                  ? `Metadatos restaurados: ${emb} en copias Derivatives/ y ${xmp} como archivos XMP en Sidecars/.`
                  : `Metadata restored: ${emb} in Derivatives/ and ${xmp} as XMP sidecars.`
            });
            void loadEnvironment(token);
          } else if (task.state === "error") {
            const errText = task.error ?? "Metadata restore stopped.";
            const userCancelled = errText.toLowerCase().includes("cancelled by user");
            setNotice({
              kind: userCancelled ? "warn" : "err",
              text: userCancelled ? t.cancelledMsg : errText
            });
          }
        }
      } catch {
        // transient poll error ignored
      }
    };
    const timer = setInterval(() => void poll(), 400);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [isRunning, job, token]);

  // Native Desktop Drag & Drop listener (auto-expands archive folders in Step 1)
  useEffect(() => {
    if (!desktop) return;
    const onDrop = (ev: Event) => {
      const detail = (ev as CustomEvent<string[]>).detail;
      if (!Array.isArray(detail) || detail.length === 0) return;
      if (view !== "wizard" || step !== 1) return;
      void (async () => {
        for (const p of detail) {
          if (sourceKind === "apple-photos") {
            addInputs([p]);
          } else {
            await addSourcePathWithAutoExpand(p);
          }
        }
      })();
    };
    window.addEventListener("af-file-drop", onDrop);
    return () => window.removeEventListener("af-file-drop", onDrop);
  }, [desktop, view, step, sourceKind, token, lang]);

  const saveToken = (v: string) => {
    setToken(v);
    sessionStorage.setItem("af_token", v);
  };

  const addInputs = (paths: string[]) => {
    setInputs((prev) => {
      const next = [...prev];
      for (const p of paths) {
        if (p && !next.includes(p)) next.push(p);
      }
      return next;
    });
  };

  const handlePickSourceFiles = async () => {
    setNotice(null);
    if (desktop) {
      try {
        const picked = await api.pickFiles(t.pickFiles);
        addInputs(picked);
      } catch (e) {
        setNotice({ kind: "err", text: e instanceof Error ? e.message : String(e) });
      }
    } else {
      setWebPicker("source-files");
    }
  };

  const addSourcePathWithAutoExpand = async (rawPath: string) => {
    const clean = rawPath.trim();
    if (!clean) return;
    try {
      const expanded = await api.expandSource(token, clean);
      if (expanded.expanded && expanded.paths.length > 0) {
        addInputs(expanded.paths);
        setNotice({
          kind: "ok",
          text:
            lang === "es"
              ? `Se detectaron automáticamente ${expanded.paths.length} archivo(s) comprimido(s) dentro de «${baseName(clean)}».`
              : `Automatically detected ${expanded.paths.length} archive file(s) inside “${baseName(clean)}”.`
        });
        return;
      }
    } catch {
      // Fall back to adding the path directly; backend also expands on plan.
    }
    addInputs([clean]);
  };

  const handlePickSourceFolder = async () => {
    setNotice(null);
    if (desktop) {
      try {
        const folder = await api.pickFolder(t.pickFolder);
        if (folder) {
          if (sourceKind === "apple-photos") {
            addInputs([folder]);
          } else {
            await addSourcePathWithAutoExpand(folder);
          }
        }
      } catch (e) {
        setNotice({ kind: "err", text: e instanceof Error ? e.message : String(e) });
      }
    } else {
      setWebPicker("source-folder");
    }
  };

  const handlePickDestFolder = async () => {
    setNotice(null);
    if (desktop) {
      try {
        const folder = await api.pickFolder(t.chooseDestBtn);
        if (folder) setDestination(folder);
      } catch (e) {
        setNotice({ kind: "err", text: e instanceof Error ? e.message : String(e) });
      }
    } else {
      setWebPicker("dest");
    }
  };

  async function runAction<T>(fn: () => Promise<T>, okMsg?: string): Promise<T | null> {
    setBusy(true);
    setNotice(null);
    try {
      const res = await fn();
      if (okMsg) setNotice({ kind: "ok", text: okMsg });
      return res;
    } catch (e) {
      setNotice({ kind: "err", text: e instanceof Error ? e.message : String(e) });
      return null;
    } finally {
      setBusy(false);
    }
  }

  const handleAnalyze = async () => {
    const jobTarget = job.trim() || defaults?.suggested_job || "";
    const res = await runAction(() =>
      api.plan(token, {
        job: jobTarget,
        destination: destination.trim(),
        account: account.trim() || "Familia",
        inputs,
        consolidate_exact: consolidateExact,
        quarantine_errors: quarantineErrors,
        template,
        source_kind: sourceKind,
        previous_job: previousJob.trim() || undefined
      })
    );
    if (res) {
      setJob(res.job);
      setStatusEnv({
        job: res.job,
        status: res.status ?? null,
        active_task: {
          operation: "plan",
          state: "running",
          progress: {
            phase: "starting",
            current_item: "",
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            elapsed_seconds: 0,
            bytes_per_sec: 0,
            eta_seconds: null,
            logs: []
          }
        }
      });
    }
  };

  const handleCancelPlan = async () => {
    await runAction(() => api.cancel(token, job), t.cancellingMsg);
  };

  const handleResolveConflict = async (sidecar: number, media: number) => {
    await runAction(() => api.resolve(token, { job, sidecar, media }));
    const [c, st] = await Promise.all([api.conflicts(token, job), api.status(token, job)]);
    setConflicts(c.conflicts);
    setStatusEnv(st);
  };

  const handleStartMigration = async () => {
    const bw = maxBandwidthMbps.trim() ? Number(maxBandwidthMbps) : null;
    const res = await runAction(() =>
      api.migrate(token, {
        job,
        profile,
        continue_on_error: continueOnError,
        max_bandwidth_mbps: bw && bw > 0 ? bw : null,
        fast_preflight: fastPreflight
      })
    );
    if (res) {
      setStep(4);
      const st = await api.status(token, job);
      setStatusEnv(st);
      if (st.active_task?.operation === "migrate" && st.active_task?.state === "completed") {
        setStep(5);
      }
    }
  };

  const handlePause = async () => {
    await runAction(() => api.cancel(token, job), t.cancellingMsg);
  };

  const handleDeleteHistoryJob = async (targetJob: string) => {
    const res = await runAction(() => api.deleteJob(token, targetJob), t.histDeletedMsg);
    if (res) {
      setConfirmDeleteJob(null);
      setHistory((prev) => prev.filter((h) => h.job !== targetJob));
      if (job === targetJob) {
        setStatusEnv(null);
        setConflicts([]);
        setDedupSummary(null);
        if (defaults?.state_root) {
          const secs = Math.floor(Date.now() / 1000);
          setJob(`${defaults.state_root}/migracion-${secs}`);
        } else {
          setJob("");
        }
        if (step >= 3) setStep(1);
      }
      void loadEnvironment(token);
    }
  };

  const handleRebind = async (targetJob = job) => {
    if (!targetJob) return;
    const res = await runAction(() => api.rebindDestination(token, targetJob), t.rebindOk);
    if (res && targetJob === job) {
      setStatusEnv(res);
    }
    void loadEnvironment(token);
  };

  const handleVerify = async (targetJob = job) => {
    if (!targetJob) return;
    if (targetJob !== job) setJob(targetJob);
    const res = await runAction(() => api.verify(token, targetJob));
    if (res) {
      const st = await api.status(token, targetJob);
      setStatusEnv(st);
    }
  };

  const handleOpenJobFromHistory = async (entry: JobStatusEnvelope) => {
    setJob(entry.job);
    setStatusEnv(entry);
    setView("wizard");
    const c = entry.status?.counts;
    if (c && c.planned_files > 0 && c.verified_files >= c.planned_files && c.failed_files === 0) {
      setStep(5);
    } else if ((c && c.verified_files > 0) || entry.active_task?.state === "running") {
      setStep(4);
    } else {
      setStep(3);
      try {
        const conf = await api.conflicts(token, entry.job);
        setConflicts(conf.conflicts);
      } catch {
        setConflicts([]);
      }
    }
  };

  const handleDownloadHtmlReport = async () => {
    const html = await runAction(() => api.report(token, job, "html", false));
    if (html) {
      downloadTextFile("archiveferry-report.html", html, "text/html;charset=utf-8");
      setNotice({
        kind: "ok",
        text: lang === "es" ? "Informe HTML descargado." : "HTML report downloaded."
      });
    }
  };

  const handleRestoreBatch = async () => {
    const res = await runAction(() => api.restoreBatch(token, job));
    if (res) {
      const st = await api.status(token, job);
      setStatusEnv(st);
    }
  };

  const handlePushImmich = async () => {
    if (!immichUrl.trim() || !immichKey.trim()) return;
    const res = await runAction(() =>
      api.pushImmich(token, {
        job,
        url: immichUrl.trim(),
        api_key: immichKey.trim(),
        create_albums: immichAlbums
      })
    );
    if (res) {
      setImmichKey("");
      setNotice({
        kind: "ok",
        text:
          lang === "es"
            ? `Subida a Immich completada: ${res.uploaded ?? 0} subidos, ${res.duplicates ?? 0} ya existentes.`
            : `Immich upload complete: ${res.uploaded ?? 0} uploaded, ${res.duplicates ?? 0} duplicates.`
      });
    }
  };

  const handlePushSftp = async () => {
    if (!sftpHost.trim() || !sftpDir.trim()) return;
    const portNum = Math.max(1, Math.min(65535, Number(sftpPort) || 22));
    const res = await runAction(() =>
      api.pushSftp(token, {
        job,
        host: sftpHost.trim(),
        port: portNum,
        remote_dir: sftpDir.trim()
      })
    );
    if (res) {
      setNotice({
        kind: "ok",
        text:
          lang === "es"
            ? `Envío por SFTP completado (${res.transferred ?? 0} archivos).`
            : `SFTP push complete (${res.transferred ?? 0} files).`
      });
    }
  };

  const handleExportAlbums = async () => {
    const res = await runAction(() => api.exportAlbums(token, job, "manifests"));
    if (res) {
      const count = Number(res.exported_manifests ?? 0);
      setNotice({
        kind: "ok",
        text:
          lang === "es"
            ? `Se guardaron ${count} manifiesto(s) de álbumes en Albums/.`
            : `Exported ${count} album manifest(s) under Albums/.`
      });
    }
  };

  const handleDedupSummary = async () => {
    const res = await runAction(() => api.dedup(token, job));
    if (res) setDedupSummary(res);
  };

  const startFreshWizard = () => {
    setInputs([]);
    setStatusEnv(null);
    setConflicts([]);
    setDedupSummary(null);
    setNotice(null);
    setStep(1);
    setView("wizard");
    void loadEnvironment(token).then(() => {
      if (defaults?.suggested_job) {
        const secs = Math.floor(Date.now() / 1000);
        setJob(`${defaults.state_root}/migracion-${secs}`);
      }
    });
  };

  const counts = statusEnv?.status?.counts;
  const liveProgress = activeTask?.progress;
  const pct = (() => {
    if (liveProgress) {
      const filesIncomplete =
        liveProgress.files_total > 0 && liveProgress.files_done < liveProgress.files_total;
      let raw = 0;
      if (liveProgress.bytes_total > 0) {
        raw = Math.round((liveProgress.bytes_done / liveProgress.bytes_total) * 100);
      } else if (liveProgress.files_total > 0) {
        raw = Math.round((liveProgress.files_done / liveProgress.files_total) * 100);
      }
      const clamped = Math.max(0, Math.min(100, raw));
      return filesIncomplete ? Math.min(99, clamped) : clamped;
    }
    if (counts && counts.planned_files > 0) {
      const raw = Math.round((counts.verified_files / counts.planned_files) * 100);
      return counts.verified_files < counts.planned_files ? Math.min(99, raw) : Math.min(100, raw);
    }
    return 0;
  })();

  return (
    <div>
      <header className="topbar">
        <div className="brand">
          <img
            src="/mark.svg"
            width="42"
            height="42"
            alt="ArchiveFerry"
            className="brand-logo"
          />
          <div>
            <h1>ArchiveFerry</h1>
            <p>{t.tagline}</p>
          </div>
        </div>

        <nav className="nav-pills" aria-label="Primary navigation">
          <button className={view === "wizard" ? "active" : ""} onClick={() => setView("wizard")}>
            {t.navWizard}
          </button>
          <button
            className={view === "history" ? "active" : ""}
            onClick={() => {
              setView("history");
              void loadEnvironment(token);
            }}
          >
            {t.navHistory} {history.length > 0 ? `(${history.length})` : ""}
          </button>
          <button
            className={view === "advanced" ? "active" : ""}
            onClick={() => setView("advanced")}
          >
            {t.navAdvanced}
          </button>
        </nav>

        <div className="controls">
          <button className="ghost" onClick={() => setLang(lang === "es" ? "en" : "es")}>
            {lang === "es" ? "EN" : "ES"}
          </button>
          <button
            className="ghost"
            onClick={() => setTheme(theme === "light" ? "dark" : "light")}
          >
            {theme === "light" ? "🌙" : "☀️"}
          </button>
        </div>
      </header>

      <main className="container">
        {!desktop && !defaults && (
          <section className="card">
            <h2 className="card-title">{t.webTokenTitle}</h2>
            <p className="card-sub">{t.webTokenHelp}</p>
            <input
              type="password"
              value={token}
              onChange={(e) => saveToken(e.target.value)}
              placeholder={t.webTokenPlaceholder}
            />
          </section>
        )}

        {notice && (
          <div className={`banner ${notice.kind}`}>
            <div>{notice.text}</div>
            {notice.kind === "err" &&
              notice.text.toLowerCase().includes("destination identity changed") &&
              job && (
                <div className="row" style={{ marginTop: "0.6rem" }}>
                  <span style={{ fontSize: "0.82rem" }}>{t.rebindHint}</span>
                  <button disabled={busy} onClick={() => void handleRebind(job)}>
                    🔄 {t.rebindBtn}
                  </button>
                </div>
              )}
          </div>
        )}

        {/* ===================== WIZARD VIEW ===================== */}
        {view === "wizard" && (
          <>
            <div className="stepper" role="list">
              {(
                [
                  [1, t.step1Short],
                  [2, t.step2Short],
                  [3, t.step3Short],
                  [4, t.step4Short],
                  [5, t.step5Short]
                ] as Array<[Step, string]>
              ).map(([n, label]) => (
                <div
                  key={n}
                  role="listitem"
                  className={`step-pill ${step === n ? "active" : ""} ${step > n ? "done" : ""}`}
                  onClick={() => {
                    if (n < step && !isRunning) setStep(n);
                  }}
                >
                  <span className="num">{step > n ? "✓" : n}</span>
                  <span>{label}</span>
                </div>
              ))}
            </div>

            {/* STEP 1: SOURCE */}
            {step === 1 && (
              <section className="card">
                <h2 className="card-title">{t.s1Title}</h2>
                <p className="card-sub">{t.s1Sub}</p>

                <div className="choice-grid">
                  <button
                    className={`choice-card ${sourceKind === "google-takeout" ? "selected" : ""}`}
                    onClick={() => setSourceKind("google-takeout")}
                  >
                    <span className="icon">📦</span>
                    <span className="title">{t.srcTakeoutTitle}</span>
                    <span className="desc">{t.srcTakeoutDesc}</span>
                  </button>
                  <button
                    className={`choice-card ${sourceKind === "local" ? "selected" : ""}`}
                    onClick={() => setSourceKind("local")}
                  >
                    <span className="icon">🗂️</span>
                    <span className="title">{t.srcFolderTitle}</span>
                    <span className="desc">{t.srcFolderDesc}</span>
                  </button>
                  <button
                    className={`choice-card ${sourceKind === "apple-photos" ? "selected" : ""}`}
                    onClick={() => setSourceKind("apple-photos")}
                  >
                    <span className="icon">🍎</span>
                    <span className="title">{t.srcAppleTitle}</span>
                    <span className="desc">{t.srcAppleDesc}</span>
                  </button>
                </div>

                {sourceKind === "google-takeout" && (
                  <details className="helper">
                    <summary>{t.takeoutHelpToggle}</summary>
                    <ol>
                      <li>{t.takeoutHelp1}</li>
                      <li>{t.takeoutHelp2}</li>
                      <li>{t.takeoutHelp3}</li>
                    </ol>
                  </details>
                )}

                <div className="row">
                  {sourceKind !== "apple-photos" && (
                    <button className="primary big-action" onClick={handlePickSourceFiles}>
                      <span>📄</span>
                      <span>{t.pickFiles}</span>
                    </button>
                  )}
                  <button
                    className={sourceKind === "apple-photos" ? "primary big-action" : "big-action"}
                    onClick={handlePickSourceFolder}
                  >
                    <span>📁</span>
                    <span>{t.pickFolder}</span>
                  </button>
                  {sourceKind === "apple-photos" && defaults?.apple_photos_detected && (
                    <button
                      className="big-action"
                      onClick={() => addInputs([defaults.apple_photos_detected!])}
                    >
                      <span>✨</span>
                      <span>{t.useDetectedApple}</span>
                    </button>
                  )}
                </div>

                {desktop && <div className="drop-hint">⬇️ {t.dropHint}</div>}

                <div className="chip-list">
                  {inputs.length === 0 ? (
                    <div className="banner warn" style={{ marginTop: "0.75rem", marginBottom: 0 }}>
                      {t.noSourcesYet}
                    </div>
                  ) : (
                    inputs.map((p) => (
                      <div key={p} className="chip">
                        <div className="chip-meta">
                          <span className="chip-name">{baseName(p)}</span>
                          <span className="chip-path">{p}</span>
                        </div>
                        <button
                          className="ghost"
                          aria-label="Remove"
                          onClick={() => setInputs((prev) => prev.filter((x) => x !== p))}
                        >
                          ✕
                        </button>
                      </div>
                    ))
                  )}
                </div>

                <details className="helper" style={{ marginTop: "1rem" }}>
                  <summary>{t.manualPathToggle}</summary>
                  <div className="row" style={{ marginTop: "0.65rem" }}>
                    <input
                      type="text"
                      style={{ flex: 1 }}
                      value={manualInput}
                      onChange={(e) => setManualInput(e.target.value)}
                      placeholder="/Users/…/Downloads/takeout-001.zip"
                    />
                    <button
                      onClick={() => {
                        if (manualInput.trim()) {
                          const p = manualInput.trim();
                          setManualInput("");
                          if (sourceKind === "apple-photos") {
                            addInputs([p]);
                          } else {
                            void addSourcePathWithAutoExpand(p);
                          }
                        }
                      }}
                    >
                      {t.addPathBtn}
                    </button>
                  </div>
                </details>

                <div className="footer-nav">
                  <span />
                  <button
                    className="primary big-action"
                    disabled={inputs.length === 0}
                    onClick={() => {
                      setNotice(null);
                      setStep(2);
                    }}
                  >
                    {t.nextToDest}
                  </button>
                </div>
              </section>
            )}

            {/* STEP 2: DESTINATION & OPTIONAL POLICIES (OR LIVE ANALYSIS PROGRESS) */}
            {step === 2 && isPlanning && (
              <section className="card">
                <h2 className="card-title">{t.analyzingTitle}</h2>
                <p className="card-sub">{t.analyzingSub}</p>

                <LiveProgressPanel
                  progress={liveProgress}
                  pct={pct}
                  indeterminate={(liveProgress?.bytes_total ?? 0) === 0}
                  filesLabel={
                    liveProgress && liveProgress.files_total > 0
                      ? `${liveProgress.files_done} / ${liveProgress.files_total}`
                      : String(liveProgress?.files_done ?? 0)
                  }
                  t={t}
                />

                <div className="footer-nav">
                  <button className="danger big-action" disabled={busy} onClick={handleCancelPlan}>
                    ⏹ {t.cancelAnalyzeBtn}
                  </button>
                  <span style={{ fontSize: "0.82rem", color: "var(--muted)" }}>
                    🔒 {t.safetyBanner}
                  </span>
                </div>
              </section>
            )}

            {step === 2 && !isPlanning && (
              <section className="card">
                <h2 className="card-title">{t.s2Title}</h2>
                <p className="card-sub">{t.s2Sub}</p>

                <div className="banner ok">🔒 {t.safetyBanner}</div>

                {defaults && defaults.mounted_volumes.length > 0 && (
                  <>
                    <div style={{ fontSize: "0.85rem", fontWeight: 600, marginBottom: "0.5rem" }}>
                      {t.detectedDrives}
                    </div>
                    <div className="volume-grid">
                      {defaults.mounted_volumes.map((v) => (
                        <button
                          key={v.path}
                          className={`volume-card ${destination.startsWith(v.path) ? "selected" : ""}`}
                          onClick={() => setDestination(`${v.path}/ArchiveFerry`)}
                        >
                          <div className="v-name">💾 {v.name}</div>
                          {v.available_bytes != null && (
                            <div className="v-free">
                              {formatBytes(v.available_bytes)} {t.freeSpace}
                            </div>
                          )}
                        </button>
                      ))}
                    </div>
                  </>
                )}

                <div className="row" style={{ marginBottom: "0.9rem" }}>
                  <button className="primary big-action" onClick={handlePickDestFolder}>
                    <span>📁</span>
                    <span>{t.chooseDestBtn}</span>
                  </button>
                </div>

                {destination && (
                  <div className="chip" style={{ marginBottom: "1rem" }}>
                    <div className="chip-meta">
                      <span className="chip-name">
                        {t.destSelected}: {baseName(destination)}
                      </span>
                      <span className="chip-path">{destination}</span>
                      <span className="chip-path">{t.destHint}</span>
                    </div>
                  </div>
                )}

                <label className="field">
                  <span>{t.accountLabel}</span>
                  <input
                    type="text"
                    value={account}
                    onChange={(e) => setAccount(e.target.value)}
                    placeholder={t.accountPlaceholder}
                  />
                </label>

                <details className="helper">
                  <summary>{t.advancedToggle}</summary>
                  <div style={{ marginTop: "0.85rem" }}>
                    <label className="field">
                      <span>{t.templateLabel}</span>
                      <select value={template} onChange={(e) => setTemplate(e.target.value)}>
                        <option value="year-month">{t.tplYM}</option>
                        <option value="year-month-day">{t.tplYMD}</option>
                        <option value="original-path">{t.tplOrig}</option>
                      </select>
                    </label>
                    <label className="field">
                      <span>{t.profileLabel}</span>
                      <select value={profile} onChange={(e) => setProfile(e.target.value)}>
                        <option value="eco">{t.profEco}</option>
                        <option value="balanced">{t.profBalanced}</option>
                        <option value="performance">{t.profFast}</option>
                      </select>
                    </label>
                    <label className="field">
                      <span>{t.bandwidthLabel}</span>
                      <select
                        value={maxBandwidthMbps}
                        onChange={(e) => setMaxBandwidthMbps(e.target.value)}
                      >
                        <option value="">{t.bwUnlimited}</option>
                        <option value="20">20 MB/s</option>
                        <option value="50">50 MB/s</option>
                        <option value="100">100 MB/s</option>
                      </select>
                    </label>
                    <label className="check">
                      <input
                        type="checkbox"
                        checked={fastPreflight}
                        onChange={(e) => setFastPreflight(e.target.checked)}
                      />
                      <span>{t.optFastPreflight}</span>
                    </label>
                    <label className="check">
                      <input
                        type="checkbox"
                        checked={consolidateExact}
                        onChange={(e) => setConsolidateExact(e.target.checked)}
                      />
                      <span>{t.optConsolidate}</span>
                    </label>
                    <label className="check">
                      <input
                        type="checkbox"
                        checked={quarantineErrors}
                        onChange={(e) => setQuarantineErrors(e.target.checked)}
                      />
                      <span>{t.optQuarantine}</span>
                    </label>
                    <label className="check">
                      <input
                        type="checkbox"
                        checked={continueOnError}
                        onChange={(e) => setContinueOnError(e.target.checked)}
                      />
                      <span>{t.optContinue}</span>
                    </label>
                    {history.length > 0 && (
                      <label className="field" style={{ marginTop: "0.65rem" }}>
                        <span>{t.optIncremental}</span>
                        <select
                          value={previousJob}
                          onChange={(e) => setPreviousJob(e.target.value)}
                        >
                          <option value="">{t.optIncrementalNone}</option>
                          {history
                            .filter((h) => h.status !== null)
                            .map((h) => (
                              <option key={h.job} value={h.job}>
                                {h.status!.account} — {baseName(h.job)} (
                                {h.status!.counts.verified_files} {t.verifiedOf})
                              </option>
                            ))}
                        </select>
                      </label>
                    )}
                    <label className="field">
                      <span>{t.jobPathLabel}</span>
                      <input
                        type="text"
                        value={job}
                        onChange={(e) => setJob(e.target.value)}
                      />
                    </label>
                  </div>
                </details>

                <div className="footer-nav">
                  <button onClick={() => setStep(1)}>{t.back}</button>
                  <button
                    className="primary big-action"
                    disabled={busy || !destination.trim()}
                    onClick={handleAnalyze}
                  >
                    {busy ? t.analyzingBtn : t.analyzeBtn}
                  </button>
                </div>
              </section>
            )}

            {/* STEP 3: HUMAN REVIEW & CONFLICT RESOLUTION */}
            {step === 3 && counts && (
              <section className="card">
                <h2 className="card-title">{t.s3Title}</h2>
                <p className="card-sub">{t.s3Sub}</p>

                <div className="stat-grid">
                  <div className="stat">
                    <div className="s-label">{t.statFiles}</div>
                    <div className="s-val">{counts.planned_files}</div>
                  </div>
                  <div className="stat">
                    <div className="s-label">{t.statSize}</div>
                    <div className="s-val">{formatBytes(counts.planned_output_bytes)}</div>
                  </div>
                  <div className="stat">
                    <div className="s-label">{t.statFree}</div>
                    <div className="s-val">
                      {formatBytes(statusEnv?.status?.destination_available_bytes)}
                    </div>
                  </div>
                  <div className="stat">
                    <div className="s-label">{t.statDoubts}</div>
                    <div className="s-val">{counts.unresolved_sidecars}</div>
                  </div>
                </div>

                {(counts.photos !== undefined ||
                  counts.videos !== undefined ||
                  counts.albums !== undefined ||
                  (counts.quarantined_entries ?? 0) > 0) && (
                  <div className="stat-grid">
                    <div className="stat">
                      <div className="s-label">📷 {t.statPhotos}</div>
                      <div className="s-val" style={{ fontSize: "1.15rem" }}>
                        {counts.photos ?? 0}
                      </div>
                    </div>
                    <div className="stat">
                      <div className="s-label">🎬 {t.statVideos}</div>
                      <div className="s-val" style={{ fontSize: "1.15rem" }}>
                        {counts.videos ?? 0}
                      </div>
                    </div>
                    <div className="stat">
                      <div className="s-label">📚 {t.statAlbums}</div>
                      <div className="s-val" style={{ fontSize: "1.15rem" }}>
                        {counts.albums ?? 0}
                      </div>
                    </div>
                    <div className="stat">
                      <div className="s-label">🛡️ {t.statQuarantine}</div>
                      <div className="s-val" style={{ fontSize: "1.15rem" }}>
                        {counts.quarantined_entries ?? 0}
                      </div>
                    </div>
                  </div>
                )}

                {statusEnv?.status?.space_sufficient === false ? (
                  <div className="banner err">⚠️ {t.spaceLow}</div>
                ) : (
                  <div className="banner ok">✅ {t.spaceOk}</div>
                )}

                {conflicts.length === 0 ? (
                  <div className="banner ok">✅ {t.doubtsZero}</div>
                ) : (
                  <div className="banner warn">
                    <strong>{t.doubtsSomeTitle}</strong>
                    <p style={{ margin: "0.35rem 0 0.75rem" }}>{t.doubtsSomeDesc}</p>
                    {conflicts.map((c) => (
                      <div key={c.sidecar_id} className="chip" style={{ marginBottom: "0.5rem" }}>
                        <div className="chip-meta">
                          <span className="chip-name">{baseName(c.path)}</span>
                          {(c.title || c.capture_epoch_utc) && (
                            <span className="chip-path">
                              {c.title ? `JSON: ${c.title}` : ""}
                              {c.title && c.capture_epoch_utc ? " · " : ""}
                              {c.capture_epoch_utc
                                ? new Date(c.capture_epoch_utc * 1000).toISOString().slice(0, 10)
                                : ""}
                            </span>
                          )}
                          <div className="row" style={{ marginTop: "0.4rem" }}>
                            {c.candidates.map((cand) => (
                              <button
                                key={cand.media_id}
                                disabled={busy}
                                onClick={() => handleResolveConflict(c.sidecar_id, cand.media_id)}
                              >
                                {t.assignBtn} {baseName(cand.path)} ({formatBytes(cand.bytes)})
                              </button>
                            ))}
                          </div>
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                <div className="footer-nav">
                  <button onClick={() => setStep(2)}>{t.back}</button>
                  <button
                    className="primary big-action"
                    disabled={busy || statusEnv?.status?.space_sufficient === false}
                    onClick={handleStartMigration}
                  >
                    {t.startCopyBtn}
                  </button>
                </div>
              </section>
            )}

            {/* STEP 4: LIVE PROGRESS */}
            {step === 4 && (
              <section className="card">
                <h2 className="card-title">{t.s4Title}</h2>
                <p className="card-sub">{t.s4Sub}</p>

                <LiveProgressPanel
                  progress={activeTask?.operation === "migrate" ? liveProgress : undefined}
                  pct={activeTask?.operation === "migrate" ? pct : (counts && counts.planned_files > 0 ? Math.min(100, Math.round((counts.verified_files / counts.planned_files) * 100)) : 0)}
                  indeterminate={
                    isMigrating &&
                    activeTask?.operation === "migrate" &&
                    (liveProgress?.bytes_total ?? 0) === 0
                  }
                  filesLabel={
                    activeTask?.operation === "migrate" && liveProgress && liveProgress.files_total > 0
                      ? `${liveProgress.files_done} / ${liveProgress.files_total}`
                      : `${counts?.verified_files ?? 0} / ${counts?.planned_files ?? 0}`
                  }
                  t={t}
                />

                <div className="banner warn" style={{ marginTop: "1rem" }}>
                  💡 {t.pauseSafeNote}
                </div>

                <div className="footer-nav">
                  {isMigrating ? (
                    <button className="danger big-action" disabled={busy} onClick={handlePause}>
                      ⏹ {t.pauseBtn}
                    </button>
                  ) : (
                    <div className="row">
                      <button
                        className="primary big-action"
                        disabled={busy}
                        onClick={handleStartMigration}
                      >
                        ▶ {t.resumeBtn}
                      </button>
                      <button
                        className="danger"
                        disabled={busy}
                        onClick={startFreshWizard}
                      >
                        ✕ {t.exitCopyBtn}
                      </button>
                    </div>
                  )}
                  {!isMigrating && counts && counts.verified_files >= counts.planned_files && (
                    <button className="primary big-action" onClick={() => setStep(5)}>
                      {t.step5Short} →
                    </button>
                  )}
                </div>
              </section>
            )}

            {/* STEP 5: DONE & NEXT ACTIONS */}
            {step === 5 && counts && (
              <section className="card">
                <div className="banner ok">
                  <strong style={{ fontSize: "1.05rem" }}>✅ {t.s5Title}</strong>
                  <p style={{ margin: "0.3rem 0 0" }}>
                    {counts.verified_files} / {counts.planned_files} {t.verifiedOf} ·{" "}
                    {formatBytes(counts.planned_output_bytes)}
                  </p>
                </div>

                {desktop && destination && (
                  <div style={{ marginBottom: "1rem" }}>
                    <button
                      className="primary big-action"
                      onClick={() => void api.openFolder(destination)}
                    >
                      📂 {t.openDestBtn}
                    </button>
                  </div>
                )}

                {isPostRunning && (
                  <div style={{ marginBottom: "1.15rem" }}>
                    <LiveProgressPanel
                      progress={liveProgress}
                      pct={pct}
                      indeterminate={(liveProgress?.bytes_total ?? 0) === 0}
                      filesLabel={
                        liveProgress && liveProgress.files_total > 0
                          ? `${liveProgress.files_done} / ${liveProgress.files_total}`
                          : String(liveProgress?.files_done ?? 0)
                      }
                      t={t}
                    />
                    <div style={{ marginTop: "0.65rem" }}>
                      <button className="danger" disabled={busy} onClick={handlePause}>
                        ⏹ {t.cancelTaskBtn}
                      </button>
                    </div>
                  </div>
                )}

                <div className="action-grid">
                  <div className="action-card">
                    <div>
                      <h3>🗓️ {t.actionRestoreTitle}</h3>
                      <p>{t.actionRestoreDesc}</p>
                    </div>
                    <button disabled={busy || isPostRunning} onClick={handleRestoreBatch}>
                      {t.actionRestoreBtn}
                    </button>
                  </div>

                  <div className="action-card">
                    <div>
                      <h3>📚 {t.actionAlbumsTitle}</h3>
                      <p>{t.actionAlbumsDesc}</p>
                    </div>
                    <button disabled={busy || isPostRunning} onClick={handleExportAlbums}>
                      {t.actionAlbumsBtn}
                    </button>
                  </div>

                  <div className="action-card">
                    <div>
                      <h3>📄 {t.actionReportTitle}</h3>
                      <p>{t.actionReportDesc}</p>
                    </div>
                    <button disabled={busy || isPostRunning} onClick={handleDownloadHtmlReport}>
                      {t.actionReportBtn}
                    </button>
                  </div>

                  <div className="action-card">
                    <div>
                      <h3>🔍 {t.actionDedupTitle}</h3>
                      <p>{t.actionDedupDesc}</p>
                    </div>
                    <button disabled={busy || isPostRunning} onClick={handleDedupSummary}>
                      {t.actionDedupBtn}
                    </button>
                  </div>
                </div>

                <details className="helper">
                  <summary>☁️ {t.immichTitle}</summary>
                  <p style={{ margin: "0.5rem 0 0.75rem", color: "var(--muted)" }}>
                    {t.immichDesc}
                  </p>
                  <label className="field">
                    <span>{t.immichUrlLabel}</span>
                    <input
                      type="text"
                      value={immichUrl}
                      onChange={(e) => setImmichUrl(e.target.value)}
                      placeholder="http://192.168.1.50:2283"
                    />
                  </label>
                  <label className="field">
                    <span>{t.immichKeyLabel}</span>
                    <input
                      type="password"
                      value={immichKey}
                      onChange={(e) => setImmichKey(e.target.value)}
                      placeholder="••••••••••••"
                    />
                  </label>
                  <label className="check">
                    <input
                      type="checkbox"
                      checked={immichAlbums}
                      onChange={(e) => setImmichAlbums(e.target.checked)}
                    />
                    <span>{t.immichAlbumsCheck}</span>
                  </label>
                  <button
                    className="primary"
                    disabled={busy || isPostRunning || !immichUrl.trim() || !immichKey.trim()}
                    onClick={() => void handlePushImmich()}
                  >
                    {t.immichBtn}
                  </button>
                </details>

                <details className="helper">
                  <summary>🔐 {t.sftpTitle}</summary>
                  <p style={{ margin: "0.5rem 0 0.75rem", color: "var(--muted)" }}>
                    {t.sftpDesc}
                  </p>
                  <div className="row">
                    <label className="field" style={{ flex: 2 }}>
                      <span>{t.sftpHostLabel}</span>
                      <input
                        type="text"
                        value={sftpHost}
                        onChange={(e) => setSftpHost(e.target.value)}
                        placeholder="user@nas.local"
                      />
                    </label>
                    <label className="field" style={{ flex: 1 }}>
                      <span>{t.sftpPortLabel}</span>
                      <input
                        type="text"
                        value={sftpPort}
                        onChange={(e) => setSftpPort(e.target.value)}
                      />
                    </label>
                  </div>
                  <label className="field">
                    <span>{t.sftpDirLabel}</span>
                    <input
                      type="text"
                      value={sftpDir}
                      onChange={(e) => setSftpDir(e.target.value)}
                      placeholder="/volume1/Photos/ArchiveFerry"
                    />
                  </label>
                  <button
                    className="primary"
                    disabled={busy || isPostRunning || !sftpHost.trim() || !sftpDir.trim()}
                    onClick={() => void handlePushSftp()}
                  >
                    {t.sftpBtn}
                  </button>
                </details>

                {dedupSummary && (
                  <div className="banner ok">
                    {lang === "es"
                      ? `Análisis completado (sin borrar nada): ${dedupSummary.exact_duplicate_groups ?? 0} grupo(s) de duplicados exactos y ${dedupSummary.edited_variant_groups ?? 0} variante(s) editada(s).`
                      : `Analysis complete (zero deletions): ${dedupSummary.exact_duplicate_groups ?? 0} exact duplicate group(s) and ${dedupSummary.edited_variant_groups ?? 0} edited variant(s).`}
                  </div>
                )}

                <div className="banner warn">🛡️ {t.finalWarning}</div>

                <div className="footer-nav">
                  <button disabled={busy} onClick={() => void handleVerify()}>
                    {t.actionVerifyBtn}
                  </button>
                  <button className="primary" onClick={startFreshWizard}>
                    {t.newMigrationBtn}
                  </button>
                </div>
              </section>
            )}
          </>
        )}

        {/* ===================== HISTORY VIEW ===================== */}
        {view === "history" && (
          <section className="card">
            <div className="row" style={{ justifyContent: "space-between", marginBottom: "0.75rem" }}>
              <h2 className="card-title" style={{ margin: 0 }}>
                {t.histTitle}
              </h2>
              <button onClick={() => void loadEnvironment(token)}>{t.histRefresh}</button>
            </div>
            <p className="card-sub" style={{ marginBottom: "1rem" }}>
              🔒 {t.histNote}
            </p>
            {isPostRunning && (
              <div style={{ marginBottom: "1rem" }}>
                <LiveProgressPanel
                  progress={liveProgress}
                  pct={pct}
                  indeterminate={(liveProgress?.bytes_total ?? 0) === 0}
                  filesLabel={
                    liveProgress && liveProgress.files_total > 0
                      ? `${liveProgress.files_done} / ${liveProgress.files_total}`
                      : String(liveProgress?.files_done ?? 0)
                  }
                  t={t}
                />
                <div style={{ marginTop: "0.65rem" }}>
                  <button className="danger" disabled={busy} onClick={handlePause}>
                    ⏹ {t.cancelTaskBtn}
                  </button>
                </div>
              </div>
            )}
            {history.length === 0 ? (
              <p className="card-sub">{t.histEmpty}</p>
            ) : (
              <div className="chip-list">
                {history
                  .filter((h) => h.status !== null)
                  .map((h) => {
                    const st = h.status!;
                    const hc = st.counts;
                    const done =
                      hc.planned_files > 0 &&
                      hc.verified_files >= hc.planned_files &&
                      hc.failed_files === 0;
                    const jobRunning = h.active_task?.state === "running";
                    const askingConfirm = confirmDeleteJob === h.job;
                    return (
                      <div key={h.job} className="chip">
                        <div className="chip-meta">
                          <span className="chip-name">
                            {st.account} · {baseName(h.job)}{" "}
                            <span className={`badge ${done ? "ok" : "muted"}`}>
                              {hc.verified_files}/{hc.planned_files} {t.verifiedOf}
                            </span>
                          </span>
                          <span className="chip-path">
                            {formatBytes(hc.planned_output_bytes)} · {h.job}
                          </span>
                        </div>
                        <div className="row">
                          {askingConfirm ? (
                            <>
                              <span style={{ fontSize: "0.8rem", fontWeight: 600 }}>
                                {t.histConfirmDelete}
                              </span>
                              <button
                                className="danger"
                                disabled={busy}
                                onClick={() => void handleDeleteHistoryJob(h.job)}
                              >
                                {t.histConfirmYes}
                              </button>
                              <button
                                disabled={busy}
                                onClick={() => setConfirmDeleteJob(null)}
                              >
                                {t.histConfirmNo}
                              </button>
                            </>
                          ) : (
                            <>
                              <button
                                disabled={busy || jobRunning}
                                onClick={() => void handleVerify(h.job)}
                              >
                                {t.histVerify}
                              </button>
                              <button
                                className="primary"
                                onClick={() => void handleOpenJobFromHistory(h)}
                              >
                                {t.histOpen}
                              </button>
                              <button
                                className="danger"
                                disabled={busy || jobRunning}
                                onClick={() => setConfirmDeleteJob(h.job)}
                              >
                                🗑️ {t.histDelete}
                              </button>
                            </>
                          )}
                        </div>
                      </div>
                    );
                  })}
              </div>
            )}
          </section>
        )}

        {/* ===================== ADVANCED VIEW ===================== */}
        {view === "advanced" && (
          <>
            <section className="card">
              <h2 className="card-title">{t.advDoctorTitle}</h2>
              <button
                className="primary"
                disabled={busy}
                onClick={async () => {
                  const res = await runAction(() => api.doctor(token));
                  if (res) setDoctorJson(res);
                }}
              >
                {t.advDoctorBtn}
              </button>
              {doctorJson && (
                <div className="stat-grid" style={{ marginTop: "1rem" }}>
                  <div className="stat">
                    <div className="s-label">ArchiveFerry</div>
                    <div className="s-val" style={{ fontSize: "1rem" }}>
                      {String(doctorJson.version ?? "")}
                    </div>
                  </div>
                  <div className="stat">
                    <div className="s-label">ExifTool</div>
                    <div className="s-val" style={{ fontSize: "1rem" }}>
                      {doctorJson.exiftool_optional ? `✅ ${doctorJson.exiftool_optional}` : "—"}
                    </div>
                  </div>
                  <div className="stat">
                    <div className="s-label">FFprobe</div>
                    <div className="s-val" style={{ fontSize: "1rem" }}>
                      {doctorJson.ffprobe_optional ? "✅ Instalado" : "—"}
                    </div>
                  </div>
                  <div className="stat">
                    <div className="s-label">FFmpeg</div>
                    <div className="s-val" style={{ fontSize: "1rem" }}>
                      {doctorJson.ffmpeg_optional ? "✅ Instalado" : "—"}
                    </div>
                  </div>
                </div>
              )}
            </section>

            <section className="card">
              <h2 className="card-title">{t.advReportsTitle}</h2>
              <label className="field">
                <span>{t.jobPathLabel}</span>
                <input type="text" value={job} onChange={(e) => setJob(e.target.value)} />
              </label>
              <div className="row" style={{ marginBottom: "0.75rem" }}>
                <select
                  style={{ width: "auto" }}
                  value={reportFormat}
                  onChange={(e) => setReportFormat(e.target.value)}
                >
                  <option value="markdown">Markdown</option>
                  <option value="csv">CSV</option>
                  <option value="html">HTML</option>
                  <option value="jsonl">JSON Lines</option>
                  <option value="sha256">SHA-256</option>
                </select>
                <button
                  className="primary"
                  disabled={busy || !job}
                  onClick={async () => {
                    const out = await runAction(() => api.report(token, job, reportFormat, redact));
                    if (out !== null) setAdvOutput(out);
                  }}
                >
                  {t.advReportBtn}
                </button>
                <button
                  disabled={busy || !job}
                  onClick={async () => {
                    const out = await runAction(() => api.audit(token, job));
                    if (out !== null) setAdvOutput(out);
                  }}
                >
                  {t.advAuditBtn}
                </button>
              </div>
              <label className="check">
                <input
                  type="checkbox"
                  checked={redact}
                  onChange={(e) => setRedact(e.target.checked)}
                />
                <span>{t.advRedact}</span>
              </label>
              {advOutput && <pre className="code">{advOutput}</pre>}
            </section>
          </>
        )}
      </main>

      {webPicker && (
        <PathPicker
          token={token}
          lang={lang}
          mode={webPicker === "source-files" ? "files" : "folder"}
          onSelect={(paths) => {
            if (webPicker === "dest") {
              if (paths[0]) setDestination(paths[0]);
            } else if (webPicker === "source-folder" && paths[0] && sourceKind !== "apple-photos") {
              void addSourcePathWithAutoExpand(paths[0]);
            } else {
              addInputs(paths);
            }
          }}
          onClose={() => setWebPicker(null)}
        />
      )}
    </div>
  );
}
