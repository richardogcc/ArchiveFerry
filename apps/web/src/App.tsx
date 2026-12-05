import React, { useEffect, useState } from "react";
import { api, ConflictItem, isTauriDesktop, JobStatusEnvelope } from "./api";
import { Lang, STRINGS } from "./i18n";

type Tab = "wizard" | "dashboard" | "conflicts" | "reports" | "doctor";

function formatBytes(n: number | null | undefined): string {
  if (n === null || n === undefined) return "—";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 2)} ${units[i]}`;
}

export function App() {
  const desktop = isTauriDesktop();
  const [lang, setLang] = useState<Lang>("es");
  const [theme, setTheme] = useState<"light" | "dark">(() =>
    window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light"
  );
  const [tab, setTab] = useState<Tab>("wizard");
  const [token, setToken] = useState<string>(() => sessionStorage.getItem("af_token") ?? "");

  // Wizard fields
  const [sourceKind, setSourceKind] = useState("google-takeout");
  const [inputsText, setInputsText] = useState("");
  const [account, setAccount] = useState("family");
  const [destination, setDestination] = useState("");
  const [job, setJob] = useState("");
  const [previousJob, setPreviousJob] = useState("");
  const [template, setTemplate] = useState("year-month");
  const [profile, setProfile] = useState("balanced");
  const [consolidateExact, setConsolidateExact] = useState(false);
  const [quarantineErrors, setQuarantineErrors] = useState(false);
  const [continueOnError, setContinueOnError] = useState(false);

  // Live state
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ kind: "ok" | "err" | "warn"; text: string } | null>(null);
  const [statusEnv, setStatusEnv] = useState<JobStatusEnvelope | null>(null);
  const [conflicts, setConflicts] = useState<ConflictItem[]>([]);
  const [reportFormat, setReportFormat] = useState("markdown");
  const [redact, setRedact] = useState(false);
  const [reportText, setReportText] = useState("");
  const [doctorJson, setDoctorJson] = useState<Record<string, unknown> | null>(null);

  const t = STRINGS[lang];

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  const saveToken = (v: string) => {
    setToken(v);
    sessionStorage.setItem("af_token", v);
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

  const handlePlan = async () => {
    const inputs = inputsText
      .split("\n")
      .map((s) => s.trim())
      .filter(Boolean);
    const res = await runAction(
      () =>
        api.plan(token, {
          job,
          destination,
          account,
          inputs,
          consolidate_exact: consolidateExact,
          quarantine_errors: quarantineErrors,
          template,
          source_kind: sourceKind,
          previous_job: previousJob.trim() || undefined
        }),
      "Plan created."
    );
    if (res) {
      setStatusEnv(res);
      setTab("dashboard");
    }
  };

  const handleRefreshStatus = async () => {
    if (!job.trim()) return;
    const res = await runAction(() => api.status(token, job));
    if (res) setStatusEnv(res);
  };

  const handleMigrate = async () => {
    await runAction(
      () => api.migrate(token, { job, profile, continue_on_error: continueOnError }),
      "Migration started / completed."
    );
    await handleRefreshStatus();
  };

  const handleCancel = async () => {
    await runAction(() => api.cancel(token, job), "Cancellation requested.");
  };

  const handleVerify = async () => {
    const res = await runAction(() => api.verify(token, job), "Destination verified (SHA-256).");
    if (res) setStatusEnv(res);
  };

  const handleLoadConflicts = async () => {
    const res = await runAction(() => api.conflicts(token, job));
    if (res) setConflicts(res.conflicts);
  };

  const handleResolve = async (sidecar: number, media: number) => {
    await runAction(
      () => api.resolve(token, { job, sidecar, media }),
      `Resolved sidecar #${sidecar} -> media #${media}`
    );
    await handleLoadConflicts();
    await handleRefreshStatus();
  };

  const handleReport = async () => {
    const text = await runAction(() => api.report(token, job, reportFormat, redact));
    if (text !== null) setReportText(text);
  };

  const handleAudit = async () => {
    const text = await runAction(() => api.audit(token, job));
    if (text !== null) setReportText(text);
  };

  const handleDedup = async () => {
    const data = await runAction(() => api.dedup(token, job));
    if (data) setReportText(JSON.stringify(data, null, 2));
  };

  const handleExportAlbums = async () => {
    const data = await runAction(
      () => api.exportAlbums(token, job, "manifests"),
      "Album manifests exported under Albums/."
    );
    if (data) setReportText(JSON.stringify(data, null, 2));
  };

  const handleRestoreBatch = async () => {
    const data = await runAction(
      () => api.restoreBatch(token, job),
      "Batch metadata restoration finished."
    );
    if (data) setReportText(JSON.stringify(data, null, 2));
    await handleRefreshStatus();
  };

  const handleDoctor = async () => {
    const data = await runAction(() => api.doctor(token));
    if (data) setDoctorJson(data);
  };

  return (
    <div>
      <header className="topbar">
        <div className="brand">
          <svg
            xmlns="http://www.w3.org/2000/svg"
            width="40"
            height="40"
            viewBox="0 0 72 72"
            role="img"
            aria-label="ArchiveFerry"
          >
            <rect width="72" height="72" rx="14" fill="#0d292e" />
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
            <p>
              {t.tagline} · {desktop ? t.modeDesktop : t.modeWeb}
            </p>
          </div>
        </div>
        <div className="controls">
          <button onClick={() => setLang(lang === "en" ? "es" : "en")}>
            {lang === "en" ? "ES" : "EN"}
          </button>
          <button onClick={() => setTheme(theme === "light" ? "dark" : "light")}>
            {theme === "light" ? t.themeDark : t.themeLight}
          </button>
        </div>
      </header>

      <main className="container">
        {!desktop && (
          <section className="card">
            <label className="field">
              <span>{t.tokenLabel}</span>
              <input
                type="password"
                value={token}
                onChange={(e) => saveToken(e.target.value)}
                placeholder={t.tokenPlaceholder}
              />
            </label>
          </section>
        )}

        <nav className="tabs" aria-label="Primary navigation">
          {(["wizard", "dashboard", "conflicts", "reports", "doctor"] as Tab[]).map((id) => (
            <button
              key={id}
              className={tab === id ? "active" : ""}
              onClick={() => setTab(id)}
            >
              {id === "wizard"
                ? t.tabWizard
                : id === "dashboard"
                  ? t.tabDashboard
                  : id === "conflicts"
                    ? t.tabConflicts
                    : id === "reports"
                      ? t.tabReports
                      : t.tabDoctor}
            </button>
          ))}
        </nav>

        {notice && <div className={`banner ${notice.kind}`}>{notice.text}</div>}

        {tab === "wizard" && (
          <>
            <section className="card">
              <h2>{t.step1}</h2>
              <label className="field">
                <span>{t.sourceKind}</span>
                <select value={sourceKind} onChange={(e) => setSourceKind(e.target.value)}>
                  <option value="google-takeout">Google Takeout (ZIP / TGZ / Folder)</option>
                  <option value="local">Local Media Directory</option>
                  <option value="apple-photos">Apple Photos (.photoslibrary read-only)</option>
                </select>
              </label>
              <label className="field">
                <span>{t.sourcePaths}</span>
                <textarea
                  rows={3}
                  value={inputsText}
                  onChange={(e) => setInputsText(e.target.value)}
                  placeholder="/path/to/takeout-001.zip"
                />
              </label>
              <label className="field">
                <span>{t.accountAlias}</span>
                <input type="text" value={account} onChange={(e) => setAccount(e.target.value)} />
              </label>
            </section>

            <section className="card">
              <h2>{t.step2}</h2>
              <label className="field">
                <span>{t.destinationPath}</span>
                <input
                  type="text"
                  value={destination}
                  onChange={(e) => setDestination(e.target.value)}
                  placeholder="/Volumes/UGREEN/ArchiveFerry"
                />
              </label>
              <label className="field">
                <span>{t.jobPath}</span>
                <input
                  type="text"
                  value={job}
                  onChange={(e) => setJob(e.target.value)}
                  placeholder="/Users/you/ArchiveFerry-jobs/nas-01"
                />
              </label>
              <label className="field">
                <span>{t.previousJobPath}</span>
                <input
                  type="text"
                  value={previousJob}
                  onChange={(e) => setPreviousJob(e.target.value)}
                />
              </label>
            </section>

            <section className="card">
              <h2>{t.step3}</h2>
              <div className="row">
                <label className="field" style={{ flex: 1 }}>
                  <span>{t.template}</span>
                  <select value={template} onChange={(e) => setTemplate(e.target.value)}>
                    <option value="year-month">Library/YYYY/MM/filename</option>
                    <option value="year-month-day">Library/YYYY/MM/DD/filename</option>
                    <option value="original-path">Library/Original/original_path</option>
                  </select>
                </label>
                <label className="field" style={{ flex: 1 }}>
                  <span>{t.profile}</span>
                  <select value={profile} onChange={(e) => setProfile(e.target.value)}>
                    <option value="eco">Eco (strict per-file sync)</option>
                    <option value="balanced">Balanced (batched checkpoints)</option>
                    <option value="performance">Performance (large batches)</option>
                  </select>
                </label>
              </div>
              <label className="check">
                <input
                  type="checkbox"
                  checked={consolidateExact}
                  onChange={(e) => setConsolidateExact(e.target.checked)}
                />
                <span>{t.consolidateExact}</span>
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={quarantineErrors}
                  onChange={(e) => setQuarantineErrors(e.target.checked)}
                />
                <span>{t.quarantineErrors}</span>
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={continueOnError}
                  onChange={(e) => setContinueOnError(e.target.checked)}
                />
                <span>{t.continueOnError}</span>
              </label>
              <div className="row" style={{ marginTop: "0.75rem" }}>
                <button className="primary" disabled={busy} onClick={handlePlan}>
                  {t.runPlan}
                </button>
              </div>
            </section>
          </>
        )}

        {tab === "dashboard" && (
          <section className="card">
            <h2>{t.tabDashboard}</h2>
            <label className="field">
              <span>{t.jobPath}</span>
              <input type="text" value={job} onChange={(e) => setJob(e.target.value)} />
            </label>
            <div className="row" style={{ marginBottom: "1rem" }}>
              <button disabled={busy} onClick={handleRefreshStatus}>
                {t.loadStatus}
              </button>
              <button className="primary" disabled={busy} onClick={handleMigrate}>
                {t.startMigrate}
              </button>
              <button disabled={busy} onClick={handleCancel}>
                {t.cancelMigrate}
              </button>
              <button disabled={busy} onClick={handleVerify}>
                {t.runVerify}
              </button>
              <button disabled={busy} onClick={handleRestoreBatch}>
                {t.runRestoreBatch}
              </button>
              <button disabled={busy} onClick={handleExportAlbums}>
                {t.exportAlbums}
              </button>
            </div>
            <div className="banner warn">{t.processingVsVerifyNote}</div>
            {statusEnv && (
              <div className="grid">
                <div className="metric">
                  <div className="label">{t.metricEntries}</div>
                  <div className="value">{statusEnv.status.counts.entries}</div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricPlanned}</div>
                  <div className="value">{statusEnv.status.counts.planned_files}</div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricVerified}</div>
                  <div className="value">{statusEnv.status.counts.verified_files}</div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricFailed}</div>
                  <div className="value">{statusEnv.status.counts.failed_files}</div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricUnresolved}</div>
                  <div className="value">{statusEnv.status.counts.unresolved_sidecars}</div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricQuarantined}</div>
                  <div className="value">{statusEnv.status.counts.quarantined_entries ?? 0}</div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricPhysical}</div>
                  <div className="value">
                    {statusEnv.status.counts.physical_files} (
                    {formatBytes(statusEnv.status.counts.planned_output_bytes)})
                  </div>
                </div>
                <div className="metric">
                  <div className="label">{t.metricFreeSpace}</div>
                  <div className="value">
                    {formatBytes(statusEnv.status.destination_available_bytes)}
                  </div>
                </div>
              </div>
            )}
          </section>
        )}

        {tab === "conflicts" && (
          <section className="card">
            <h2>{t.step5}</h2>
            <div className="row" style={{ marginBottom: "1rem" }}>
              <input
                type="text"
                style={{ flex: 1 }}
                value={job}
                onChange={(e) => setJob(e.target.value)}
                placeholder={t.jobPath}
              />
              <button className="primary" disabled={busy} onClick={handleLoadConflicts}>
                {t.loadConflicts}
              </button>
            </div>
            {conflicts.length === 0 ? (
              <p>{t.noConflicts}</p>
            ) : (
              conflicts.map((c) => (
                <div key={c.sidecar_id} className="card">
                  <strong>
                    #{c.sidecar_id} ({c.relation ?? "unresolved"}) — {c.path}
                  </strong>
                  {c.title && <div>JSON title: {c.title}</div>}
                  <div className="row" style={{ marginTop: "0.5rem" }}>
                    {c.candidates.map((cand) => (
                      <button
                        key={cand.media_id}
                        disabled={busy}
                        onClick={() => handleResolve(c.sidecar_id, cand.media_id)}
                      >
                        {t.bindSidecar} #{cand.media_id}: {cand.path}
                      </button>
                    ))}
                  </div>
                </div>
              ))
            )}
          </section>
        )}

        {tab === "reports" && (
          <section className="card">
            <h2>{t.step8}</h2>
            <div className="row" style={{ marginBottom: "0.75rem" }}>
              <input
                type="text"
                style={{ flex: 1 }}
                value={job}
                onChange={(e) => setJob(e.target.value)}
                placeholder={t.jobPath}
              />
              <select value={reportFormat} onChange={(e) => setReportFormat(e.target.value)}>
                <option value="markdown">Markdown</option>
                <option value="csv">CSV</option>
                <option value="html">HTML</option>
                <option value="jsonl">JSON Lines</option>
                <option value="sha256">SHA-256 Manifest</option>
              </select>
            </div>
            <label className="check">
              <input type="checkbox" checked={redact} onChange={(e) => setRedact(e.target.checked)} />
              <span>{t.redact}</span>
            </label>
            <div className="row" style={{ marginBottom: "0.75rem" }}>
              <button className="primary" disabled={busy} onClick={handleReport}>
                {t.downloadReport}
              </button>
              <button disabled={busy} onClick={handleAudit}>
                {t.loadAudit}
              </button>
              <button disabled={busy} onClick={handleDedup}>
                {t.loadDedup}
              </button>
            </div>
            {reportText && <pre className="code">{reportText}</pre>}
          </section>
        )}

        {tab === "doctor" && (
          <section className="card">
            <h2>{t.tabDoctor}</h2>
            <button className="primary" disabled={busy} onClick={handleDoctor}>
              {t.refreshDoctor}
            </button>
            {doctorJson && (
              <pre className="code" style={{ marginTop: "0.75rem" }}>
                {JSON.stringify(doctorJson, null, 2)}
              </pre>
            )}
          </section>
        )}
      </main>
    </div>
  );
}
