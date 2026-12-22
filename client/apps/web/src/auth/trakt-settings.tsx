import { useCallback, useEffect, useRef, useState } from "react";

import { isTelevision } from "../device";
import { accountRequest } from "./account-request";
import { QrCode } from "./quick-connect";
import { errorMessage } from "./session";

type Options = { scrobble: boolean; syncWatched: boolean; removeUnwatched: boolean; syncRatings: boolean };
type Account = Options & {
  username: string; needsRelink: boolean; lastError: string | null; lastSyncedAtMs: number | null; waiting: number;
};
type Link = { state: "waiting"; userCode: string; verificationUrl: string; expiresAtMs: number } | { state: "failed"; message: string };
export type TraktStatus = { available: boolean; account: Account | null; link: Link | null };

const STATUS = "query TraktStatus{traktStatus}";
const START = "mutation StartTraktLink{startTraktLink}";
const CANCEL = "mutation CancelTraktLink{cancelTraktLink}";
const OPTIONS = "mutation SetTraktOptions($options:TraktOptionsInput!){setTraktOptions(options:$options)}";
const SYNC = "mutation SyncTraktNow{syncTraktNow}";
const UNLINK = "mutation UnlinkTrakt{unlinkTrakt}";

const CHOICES: Array<{ key: keyof Options; label: string; note?: string }> = [
  { key: "scrobble", label: "Show what I’m watching on Trakt" },
  { key: "syncWatched", label: "Keep watched marks the same in both" },
  { key: "syncRatings", label: "Send my ratings to Trakt" },
  { key: "removeUnwatched", label: "Marking unwatched here also deletes it from Trakt", note: "Every time you watched it is removed from your Trakt history." },
];

/** Trakt accepts the code in its address, which saves typing it. */
function activationLink(link: { verificationUrl: string; userCode: string }) {
  return `${link.verificationUrl.replace(/\/+$/, "")}/${encodeURIComponent(link.userCode)}`;
}

export function TraktSettings({ accessToken }: { accessToken?: string | null }) {
  const television = isTelevision(navigator.userAgent);
  const [status, setStatus] = useState<TraktStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  // An answer that was asked for before a change must not undo it on screen.
  const changes = useRef(0);

  const load = useCallback(async () => {
    const before = changes.current;
    try {
      const { traktStatus } = await accountRequest<{ traktStatus: TraktStatus }>(STATUS, {}, accessToken);
      if (changes.current === before) { setStatus(traktStatus); setError(null); }
    } catch (caught) {
      if (changes.current === before) setError(errorMessage(caught));
    }
  }, [accessToken]);

  const waiting = status?.link?.state === "waiting";
  const linked = Boolean(status?.account);
  useEffect(() => { if (!television) void load(); }, [load, television]);
  useEffect(() => {
    if (!waiting && !linked) return;
    const timer = window.setInterval(() => void load(), waiting ? 2_000 : 10_000);
    return () => window.clearInterval(timer);
  }, [load, linked, waiting]);

  async function change(mutation: string, variables: Record<string, unknown> = {}) {
    if (busy) return;
    changes.current += 1;
    setBusy(true);
    setError(null);
    try {
      setStatus(Object.values(await accountRequest<Record<string, TraktStatus>>(mutation, variables, accessToken))[0]);
      setConfirming(false);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      changes.current += 1;
      setBusy(false);
    }
  }

  // Like the rest of the account, this isn't offered to TV sign-ins.
  if (television) return <p className="settings-note">Use Volt on a phone or computer to connect Trakt. What you watch on this TV is included.</p>;
  if (!status) return error
    ? <div className="settings-form"><p role="alert" className="error-card">{error}</p><button type="button" className="secondary-button" onClick={() => void load()}>Try again</button></div>
    : <p role="status" className="settings-note">Loading…</p>;

  const { account, link } = status;
  const start = (label: string) => <button type="button" className="secondary-button" disabled={busy} onClick={() => void change(START)}>{label}</button>;

  let body;
  if (link?.state === "waiting") {
    const spaced = link.userCode.replace(/^(.{4})(.{4})$/, "$1 $2");
    body = <>
      <h3>Enter this code on Trakt</h3>
      <div className="trakt-code"><QrCode value={activationLink(link)} label="QR code to connect Trakt" />
        <div><p>Scan the code with your phone, or open <a href={activationLink(link)} target="_blank" rel="noreferrer">{link.verificationUrl.replace(/^https?:\/\//, "")}</a> and enter:</p>
          <strong aria-label={`Code ${link.userCode.split("").join(" ")}`}>{spaced}</strong>
          <p role="status">Waiting for you to approve it on Trakt…</p></div></div>
      <button type="button" className="secondary-button" disabled={busy} onClick={() => void change(CANCEL)}>Cancel</button>
    </>;
  } else if (account?.needsRelink) {
    body = <>
      <h3>Connect Trakt again</h3>
      <p role="alert">Trakt no longer accepts the connection to {account.username}. Your settings and history are kept.</p>
      {status.available ? start("Connect again") : <p>Trakt isn’t set up on this server any more. Ask the server owner.</p>}
      <button type="button" className="secondary-button" disabled={busy} onClick={() => void change(UNLINK)}>Disconnect</button>
    </>;
  } else if (account) {
    const { scrobble, syncWatched, removeUnwatched, syncRatings } = account;
    const options = { scrobble, syncWatched, removeUnwatched, syncRatings };
    const synced = account.lastSyncedAtMs ? new Date(account.lastSyncedAtMs).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) : null;
    body = <>
      <h3>Connected as {account.username}</h3>
      {account.lastError ? <p role="alert">{account.lastError}</p>
        : <p role="status">{!syncWatched ? "Watched marks aren’t synced." : synced ? `Last synced ${synced}.` : "Syncing for the first time…"}{account.waiting > 0 && ` ${account.waiting === 1 ? "1 update is" : `${account.waiting} updates are`} waiting to be sent.`}</p>}
      <div className="settings-group trakt-options">{CHOICES.map(({ key, label, note }) => <label className="settings-row" key={key}>
        <span>{label}{note && <small>{note}</small>}</span>
        <input role="switch" type="checkbox" checked={account[key]} disabled={busy || (key === "removeUnwatched" && !syncWatched)}
          onChange={event => void change(OPTIONS, { options: { ...options, [key]: event.currentTarget.checked } })} /></label>)}</div>
      {confirming ? <div role="group" aria-label="Disconnect Trakt" className="settings-confirm">
        <p>Stop sending what you watch to Trakt? Your history stays in both places.</p>
        <button type="button" className="secondary-button" disabled={busy} onClick={() => void change(UNLINK)}>Disconnect</button>
        <button type="button" className="secondary-button" autoFocus disabled={busy} onClick={() => setConfirming(false)}>Cancel</button>
      </div> : <div className="settings-confirm">
        {syncWatched && <button type="button" className="secondary-button" disabled={busy} onClick={() => void change(SYNC)}>Sync now</button>}
        <button type="button" className="secondary-button" onClick={() => setConfirming(true)}>Disconnect…</button>
      </div>}
    </>;
  } else if (!status.available) {
    body = <><h3>Trakt isn’t set up yet</h3><p>Trakt keeps a history of everything you watch, in every app. The server owner can turn it on in the server settings, under Trakt.</p></>;
  } else {
    body = <><h3>Connect Trakt</h3>
      <p>Trakt keeps a history of what you watch. Once you connect, watched films and episodes match in both places, and Trakt shows what you’re watching now.</p>
      {link?.state === "failed" && <p role="alert" className="error-card">{link.message}</p>}
      {start("Connect Trakt")}</>;
  }
  return <div className="settings-form">{body}
    {error && <p role="alert" className="error-card">{error}</p>}
    <small className="trakt-notice">Volt uses Trakt but is not endorsed or certified by Trakt.</small>
  </div>;
}
