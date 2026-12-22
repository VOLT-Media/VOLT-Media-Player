import { useEffect, useRef, useState } from "react";
import type { ManagedLibraryDraft } from "./library-management";
import { ServerFolderPicker } from "./server-folder-picker";

export const libraryKinds = [
  ["movies", "Movies"], ["tvshows", "TV shows"], ["anime", "Anime"],
  ["music", "Music"], ["books", "Books"], ["youtube", "YouTube"], ["other", "Other"],
] as const;

const kindHelp: Record<string, string> = {
  movies: "Films, one file or folder each", tvshows: "Series with seasons and episodes", anime: "Series and films",
  music: "Artists, albums and tracks", books: "Audiobooks, EPUB, PDF and comics", youtube: "Downloaded videos and links",
  other: "Home videos and anything else",
};

function kindLabel(type: string | null): string {
  return libraryKinds.find(([kind]) => kind === type)?.[1] ?? "";
}

/** The type's name, or the folder's when a library already goes by the type's name. */
export function suggestedLibraryName(type: string | null, path: string, takenNames: string[]): string {
  const label = kindLabel(type);
  const taken = (name: string) => takenNames.some(other => other.toLowerCase() === name.toLowerCase());
  if (!taken(label)) return label;
  const folder = path.split(/[\\/]/).filter(Boolean).at(-1) ?? "";
  return folder && !/^[a-z]:$/i.test(folder) && !taken(folder) ? folder : "";
}

export function AddLibraryDialog({ accessToken, onClose, onAdd, initialType = "movies", initialDraft, takenNames = [] }: {
  takenNames?: string[]; initialType?: string; initialDraft?: ManagedLibraryDraft; accessToken: string | null;
  onClose: () => void; onAdd: (draft: ManagedLibraryDraft) => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState(initialDraft ?? { name: suggestedLibraryName(initialType, "", takenNames), paths: [""], collectionType: initialType });
  // Until someone types a name, it follows the type and folder they pick.
  const [named, setNamed] = useState(Boolean(initialDraft));
  const nextFolderId = useRef(draft.paths.length);
  const [folderIds, setFolderIds] = useState(() => draft.paths.map((_, index) => index));
  const [browsing, setBrowsing] = useState<number | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isYouTube = draft.collectionType === "youtube";
  const editing = Boolean(initialDraft);
  const title = editing ? "Edit library" : "Add a library";
  const updatePath = (index: number, path: string) => {
    setDraft(previous => ({
      ...previous,
      name: named || index > 0 ? previous.name : suggestedLibraryName(previous.collectionType, path, takenNames),
      paths: previous.paths.map((value, position) => position === index ? path : value),
    }));
  };
  const closeFolderPicker = () => {
    setBrowsing(null);
    document.getElementById(`library-folder-${browsing}`)?.focus();
  };
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    dialog.current?.querySelector<HTMLElement>("input:checked, input")?.focus();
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
        <fieldset className="library-kinds">
          <legend>What’s in it?</legend>
          <div>{[
            // A library made elsewhere can have a type that isn't offered for new ones.
            ...(initialDraft && !libraryKinds.some(([value]) => value === initialDraft.collectionType)
              ? [[initialDraft.collectionType ?? "", initialDraft.collectionType || "Unspecified"] as const] : []),
            ...libraryKinds,
          ].map(([value, label]) => <label key={value} className="library-kind">
            <input type="radio" name="collection-type" value={value} checked={(draft.collectionType ?? "") === value} onChange={() => {
              const collectionType = value || null;
              setDraft(previous => ({ ...previous, collectionType,
                name: named ? previous.name : suggestedLibraryName(collectionType, previous.paths[0] ?? "", takenNames) }));
            }} />
            <strong>{label}</strong><small>{kindHelp[value] ?? "Keep the type it has now"}</small></label>)}</div>
        </fieldset>
        <p className="field-help">{isYouTube ? "You can also save individual YouTube links once the library is added." : "Volt looks through the folder and everything inside it."}</p>
        {draft.paths.map((path, index) => {
          const folderId = folderIds[index];
          const suffix = draft.paths.length > 1 ? ` ${index + 1}` : "";
          return <div className="library-folder-field" key={folderId}>
            <label>Folder on the server{suffix}<input
              id={`library-folder-${folderId}`}
              required
              placeholder="D:\Films or /media/films"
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
        <p id="library-folder-help" className="field-help">Browse for the folder, or type its full path on the computer running Volt. Your files are never moved or changed.</p>
        <div><button className="secondary-button" type="button" onClick={() => {
          const id = nextFolderId.current++;
          setDraft(previous => ({ ...previous, paths: [...previous.paths, ""] }));
          setFolderIds(previous => [...previous, id]);
          requestAnimationFrame(() => document.getElementById(`library-folder-${id}`)?.focus());
        }}>+ Add folder</button></div>
        <label>Library name<input required maxLength={120} value={draft.name} onChange={(event) => { setNamed(true); setDraft({ ...draft, name: event.target.value }); }} /></label>
      </fieldset>
      {!editing && <p className="field-help">Scanning starts right away. Titles and artwork fill in as files are found, and new files are picked up on their own.</p>}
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
