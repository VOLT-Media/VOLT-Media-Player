import { rich } from "@volt/web-ui";
import { msg, t } from "@volt/web-foundation";
import { useEffect, useRef, useState } from "react";
import type { ManagedLibraryDraft } from "./library-management";
import { ServerFolderPicker } from "./server-folder-picker";

export const libraryKinds = [
  ["movies", msg("Movies")], ["tvshows", msg("TV shows")], ["anime", msg("Anime")],
  ["music", msg("Music")], ["books", msg("Books")], ["youtube", "YouTube"], ["other", msg("Other")],
] as const;

const kindHelp: Record<string, string> = {
  movies: msg("Films, one file or folder each"), tvshows: msg("Series with seasons and episodes"), anime: msg("Series and films"),
  music: msg("Artists, albums and tracks"), books: msg("Audiobooks, EPUB, PDF and comics"), youtube: msg("Downloaded videos and links"),
  other: msg("Home videos and anything else"),
};

function kindLabel(type: string | null): string {
  const label = libraryKinds.find(([kind]) => kind === type)?.[1];
  return label ? t(label) : "";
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
  const title = editing ? t("Edit library") : t("Add a library");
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
    <div className="dialog-heading"><span className="dialog-kicker">{t("Library setup")}</span>
      <button className="icon-button" type="button" aria-label={t("Close library editor")} disabled={pending} onClick={onClose}>×</button></div>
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
      catch (reason) { setError(reason instanceof Error ? reason.message : t("Could not save this library.")); }
      finally { setPending(false); }
    }}>
      <fieldset disabled={pending} className="dialog-fields">
        <fieldset className="library-kinds">
          <legend>{t("What’s in it?")}</legend>
          <div>{[
            // A library made elsewhere can have a type that isn't offered for new ones.
            ...(initialDraft && !libraryKinds.some(([value]) => value === initialDraft.collectionType)
              ? [[initialDraft.collectionType ?? "", initialDraft.collectionType || msg("Unspecified")] as const] : []),
            ...libraryKinds,
          ].map(([value, label]) => { const help = kindHelp[value]; return <label key={value} className="library-kind">
            <input type="radio" name="collection-type" value={value} checked={(draft.collectionType ?? "") === value} onChange={() => {
              const collectionType = value || null;
              setDraft(previous => ({ ...previous, collectionType,
                name: named ? previous.name : suggestedLibraryName(collectionType, previous.paths[0] ?? "", takenNames) }));
            }} />
            <strong>{t(label)}</strong><small>{help ? t(help) : t("Keep the type it has now")}</small></label>; })}</div>
        </fieldset>
        <p className="field-help">{isYouTube ? t("You can also save individual YouTube links once the library is added.") : t("VOLT looks through the folder and everything inside it.")}</p>
        {draft.paths.map((path, index) => {
          const folderId = folderIds[index];
          const number = draft.paths.length > 1 ? index + 1 : null;
          return <div className="library-folder-field" key={folderId}>
            <label>{number ? t("Folder on the server {number}", { number }) : t("Folder on the server")}<input
              id={`library-folder-${folderId}`}
              required
              placeholder={t("D:\\Films or /media/films")}
              value={path}
              onChange={(event) => updatePath(index, event.target.value)}
              aria-describedby="library-folder-help"
            /></label>
            <div className="library-folder-actions">
              <button className="secondary-button" type="button" onClick={() => setBrowsing(folderId)}
                aria-expanded={browsing === folderId}>{number ? t("Browse server folders {number}", { number }) : t("Browse server folders")}</button>
              {draft.paths.length > 1 && <button className="text-button" type="button" onClick={() => {
                setDraft(previous => ({ ...previous, paths: previous.paths.filter((_, position) => position !== index) }));
                setFolderIds(previous => previous.filter(id => id !== folderId));
                if (browsing === folderId) setBrowsing(null);
                document.getElementById(`library-folder-${folderIds[index + 1] ?? folderIds[index - 1]}`)?.focus();
              }}>{t("Remove folder {number}", { number: index + 1 })}</button>}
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
        <p id="library-folder-help" className="field-help">{t("Browse for the folder, or type its full path on the computer running VOLT. Your files are never moved or changed.")}</p>
        <div><button className="secondary-button" type="button" onClick={() => {
          const id = nextFolderId.current++;
          setDraft(previous => ({ ...previous, paths: [...previous.paths, ""] }));
          setFolderIds(previous => [...previous, id]);
          requestAnimationFrame(() => document.getElementById(`library-folder-${id}`)?.focus());
        }}>{t("+ Add folder")}</button></div>
        <label>{t("Library name")}<input required maxLength={120} value={draft.name} onChange={(event) => { setNamed(true); setDraft({ ...draft, name: event.target.value }); }} /></label>
      </fieldset>
      {!editing && <p className="field-help">{t("Scanning starts right away. Titles and artwork fill in as files are found, and new files are picked up on their own.")}</p>}
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions"><button className="secondary-button" type="button" disabled={pending} onClick={onClose}>{t("Cancel")}</button>
        <button className="primary-button" type="submit" disabled={pending || !draft.name.trim() || draft.paths.some(path => !path.trim())}>
          {pending ? t("Saving library…") : editing ? t("Save changes") : t("Add library")}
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
    <h2 id="delete-library-title">{t("Delete library?")}</h2>
    <p className="muted-copy" id="delete-library-description">{rich("VOLT will remove {name} and its entries from the catalog. The original media files will stay in their folders.", { name: <strong>{name}</strong> })}</p>
    {error && <div className="error-card" role="alert">{error}</div>}
    <div className="dialog-actions">
      <button ref={cancelButton} className="secondary-button" type="button" onClick={onClose} disabled={pending}>{t("Cancel")}</button>
      <button className="secondary-button secondary-button--danger" type="button" disabled={pending} onClick={async () => {
        setPending(true);
        setError(null);
        try { await onDelete(); onClose(); }
        catch (reason) { setError(reason instanceof Error ? reason.message : t("Could not delete this library.")); }
        finally { setPending(false); }
      }}>{pending ? t("Deleting library…") : t("Delete library")}</button>
    </div>
  </dialog>;
}
