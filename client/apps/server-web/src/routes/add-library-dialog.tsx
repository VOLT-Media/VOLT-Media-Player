import { useEffect, useRef, useState } from "react";
import type { ManagedLibraryDraft } from "./library-management";
import { ServerFolderPicker } from "./server-folder-picker";

export const libraryKinds = [
  ["movies", "Movies"], ["tvshows", "TV shows"], ["anime", "Anime"],
  ["music", "Music"], ["games", "Games"], ["youtube", "YouTube"], ["other", "Other"],
] as const;

export function AddLibraryDialog({ accessToken, onClose, onAdd, initialType = "movies", initialDraft }: {
  initialType?: string; initialDraft?: ManagedLibraryDraft; accessToken: string | null;
  onClose: () => void; onAdd: (draft: ManagedLibraryDraft) => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState(initialDraft ?? { name: "", paths: [""], collectionType: initialType });
  const nextFolderId = useRef(draft.paths.length);
  const [folderIds, setFolderIds] = useState(() => draft.paths.map((_, index) => index));
  const [browsing, setBrowsing] = useState<number | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isYouTube = draft.collectionType === "youtube";
  const editing = Boolean(initialDraft);
  const title = editing ? "Edit library" : "Add a library";
  const updatePath = (index: number, path: string) => {
    setDraft(previous => ({ ...previous, paths: previous.paths.map((value, position) => position === index ? path : value) }));
  };
  const closeFolderPicker = () => {
    setBrowsing(null);
    document.getElementById(`library-folder-${browsing}`)?.focus();
  };
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    nameInput.current?.focus();
    return () => { previous?.focus(); };
  }, []);
  return <dialog ref={dialog} className="library-dialog" aria-labelledby="add-library-title"
    onCancel={(event) => {
      event.preventDefault();
      if (pending) return;
      if (browsing === null) onClose();
      else closeFolderPicker();
    }}>
    <div className="dialog-heading"><span className="dialog-kicker">Library setup</span>
      <button className="icon-button" type="button" aria-label="Close library editor" disabled={pending} onClick={onClose}>×</button></div>
    <h2 id="add-library-title">{title}</h2>
    <p className="muted-copy">{isYouTube ? "Choose folders that contain downloaded videos. You can also save individual YouTube links." : draft.collectionType === "games" ? "Choose a folder of your own game files. Sort them into folders named after each console, such as NES or PlayStation, and put BIOS files in a BIOS folder. VOLT plays them in the player with its built-in emulator." : "Choose the folders on your server that Volt should scan for media."}</p>
    <form className="stack" onSubmit={async (event) => {
      event.preventDefault(); if (pending) return;
      setPending(true); setError(null);
      try {
        await onAdd({
          name: draft.name.trim(),
          collectionType: draft.collectionType,
          paths: draft.paths.map(path => path.trim()),
        });
        onClose();
      }
      catch (reason) { setError(reason instanceof Error ? reason.message : "Could not save this library."); }
      finally { setPending(false); }
    }}>
      <fieldset disabled={pending} className="dialog-fields">
        <label>Content type<select value={draft.collectionType ?? ""} onChange={(event) => {
          setDraft({ ...draft, collectionType: event.target.value || null });
          setBrowsing(null);
        }}>
          {initialDraft && !libraryKinds.some(([value]) => value === initialDraft.collectionType) &&
            <option value={initialDraft.collectionType ?? ""}>{initialDraft.collectionType || "Unspecified"}</option>}
          {libraryKinds.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select></label>
        <label>Library name<input ref={nameInput} required maxLength={120} placeholder={isYouTube ? "YouTube" : "Movies"} value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} /></label>
        {draft.paths.map((path, index) => {
          const folderId = folderIds[index];
          const suffix = draft.paths.length > 1 ? ` ${index + 1}` : "";
          return <div className="library-folder-field" key={folderId}>
            <label>Folder on the server{suffix}<input
              id={`library-folder-${folderId}`}
              required
              placeholder="P:\Films"
              value={path}
              onChange={(event) => updatePath(index, event.target.value)}
              aria-describedby="library-folder-help"
            /></label>
            <div className="library-folder-actions">
              <button className="secondary-button" type="button" onClick={() => setBrowsing(folderId)}
                aria-expanded={browsing === folderId}>Browse server folders{suffix}</button>
              {draft.paths.length > 1 && <button className="text-button" type="button" onClick={() => {
                setDraft(previous => ({ ...previous, paths: previous.paths.filter((_, position) => position !== index) }));
                setFolderIds(previous => previous.filter(id => id !== folderId));
                if (browsing === folderId) setBrowsing(null);
                document.getElementById(`library-folder-${folderIds[index + 1] ?? folderIds[index - 1]}`)?.focus();
              }}>Remove folder{suffix}</button>}
            </div>
            {browsing === folderId && <ServerFolderPicker accessToken={accessToken}
              onClose={closeFolderPicker}
              onSelect={(selectedPath) => {
                updatePath(index, selectedPath);
                closeFolderPicker();
              }}
            />}
          </div>;
        })}
        <p id="library-folder-help" className="field-help">Browse for a folder or enter its full path on the computer running Volt. Subfolders are included automatically.</p>
        <div><button className="secondary-button" type="button" onClick={() => {
          const id = nextFolderId.current++;
          setDraft(previous => ({ ...previous, paths: [...previous.paths, ""] }));
          setFolderIds(previous => [...previous, id]);
          requestAnimationFrame(() => document.getElementById(`library-folder-${id}`)?.focus());
        }}>+ Add folder</button></div>
      </fieldset>
      <div className="library-scan-note"><span aria-hidden="true">↻</span><div><strong>Automatic updates</strong><p>Volt scans new files, checks playback information, and saves metadata and artwork in the background.</p></div></div>
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions"><button className="secondary-button" type="button" disabled={pending} onClick={onClose}>Cancel</button>
        <button className="primary-button" type="submit" disabled={pending || !draft.name.trim() || draft.paths.some(path => !path.trim())}>
          {pending ? "Saving library…" : editing ? "Save changes" : "Add library"}
        </button></div>
    </form>
  </dialog>;
}

export function DeleteLibraryDialog({ name, onClose, onDelete }: {
  name: string; onClose: () => void; onDelete: () => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    cancelButton.current?.focus();
    return () => { previous?.focus(); };
  }, []);
  return <dialog ref={dialog} className="library-dialog" aria-labelledby="delete-library-title"
    aria-describedby="delete-library-description"
    onCancel={(event) => { event.preventDefault(); if (!pending) onClose(); }}>
    <h2 id="delete-library-title">Delete library?</h2>
    <p className="muted-copy" id="delete-library-description">
      Volt will remove <strong>{name}</strong> and its entries from the catalog. The original media files will stay in their folders.
    </p>
    {error && <div className="error-card" role="alert">{error}</div>}
    <div className="dialog-actions">
      <button ref={cancelButton} className="secondary-button" type="button" onClick={onClose} disabled={pending}>Cancel</button>
      <button className="secondary-button secondary-button--danger" type="button" disabled={pending} onClick={async () => {
        setPending(true);
        setError(null);
        try { await onDelete(); onClose(); }
        catch (reason) { setError(reason instanceof Error ? reason.message : "Could not delete this library."); }
        finally { setPending(false); }
      }}>{pending ? "Deleting library…" : "Delete library"}</button>
    </div>
  </dialog>;
}
