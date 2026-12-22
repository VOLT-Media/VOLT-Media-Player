import { useState } from "react";
import { useAdminMutation } from "../admin-mutation";
import { AdminDialog } from "../dialog";
import { ALL_LIBRARIES, LibraryAccessFields, useLibraryChoices } from "./library-access-fields";

export type AddedPerson = { id: string; username: string; displayName: string };

export function AddPersonDialog({ onAdded, onClose }: { onAdded: (person: AddedPerson) => void; onClose: () => void }) {
  const { run, busy, error, setError } = useAdminMutation();
  const { libraries, error: librariesError } = useLibraryChoices();
  const [access, setAccess] = useState(ALL_LIBRARIES);
  const [admin, setAdmin] = useState(false);
  return <AdminDialog title="Add a person" busy={busy} onClose={onClose}
    description="They sign in to this server with this username and password, on any device.">
    <form className="stack" aria-label="Add person" onSubmit={async event => {
      event.preventDefault();
      if (busy) return;
      const fields = new FormData(event.currentTarget);
      const username = String(fields.get("username")).trim();
      const displayName = String(fields.get("displayName")).trim() || username;
      if (!username) { setError("Enter a username."); return; }
      const data = await run<{ createUser: { id: string } }>(
        `mutation CreateUser($input: CreateUserInput!) { createUser(input: $input) { id } }`,
        { input: { username, displayName, password: String(fields.get("password")), role: admin ? "ADMIN" : "USER", libraryAccess: admin ? ALL_LIBRARIES : access } },
        ["identity", "audit"]);
      if (!data) return;
      onAdded({ id: data.createUser.id, username, displayName });
      onClose();
    }}>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>Username<input data-autofocus name="username" required maxLength={64} pattern="[^\s]+" title="Use a username without spaces" autoCapitalize="none" autoComplete="off" spellCheck={false} /></label>
        <label>Password<input name="password" type="password" required minLength={8} autoComplete="new-password" placeholder="At least 8 characters" /></label>
        <label>Display name (optional)<input name="displayName" maxLength={64} autoComplete="off" /></label>
        <label className="choice-row"><input type="checkbox" checked={admin} onChange={event => setAdmin(event.target.checked)} />
          <span><strong>Make them an admin</strong><small>Admins see every library and can change everything on these pages except owner-only settings.</small></span></label>
        {!admin && <LibraryAccessFields access={access} libraries={libraries} error={librariesError} onChange={setAccess} />}
      </fieldset>
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions">
        <button className="secondary-button" type="button" disabled={busy} onClick={onClose}>Cancel</button>
        <button className="primary-button" type="submit" disabled={busy}>{busy ? "Adding…" : "Create account"}</button>
      </div>
    </form>
  </AdminDialog>;
}
