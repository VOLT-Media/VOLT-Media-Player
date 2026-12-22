import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";

type Directory = { Name: string; Path: string };

export function ServerFolderPicker({ accessToken, onSelect, onClose }: {
  accessToken: string | null;
  onSelect: (path: string) => void;
  onClose: () => void;
}) {
  const [trail, setTrail] = useState<Directory[]>([]);
  const [directories, setDirectories] = useState<Directory[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const current = trail[trail.length - 1];

  useEffect(() => {
    const abort = new AbortController();
    setDirectories([]);
    setLoading(true);
    setError(null);
    const resource = current
      ? "/Environment/DirectoryContents?" + new URLSearchParams({
          path: current.Path,
          includeDirectories: "true",
          includeFiles: "false",
        })
      : "/Environment/Drives";
    void (async () => {
      try {
        const response = await fetch(resource, {
          credentials: "include",
          headers: accessToken ? { Authorization: "Bearer " + accessToken } : undefined,
          signal: abort.signal,
        });
        if (!response.ok) {
          throw new Error(response.status === 401 || response.status === 403
            ? t("You do not have permission to browse server folders.")
            : t("VOLT could not open this location. Try another folder or enter the path manually."));
        }
        const entries: Directory[] = await response.json();
        if (!abort.signal.aborted) setDirectories(entries);
      } catch (reason) {
        if (!abort.signal.aborted) {
          setError(reason instanceof Error ? reason.message : t("Could not load server folders."));
        }
      } finally {
        if (!abort.signal.aborted) setLoading(false);
      }
    })();
    return () => abort.abort();
  }, [accessToken, current]);

  return <section className="stack folder-picker" aria-label={t("Browse server folders")}>
    <div className="dialog-actions">
      {current && <button type="button" className="secondary-button" onClick={() => setTrail(trail.slice(0, -1))}>{t("Up one level")}</button>}
      <button type="button" className="secondary-button" onClick={onClose}>{t("Close folder browser")}</button>
    </div>
    <p className="field-help" aria-live="polite">{current?.Path ?? t("Server drives")}</p>
    {loading ? <p role="status">{t("Loading folders...")}</p> : error ? <p role="alert">{error}</p> :
      directories.length === 0 ? <p className="field-help">{t("No subfolders found.")}</p> :
        <ul aria-label={t("Folders")}>
          {directories.map((entry) => <li key={entry.Path}>
            <button type="button" className="secondary-button" onClick={() => setTrail([...trail, entry])}>{entry.Name}</button>
          </li>)}
        </ul>}
    <button type="button" className="secondary-button" disabled={!current || loading || Boolean(error)}
      onClick={() => { if (current) onSelect(current.Path); }}>{t("Use this folder")}</button>
  </section>;
}
