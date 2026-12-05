import React, { useEffect, useState } from "react";
import {
  api,
  ConflictItem,
  DefaultsResponse,
  isTauriDesktop,
  JobStatusEnvelope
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

  // Live job state
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ kind: "ok" | "err" | "warn"; text: string } | null>(null);
  const [statusEnv, setStatusEnv] = useState<JobStatusEnvelope | null>(null);
  const [conflicts, setConflicts] = useState<ConflictItem[]>([]);
  const [dedupSummary, setDedupSummary] = useState<Record<string, unknown> | null>(null);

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

  // Live polling while a migration is actively running on Step 4
  const isRunning = statusEnv?.active_task?.state === "running";
  useEffect(() => {
    if (!isRunning || !job) return;
    const timer = setInterval(async () => {
      try {
        const next = await api.status(token, job);
        setStatusEnv(next);
        const taskState = next.active_task?.state;
        if (taskState === "completed") {
          setNotice({ kind: "ok", text: t.s5Title });
          setStep(5);
          void loadEnvironment(token);
        } else if (taskState === "error") {
          setNotice({
            kind: "err",
            text: next.active_task?.error ?? "Migration stopped with an error."
          });
        }
      } catch {
        // transient poll error ignored
      }
    }, 650);
    return () => clearInterval(timer);
  }, [isRunning, job, token]);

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

  const handlePickSourceFolder = async () => {
    setNotice(null);
    if (desktop) {
      try {
        const folder = await api.pickFolder(t.pickFolder);
        if (folder) addInputs([folder]);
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
      setStatusEnv(res);
      setStep(3);
      try {
        const c = await api.conflicts(token, res.job);
        setConflicts(c.conflicts);
      } catch {
        setConflicts([]);
      }
      void loadEnvironment(token);
    }
  };

  const handleResolveConflict = async (sidecar: number, media: number) => {
    await runAction(() => api.resolve(token, { job, sidecar, media }));
    const [c, st] = await Promise.all([api.conflicts(token, job), api.status(token, job)]);
    setConflicts(c.conflicts);
    setStatusEnv(st);
  };

  const handleStartMigration = async () => {
    setStep(4);
    const res = await runAction(() =>
      api.migrate(token, { job, profile, continue_on_error: continueOnError })
    );
    if (res) {
      const st = await api.status(token, job);
      setStatusEnv(st);
      if (st.active_task?.state === "completed") {
        setStep(5);
      }
    }
  };

  const handlePause = async () => {
    await runAction(() => api.cancel(token, job), t.pauseSafeNote);
  };

  const handleVerify = async (targetJob = job) => {
    const res = await runAction(
      () => api.verify(token, targetJob),
      lang === "es"
        ? "Comprobación SHA-256 superada: todos los archivos coinciden."
        : "SHA-256 check passed: every file matches."
    );
    if (res && targetJob === job) {
      setStatusEnv(res);
    }
    void loadEnvironment(token);
  };

  const handleOpenJobFromHistory = async (entry: JobStatusEnvelope) => {
    setJob(entry.job);
    setStatusEnv(entry);
    setView("wizard");
    const c = entry.status.counts;
    if (c.planned_files > 0 && c.verified_files >= c.planned_files && c.failed_files === 0) {
      setStep(5);
    } else if (c.verified_files > 0 || entry.active_task?.state === "running") {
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
      const emb = Number(res.restored_embedded ?? 0);
      const xmp = Number(res.exported_xmp_fallback ?? 0);
      setNotice({
        kind: "ok",
        text:
          lang === "es"
            ? `Metadatos restaurados: ${emb} en copias Derivatives/ y ${xmp} como archivos XMP en Sidecars/.`
            : `Metadata restored: ${emb} in Derivatives/ and ${xmp} as XMP sidecars.`
      });
      const st = await api.status(token, job);
      setStatusEnv(st);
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

  const counts = statusEnv?.status.counts;
  const pct =
    counts && counts.planned_files > 0
      ? Math.min(100, Math.round((counts.verified_files / counts.planned_files) * 100))
      : 0;

  return (
    <div>
      <header className="topbar">
        <div className="brand">
          <svg
            xmlns="http://www.w3.org/2000/svg"
            width="36"
            height="36"
            viewBox="0 0 72 72"
            role="img"
            aria-label="ArchiveFerry"
          >
            <rect width="72" height="72" rx="14" fill="#133b42" />
            <g fill="none" stroke="#f6e8cd" strokeWidth="4" strokeLinejoin="round">
              <path d="M12 43h48l-9 12H23z" />
              <path d="M22 40V26h28v14M28 24v-7h16v7" />
            </g>
            <path
              fill="none"
              stroke="#6bdebd"
              strokeWidth="4"
              strokeLinecap="round"
              d="M15 61q7-4 14 0t14 0t14 0"
            />
          </svg>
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

        {notice && <div className={`banner ${notice.kind}`}>{notice.text}</div>}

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
                          addInputs([manualInput.trim()]);
                          setManualInput("");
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

            {/* STEP 2: DESTINATION & OPTIONAL POLICIES */}
            {step === 2 && (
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
                          {history.map((h) => (
                            <option key={h.job} value={h.job}>
                              {h.status.account} — {baseName(h.job)} ({h.status.counts.verified_files}{" "}
                              {t.verifiedOf})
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
                      {formatBytes(statusEnv?.status.destination_available_bytes)}
                    </div>
                  </div>
                  <div className="stat">
                    <div className="s-label">{t.statDoubts}</div>
                    <div className="s-val">{counts.unresolved_sidecars}</div>
                  </div>
                </div>

                {statusEnv?.status.space_sufficient === false ? (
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
                          {c.title && <span className="chip-path">JSON: {c.title}</span>}
                          <div className="row" style={{ marginTop: "0.4rem" }}>
                            {c.candidates.map((cand) => (
                              <button
                                key={cand.media_id}
                                disabled={busy}
                                onClick={() => handleResolveConflict(c.sidecar_id, cand.media_id)}
                              >
                                {t.assignBtn} {baseName(cand.path)}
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
                    disabled={busy || statusEnv?.status.space_sufficient === false}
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

                <div className="progress-track" aria-label="Migration progress">
                  <div className="progress-fill" style={{ width: `${pct}%` }} />
                </div>
                <div className="row" style={{ justifyContent: "space-between", fontSize: "0.9rem" }}>
                  <strong>
                    {counts?.verified_files ?? 0} / {counts?.planned_files ?? 0} {t.verifiedOf}
                  </strong>
                  <strong>{pct}%</strong>
                </div>

                <div className="stat-grid" style={{ marginTop: "1rem" }}>
                  <div className="stat">
                    <div className="s-label">1. {t.phaseCopy}</div>
                    <div className="s-val">{isRunning ? "⏳" : "✓"}</div>
                  </div>
                  <div className="stat">
                    <div className="s-label">2. {t.phaseVerify}</div>
                    <div className="s-val">{counts?.verified_files ?? 0}</div>
                  </div>
                </div>

                <div className="banner warn">💡 {t.pauseSafeNote}</div>

                <div className="footer-nav">
                  {isRunning ? (
                    <button className="danger big-action" onClick={handlePause}>
                      ⏸ {t.pauseBtn}
                    </button>
                  ) : (
                    <button className="primary big-action" onClick={handleStartMigration}>
                      ▶ {t.resumeBtn}
                    </button>
                  )}
                  {!isRunning && counts && counts.verified_files >= counts.planned_files && (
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

                <div className="action-grid">
                  <div className="action-card">
                    <div>
                      <h3>🗓️ {t.actionRestoreTitle}</h3>
                      <p>{t.actionRestoreDesc}</p>
                    </div>
                    <button disabled={busy} onClick={handleRestoreBatch}>
                      {t.actionRestoreBtn}
                    </button>
                  </div>

                  <div className="action-card">
                    <div>
                      <h3>📚 {t.actionAlbumsTitle}</h3>
                      <p>{t.actionAlbumsDesc}</p>
                    </div>
                    <button disabled={busy} onClick={handleExportAlbums}>
                      {t.actionAlbumsBtn}
                    </button>
                  </div>

                  <div className="action-card">
                    <div>
                      <h3>📄 {t.actionReportTitle}</h3>
                      <p>{t.actionReportDesc}</p>
                    </div>
                    <button disabled={busy} onClick={handleDownloadHtmlReport}>
                      {t.actionReportBtn}
                    </button>
                  </div>

                  <div className="action-card">
                    <div>
                      <h3>🔍 {t.actionDedupTitle}</h3>
                      <p>{t.actionDedupDesc}</p>
                    </div>
                    <button disabled={busy} onClick={handleDedupSummary}>
                      {t.actionDedupBtn}
                    </button>
                  </div>
                </div>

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
            <div className="row" style={{ justifyContent: "space-between", marginBottom: "1rem" }}>
              <h2 className="card-title" style={{ margin: 0 }}>
                {t.histTitle}
              </h2>
              <button onClick={() => void loadEnvironment(token)}>{t.histRefresh}</button>
            </div>
            {history.length === 0 ? (
              <p className="card-sub">{t.histEmpty}</p>
            ) : (
              <div className="chip-list">
                {history.map((h) => {
                  const hc = h.status.counts;
                  const done =
                    hc.planned_files > 0 && hc.verified_files >= hc.planned_files && hc.failed_files === 0;
                  return (
                    <div key={h.job} className="chip">
                      <div className="chip-meta">
                        <span className="chip-name">
                          {h.status.account} · {baseName(h.job)}{" "}
                          <span className={`badge ${done ? "ok" : "muted"}`}>
                            {hc.verified_files}/{hc.planned_files} {t.verifiedOf}
                          </span>
                        </span>
                        <span className="chip-path">
                          {formatBytes(hc.planned_output_bytes)} · {h.job}
                        </span>
                      </div>
                      <div className="row">
                        <button onClick={() => void handleVerify(h.job)}>{t.histVerify}</button>
                        <button className="primary" onClick={() => void handleOpenJobFromHistory(h)}>
                          {t.histOpen}
                        </button>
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
