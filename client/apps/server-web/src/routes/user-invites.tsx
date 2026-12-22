import { locale, plural, t } from "@volt/web-foundation";
import { useEffect, useId, useState } from "react";
import { useQuery } from "urql";

import { useAdminMutation } from "../admin-mutation";
import { AdminDialog } from "../dialog";
import { useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError } from "../session";
import { Panel, StatusChip } from "../ui";
import { ALL_LIBRARIES, LibraryAccessFields, useLibraryChoices, type LibraryChoice } from "./library-access-fields";
import { rememberShareAddress, startingShareAddress, shareAddressProblem, accountLinkUrl } from "../share-address";

type AccountLink = {
  id: string;
  kind: "INVITE" | "PASSWORD_RESET";
  label: string | null;
  allLibraries: boolean;
  libraryIds: string[];
  maxUses: number;
  usedCount: number;
  expiresAt: string;
};
type CreatedLink = { token: string; homeNetworkHost: string | null; link: { expiresAt: string } };

const LINKS_QUERY = `query AccountLinks { accountLinks { id kind label allLibraries libraryIds maxUses usedCount expiresAt } }`;
const CREATE_INVITE = `mutation CreateInvite($input: CreateInviteInput!) { createInvite(input: $input) { token homeNetworkHost link { expiresAt } } }`;
const CREATE_RESET = `mutation CreatePasswordResetLink($userId: String!) { createPasswordResetLink(userId: $userId) { token homeNetworkHost link { expiresAt } } }`;
const DELETE_LINK = `mutation DeleteAccountLink($id: String!) { deleteAccountLink(id: $id) }`;

const LIFETIME_DAYS = [1, 3, 7, 30];

function when(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? t("soon") : date.toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" });
}

/** The finished link. It can't be shown again later, because the server keeps only a fingerprint of it. */
function ShareLink({ created, message, onDone }: { created: CreatedLink; message: string; onDone: () => void }) {
  const [address, setAddress] = useState(() => startingShareAddress(created.homeNetworkHost));
  const [copied, setCopied] = useState<"yes" | "no" | null>(null);
  const linkId = useId();
  const problem = shareAddressProblem(address);
  const url = problem ? "" : accountLinkUrl(address, created.token);
  const copy = async () => {
    rememberShareAddress(address);
    try {
      await navigator.clipboard.writeText(url);
      setCopied("yes");
    } catch {
      // Browsers only allow the clipboard on https or localhost.
      (document.getElementById(linkId) as HTMLInputElement | null)?.select();
      setCopied("no");
    }
  };
  return <div className="stack">
    <p>{message} {t("It works until {when}.", { when: when(created.link.expiresAt) })}</p>
    <label>{t("Server address they’ll open")}
      <input value={address} inputMode="url" autoCapitalize="none" spellCheck={false} placeholder="http://192.168.1.10:7070"
        onChange={event => { setAddress(event.target.value); setCopied(null); }} /></label>
    <p className="muted-copy">{problem ?? t("Use your home network address for people at home, or your public address for people elsewhere.")}</p>
    <label htmlFor={linkId}>{t("Link to send")}</label>
    <input id={linkId} readOnly value={url} placeholder={t("Enter the server address first")} onFocus={event => event.currentTarget.select()} />
    <p className="permission-note">{t("Copy it now: for safety it isn’t shown again. Anyone who has it can use it, so send it privately.")}</p>
    <p role="status">{copied === "yes" ? t("Copied.") : copied === "no" ? t("The link is selected. Press Ctrl+C (Cmd+C on a Mac) to copy it.") : ""}</p>
    <div className="dialog-actions">
      <button type="button" className="secondary-button" onClick={onDone}>{t("Done")}</button>
      {"share" in navigator && url && <button type="button" className="secondary-button"
        onClick={() => { rememberShareAddress(address); void navigator.share({ url }).catch(() => { /* Closed without sharing. */ }); }}>{t("Share…")}</button>}
      <button type="button" className="primary-button" data-autofocus disabled={!url} onClick={() => void copy()}>{t("Copy link")}</button>
    </div>
  </div>;
}

function InviteDialog({ onClose }: { onClose: () => void }) {
  const { run, busy, error } = useAdminMutation();
  const { libraries, error: librariesError } = useLibraryChoices();
  const [access, setAccess] = useState(ALL_LIBRARIES);
  const [created, setCreated] = useState<CreatedLink | null>(null);
  if (created) return <AdminDialog title={t("Your invite is ready")} onClose={onClose}>
    <ShareLink created={created} onDone={onClose} message={t("Send this link. Whoever opens it picks their own username and password, and their device is approved for them.")} />
  </AdminDialog>;
  return <AdminDialog title={t("Invite someone")} busy={busy} onClose={onClose}
    description={t("Make a link they open to create their own account. You choose what they can watch.")}>
    <form className="stack" aria-label={t("Invite someone")} onSubmit={async event => {
      event.preventDefault();
      const fields = new FormData(event.currentTarget);
      const data = await run<{ createInvite: CreatedLink }>(CREATE_INVITE, { input: {
        label: String(fields.get("label")).trim() || null,
        expiresInHours: Number(fields.get("lifetime")),
        maxUses: Number(fields.get("uses")),
        ...access,
      } }, ["identity", "audit"]);
      if (data) setCreated(data.createInvite);
    }}>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>{t("Who is it for? (optional)")}<input data-autofocus name="label" maxLength={80} autoComplete="off" placeholder={t("For your own notes, like “Grandma”")} /></label>
        <div className="admin-inline-form">
          <label>{t("Works for")}<select name="lifetime" defaultValue={168}>{LIFETIME_DAYS.map(days => <option key={days} value={days * 24}>{plural(days, "{count} day", "{count} days")}</option>)}</select></label>
          <label>{t("How many people")}<select name="uses" defaultValue={1}>{[1, 2, 3, 4, 5, 10, 25].map(count => <option key={count} value={count}>{plural(count, "{count} person", "{count} people")}</option>)}</select></label>
        </div>
        <LibraryAccessFields access={access} libraries={libraries} error={librariesError} onChange={setAccess} />
      </fieldset>
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions">
        <button className="secondary-button" type="button" disabled={busy} onClick={onClose}>{t("Cancel")}</button>
        <button className="primary-button" type="submit" disabled={busy}>{busy ? t("Making link…") : t("Make invite link")}</button>
      </div>
    </form>
  </AdminDialog>;
}

export function InviteButton({ primary = false }: { primary?: boolean }) {
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" className={primary ? "primary-button" : "secondary-button"} onClick={() => setOpen(true)}>{t("Invite with a link")}</button>
    {open && <InviteDialog onClose={() => setOpen(false)} />}
  </>;
}

function sharedLibraries(link: AccountLink, libraries?: LibraryChoice[]): string {
  if (link.allLibraries) return t("All libraries");
  if (!link.libraryIds.length) return t("No libraries");
  const names = link.libraryIds.flatMap(id => libraries?.find(library => library.id === id)?.name ?? []);
  return names.length === link.libraryIds.length ? names.join(", ") : plural(link.libraryIds.length, "{count} library", "{count} libraries");
}

/** Invites that are still open or lapsed recently. Hidden while there are none. */
export function UserInvitesPanel() {
  const [result, reload] = useQuery<{ accountLinks: AccountLink[] }>({ query: LINKS_QUERY, requestPolicy: "cache-and-network" });
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["identity"], reload);
  const invites = (result.data?.accountLinks ?? []).filter(link => link.kind === "INVITE" && link.usedCount < link.maxUses);
  const { libraries } = useLibraryChoices(!invites.some(link => !link.allLibraries));
  const { run, busy, error } = useAdminMutation();
  if (!invites.length) return result.error ? <p className="error-card" role="alert">{result.error.message}</p> : null;
  return <Panel title={t("Open invites")}>
    <ul className="account-device-list">{invites.map(link => {
      const expired = new Date(link.expiresAt).getTime() <= Date.now();
      const name = link.label || t("Invite");
      return <li key={link.id}>
        <span><strong>{name}</strong><small>{sharedLibraries(link, libraries)} · {expired ? t("Expired {when}", { when: when(link.expiresAt) }) : t("Until {when}", { when: when(link.expiresAt) })}
          {link.maxUses > 1 ? ` · ${t("{used} of {total} used", { used: link.usedCount, total: link.maxUses })}` : ""}</small></span>
        {expired && <StatusChip tone="warn">{t("Expired")}</StatusChip>}
        <button type="button" className="secondary-button" disabled={busy} aria-label={expired ? t("Remove {name}", { name }) : t("Cancel {name}", { name })}
          onClick={() => void run(DELETE_LINK, { id: link.id }, ["identity", "audit"])}>{expired ? t("Remove") : t("Cancel invite")}</button>
      </li>;
    })}</ul>
    {error && <p className="error-card" role="alert">{error}</p>}
  </Panel>;
}

/** Lets someone who forgot their password choose a new one, without telling the admin what it is. */
export function ResetLinkButton({ userId, displayName }: { userId: string; displayName: string }) {
  const { run, busy, error } = useAdminMutation();
  const [created, setCreated] = useState<CreatedLink | null>(null);
  useEffect(() => { setCreated(null); }, [userId]);
  return <div className="stack">
    <div><button type="button" className="secondary-button" disabled={busy} onClick={async () => {
      const data = await run<{ createPasswordResetLink: CreatedLink }>(CREATE_RESET, { userId }, ["identity", "audit"]);
      if (data) setCreated(data.createPasswordResetLink);
    }}>{busy ? t("Making link…") : t("Make a password reset link")}</button></div>
    {error && <p className="error-card" role="alert">{error}</p>}
    {created && <AdminDialog title={t("Reset link for {displayName}", { displayName })} onClose={() => setCreated(null)}>
      <ShareLink created={created} onDone={() => setCreated(null)}
        message={t("Send this to {displayName}. It lets them choose a new password once, and signs them out everywhere else. Their current password keeps working until then.", { displayName })} />
    </AdminDialog>}
  </div>;
}
