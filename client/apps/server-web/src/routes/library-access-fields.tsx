import { t } from "@volt/web-foundation";
import { useQuery } from "urql";
import { libraryKinds } from "./add-library-dialog";

export type LibraryAccess = { allLibraries: boolean; libraryIds: string[] };
export type LibraryChoice = { id: string; name: string; collectionType?: string | null };

export const ALL_LIBRARIES: LibraryAccess = { allLibraries: true, libraryIds: [] };

export function useLibraryChoices(pause = false) {
  const [result] = useQuery<{ libraryRoots: LibraryChoice[] }>({
    query: `query LibraryChoices { libraryRoots { id name collectionType } }`,
    pause, requestPolicy: "cache-and-network",
  });
  return { libraries: result.data?.libraryRoots, error: result.error };
}

export function libraryKindLabel(type: string | null | undefined): string {
  const label = libraryKinds.find(([kind]) => kind === type)?.[1];
  return label ? t(label) : t("Other");
}

export function sameAccess(left: LibraryAccess, right: LibraryAccess): boolean {
  if (left.allLibraries || right.allLibraries) return left.allLibraries === right.allLibraries;
  return left.libraryIds.length === right.libraryIds.length && left.libraryIds.every(id => right.libraryIds.includes(id));
}

/** Every library, or a tick list. Used when adding a person and when changing one. */
export function LibraryAccessFields({ access, libraries, error, disabled = false, onChange }: {
  access: LibraryAccess; libraries?: LibraryChoice[]; error?: { message: string }; disabled?: boolean;
  onChange: (access: LibraryAccess) => void;
}) {
  const choices = libraries ?? [];
  return <fieldset className="library-access" disabled={disabled}>
    <legend>{t("Libraries they can see")}</legend>
    <label className="choice-row"><input type="radio" name="library-access" checked={access.allLibraries}
      onChange={() => onChange({ allLibraries: true, libraryIds: [] })} />
      <span><strong>{t("All libraries")}</strong><small>{t("Including ones you add later.")}</small></span></label>
    <label className="choice-row"><input type="radio" name="library-access" checked={!access.allLibraries}
      onChange={() => onChange({ allLibraries: false, libraryIds: access.allLibraries ? choices.map(library => library.id) : access.libraryIds })} />
      <span><strong>{t("Only the ones I pick")}</strong><small>{t("New libraries stay hidden until you tick them.")}</small></span></label>
    {!access.allLibraries && (error && !libraries ? <p className="error-card" role="alert">{error.message}</p>
      : !libraries ? <p role="status">{t("Loading libraries…")}</p>
      : choices.length === 0 ? <p className="muted-copy">{t("This server has no libraries yet.")}</p>
      : <div className="library-access-list" role="group" aria-label={t("Libraries")}>{choices.map(library =>
        <label className="choice-row" key={library.id}><input type="checkbox" checked={access.libraryIds.includes(library.id)}
          onChange={event => onChange({ allLibraries: false, libraryIds: event.target.checked
            ? [...access.libraryIds, library.id] : access.libraryIds.filter(id => id !== library.id) })} />
          <span><strong>{library.name}</strong><small>{libraryKindLabel(library.collectionType)}</small></span></label>)}</div>)}
    {!access.allLibraries && libraries && choices.length > 0 && !choices.some(library => access.libraryIds.includes(library.id)) &&
      <p className="permission-note">{t("With nothing ticked they can sign in, but there is nothing for them to watch.")}</p>}
  </fieldset>;
}
