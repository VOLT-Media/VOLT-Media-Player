import { ServerFolderPicker } from './server-folder-picker';
import { useEffect, useRef, useState } from "react";

export type LibraryDraft = { name: string; path: string; collectionType: string };

export function AddLibraryDialog({ accessToken, onClose, onAdd, initialType = "movies" }: {
  initialType?: string; accessToken: string | null; onClose: () => void; onAdd: (draft: LibraryDraft) => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState<LibraryDraft>({ name: "", path: "", collectionType: initialType });
  const [browsing, setBrowsing] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    nameInput.current?.focus();
    return () => { previous?.focus(); };
  }, []);
  return <dialog ref={dialog} className="library-dialog" aria-labelledby="add-library-title"
    onCancel={(event) => { event.preventDefault(); if (!pending) onClose(); }}>
    <div className="dialog-heading"><span className="dialog-kicker">Library folder</span>
      <button className="icon-button" type="button" aria-label="Close add library" disabled={pending} onClick={onClose}>×</button></div>
    <h2 id="add-library-title">Add a library</h2>
    <p className="muted-copy">{draft.collectionType === "other" ? "Choose a folder for your local videos. After creating the library, you can also add individual YouTube links." : draft.collectionType === "games" ? "Choose a folder of your own game files. Sort them into folders named after each console, such as NES or PlayStation, and put BIOS files in a BIOS folder. VOLT plays them in the player with its built-in emulator." : "Choose a folder on your server to scan for media."}</p>
    <form className="stack" onSubmit={async (event) => {
      event.preventDefault(); if (pending) return;
      setPending(true); setError(null);
      try { await onAdd({ ...draft, name: draft.name.trim(), path: draft.path.trim() }); onClose(); }
      catch (reason) { setError(reason instanceof Error ? reason.message : "Could not add this library."); }
      finally { setPending(false); }
    }}>
      <fieldset disabled={pending} className="dialog-fields">
        <label>Content type<select value={draft.collectionType} onChange={(event) => setDraft({ ...draft, collectionType: event.target.value })}>
          <option value="movies">Movies</option><option value="tvshows">Series</option><option value="anime">Anime</option><option value="music">Music</option><option value="games">Games</option><option value="other">Other</option>
        </select></label>
        <label>Library name<input ref={nameInput} required maxLength={120} placeholder="Movies" value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} /></label>
        <label>Folder on the server<input required placeholder="P:\Films" value={draft.path} onChange={(event) => setDraft({ ...draft, path: event.target.value })} aria-describedby="library-folder-help" /></label>
        <button className="secondary-button" type="button" onClick={() => setBrowsing(true)}>Browse server folders</button>
        {browsing && <ServerFolderPicker accessToken={accessToken} onClose={() => setBrowsing(false)} onSelect={(path) => { setDraft((previous) => ({ ...previous, path })); setBrowsing(false); }} />}
        <p id="library-folder-help" className="field-help">Browse for a folder or enter its full path on the computer running Volt. Subfolders are included automatically.</p>
      </fieldset>
      <div className="library-scan-note"><span aria-hidden="true">↻</span><div><strong>Automatic updates</strong><p>Volt scans new files, checks playback information, and saves metadata and artwork in the background.</p></div></div>
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions"><button className="secondary-button" type="button" disabled={pending} onClick={onClose}>Cancel</button>
        <button className="primary-button" type="submit" disabled={pending || !draft.name.trim() || !draft.path.trim()}>{pending ? "Adding library…" : "Add library"}</button></div>
    </form>
  </dialog>;
}
