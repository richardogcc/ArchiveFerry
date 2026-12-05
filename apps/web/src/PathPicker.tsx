import React, { useEffect, useState } from "react";
import { api, BrowseResponse } from "./api";
import { Lang, STRINGS } from "./i18n";

interface PathPickerProps {
  token: string;
  lang: Lang;
  mode: "folder" | "files";
  onSelect: (paths: string[]) => void;
  onClose: () => void;
}

export function PathPicker({ token, lang, mode, onSelect, onClose }: PathPickerProps) {
  const t = STRINGS[lang];
  const [data, setData] = useState<BrowseResponse | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [picked, setPicked] = useState<string[]>([]);

  const load = async (dir?: string) => {
    setErr(null);
    try {
      setData(await api.browse(token, dir));
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const toggleFile = (p: string) => {
    setPicked((prev) => (prev.includes(p) ? prev.filter((x) => x !== p) : [...prev, p]));
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true">
      <div className="modal">
        <div className="modal-header">
          <h3>{t.browseTitle}</h3>
          <button className="ghost" onClick={onClose}>
            ✕
          </button>
        </div>
        {data && <div className="path-crumb">{data.current}</div>}
        {err && <div className="banner err">{err}</div>}
        <div className="browse-list">
          {data?.parent && (
            <button className="browse-row" onClick={() => void load(data.parent!)}>
              <span>{t.browseUp}</span>
            </button>
          )}
          {data?.entries.map((entry) => (
            <div key={entry.path} className="browse-row-wrap">
              {entry.is_dir ? (
                <button className="browse-row" onClick={() => void load(entry.path)}>
                  <span>📁 {entry.name}</span>
                </button>
              ) : (
                <button
                  className={`browse-row ${picked.includes(entry.path) ? "selected" : ""}`}
                  disabled={mode === "folder"}
                  onClick={() => toggleFile(entry.path)}
                >
                  <span>
                    {picked.includes(entry.path) ? "☑ " : "📄 "}
                    {entry.name}
                  </span>
                </button>
              )}
            </div>
          ))}
        </div>
        <div className="modal-footer">
          <button onClick={onClose}>{t.browseClose}</button>
          {mode === "folder" ? (
            <button
              className="primary"
              disabled={!data}
              onClick={() => {
                if (data) onSelect([data.current]);
                onClose();
              }}
            >
              {t.browseSelectFolder}
            </button>
          ) : (
            <button
              className="primary"
              disabled={picked.length === 0}
              onClick={() => {
                onSelect(picked);
                onClose();
              }}
            >
              {t.addPathBtn} ({picked.length})
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
