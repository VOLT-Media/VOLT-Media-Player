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
            ? "You do not have permission to browse server folders."
            : "Volt could not open this location. Try another folder or enter the path manually.");
        }
        const entries: Directory[] = await response.json();
        if (!abort.signal.aborted) setDirectories(entries);
      } catch (reason) {
        if (!abort.signal.aborted) {
          setError(reason instanceof Error ? reason.message : "Could not load server folders.");
        }
      } finally {
        if (!abort.signal.aborted) setLoading(false);
      }
    })();
    return () => abort.abort();
  }, [accessToken, current]);

  return <section className="stack" aria-label="Browse server folders">
    <div className="dialog-actions">
      {current && <button type="button" className="secondary-button" onClick={() => setTrail(trail.slice(0, -1))}>Up one level</button>}
      <button type="button" className="secondary-button" onClick={onClose}>Close folder browser</button>
    </div>
    <p className="field-help" aria-live="polite">{current?.Path ?? "Server drives"}</p>
    {loading ? <p role="status">Loading folders...</p> : error ? <p role="alert">{error}</p> :
      directories.length === 0 ? <p className="field-help">No subfolders found.</p> :
        <ul aria-label="Folders" style={{ maxHeight: "12rem", overflow: "auto", margin: 0, paddingInlineStart: "1rem" }}>
          {directories.map((entry) => <li key={entry.Path}>
            <button type="button" className="secondary-button" onClick={() => setTrail([...trail, entry])}>{entry.Name}</button>
          </li>)}
        </ul>}
    <button type="button" className="secondary-button" disabled={!current || loading || Boolean(error)}
      onClick={() => { if (current) onSelect(current.Path); }}>Use this folder</button>
  </section>;
}
