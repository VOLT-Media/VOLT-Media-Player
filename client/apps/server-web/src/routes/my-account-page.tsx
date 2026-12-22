import { AuthenticatorPanel } from "./authenticator-panel";
import { useQuery } from "urql";
import "./account-pages.css";
import { useEffect, useId, useState, type FormEvent } from "react";
import type { AuthSnapshot } from "@volt/web-foundation";
import { BROWSER_SESSION_FIELDS, expectGraphqlResult, graphqlErrorMessage, type BrowserSessionPayload } from "../graphql";
import { useInvalidation } from "../invalidation";
import { useSession, useSessionClient } from "../session";
import { PageSection, Panel } from "../ui";

export function ConfirmAction({ label, message, confirmLabel, action }: {
  label: string; message: string; confirmLabel: string; action: () => Promise<unknown>;
}) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const description = useId();
  if (!open) return <button type="button" className="secondary-button secondary-button--danger" onClick={() => { setOpen(true); setError(""); }}>{label}</button>;
  return <div className="stack" role="group" aria-label={label}>
    <p id={description}>{message}</p>
    {error && <p role="alert" className="error-card">{error}</p>}
    <div className="row-actions">
      <button type="button" className="secondary-button secondary-button--danger" disabled={busy} aria-describedby={description}
        onClick={async () => {
          if (busy) return;
          setBusy(true); setError("");
          try { await action(); setOpen(false); }
          catch (e) { setError(graphqlErrorMessage(e as Error)); }
          finally { setBusy(false); }
        }}>{busy ? "Working…" : confirmLabel}</button>
      <button type="button" className="secondary-button" disabled={busy} onClick={() => setOpen(false)}>Cancel</button>
    </div>
  </div>;
}

type OwnerCandidate = {id:string; displayName:string; role:string; isOwner:boolean; disabled:boolean};

function TransferOwnership({ ownerId, username }: {ownerId: string; username?: string}) {
  const client=useSessionClient();
  const {invalidate}=useInvalidation();
  const {clearBrowserSession}=useSession();
  const [result, reload]=useQuery<{users:OwnerCandidate[]; serverSigningKeyStatus?: { fingerprint:string; updatedAtMs:number } | null}>({
    query:"query OwnershipCandidates { users { id displayName role isOwner disabled } serverSigningKeyStatus { fingerprint updatedAtMs } }",requestPolicy:"network-only",
  });
  const [recipient,setRecipient]=useState("");
  const [rotationPassword,setRotationPassword]=useState("");
  const [password,setPassword]=useState("");
  const [notice,setNotice]=useState("");
  const owner=result.data?.users.find(user=>user.isOwner);
  const recipients=result.data?.users.filter(user=>user.role==="ADMIN" && !user.disabled && !user.isOwner) ?? [];
  const selected=recipients.find(user=>user.id===recipient);
  if (notice) return <Panel title="Transfer ownership"><p role="status">{notice}</p></Panel>;
  if (result.error) return <Panel title="Transfer ownership"><p role="alert">Unable to load account ownership.</p>
    <button className="secondary-button" onClick={()=>reload({requestPolicy:"network-only"})}>Try again</button></Panel>;
  if (!owner || owner.id!==ownerId) return <AuthenticatorPanel owner={false}/>;
  const keyStatus=result.data?.serverSigningKeyStatus;
  return <><AuthenticatorPanel owner username={username}/><Panel title="Rotate server credentials"><div className="stack">
    <p>Rotating the signing key ends every session on this server. Everyone, including you, must sign in again.</p>
    {keyStatus && <dl><dt>Key fingerprint</dt><dd><code>{keyStatus.fingerprint}</code></dd><dt>Key last set</dt><dd>{new Date(keyStatus.updatedAtMs).toLocaleString()}</dd></dl>}
    <label>Owner password for key rotation<input type="password" autoComplete="current-password" value={rotationPassword} onChange={event=>setRotationPassword(event.target.value)}/></label>
    {rotationPassword && <ConfirmAction label="Rotate key and sign everyone out" confirmLabel="Confirm server-wide sign out" message="Replace the key and revoke all existing sessions and refresh tokens on every device?"
      action={async ()=>{
        await expectGraphqlResult(client.mutation("mutation RotateServerCredentials($currentPassword: String!) { rotateServerCredentials(currentPassword: $currentPassword) }",
          {currentPassword:rotationPassword}).toPromise());
        setRotationPassword("");invalidate(["identity","sessions","audit"]);clearBrowserSession("signed_out",null);
      }}/>}
  </div></Panel>
  <Panel title="Transfer ownership"><div className="stack">
    <p>The new owner must be an enabled administrator. Your account will keep administrator access.</p>
    {recipients.length ? <>
      <label>New owner<select value={recipient} onChange={event=>{setRecipient(event.target.value);setPassword("");}}>
        <option value="">Choose an administrator</option>{recipients.map(user=><option key={user.id} value={user.id}>{user.displayName}</option>)}
      </select></label>
      <label>Your current password<input value={password} onChange={event=>setPassword(event.target.value)} type="password" autoComplete="current-password" /></label>
      {selected && password && <ConfirmAction key={recipient} label="Transfer ownership" confirmLabel="Confirm transfer"
        message={`Make ${selected.displayName} the new server owner? Only the new owner can transfer ownership back.`} action={async ()=>{
          await expectGraphqlResult(client.mutation("mutation TransferOwnership($recipientId: String!, $currentPassword: String!) { transferOwnership(recipientId: $recipientId, currentPassword: $currentPassword) }",
            {recipientId:selected.id,currentPassword:password}).toPromise());
          setPassword("");setNotice(`Ownership transferred to ${selected.displayName}.`);invalidate(["identity","audit"]);reload({requestPolicy:"network-only"});
        }} />}
    </> : <p className="muted-copy">Add or enable another administrator in Manage users to transfer ownership.</p>}
  </div></Panel></>;
}

export function MyAccountPage({ auth }: { auth: AuthSnapshot }) {
  const client = useSessionClient();
  const { applyBrowserSession, clearBrowserSession, refreshBrowserSession } = useSession();
  const { invalidate } = useInvalidation();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [rotated, setRotated] = useState<Date | null>(null);
  const id = auth.viewer?.profile.id;
  useEffect(() => {
    setCurrent(""); setNext(""); setConfirm(""); setError(""); setNotice(""); setRotated(null);
  }, [id]);
  const [devices] = useQuery<{sessions: {id:string; userId:string; revoked:boolean; lastSeenAtMs:number; device:{name:string;platform:string}|null}[]}>({
    query:"query AccountDevices { sessions { id userId revoked lastSeenAtMs device { name platform } } }", pause:!id, requestPolicy:"network-only",
  });
  const activeDevices = devices.data?.sessions?.filter(session=>session.userId===id && !session.revoked) ?? [];
  const strength = next.length < 8 ? 0 : Math.min(3, 1 + Number(next.length >= 12) + Number(next.length >= 16));
  async function changePassword(event: FormEvent) {
    event.preventDefault();
    if (busy || next !== confirm || next.length < 8) return;
    setBusy(true); setError(""); setNotice("");
    try {
      const data = await expectGraphqlResult<{ changeMyPassword: BrowserSessionPayload }, { input: { currentPassword: string; newPassword: string } }>(
        client.mutation(`mutation ChangeMyPassword($input: ChangeMyPasswordInput!) {
          changeMyPassword(input: $input) { ${BROWSER_SESSION_FIELDS} }
        }`, { input: {currentPassword: current, newPassword: next} }).toPromise());
      applyBrowserSession(data.changeMyPassword);
      setCurrent(""); setNext(""); setConfirm(""); setNotice("Password changed.");
      invalidate(["identity", "sessions", "audit"]);
    } catch (cause) { setError(graphqlErrorMessage(cause as Error)); }
    finally { setBusy(false); }
  }
  return <PageSection title="My account" description={auth.viewer?.profile.display_name ?? "Account security"}>
    {notice && <p role="status">{notice}</p>}
    <div className="panel my-account-identity">
      <span className="viewer-avatar" aria-hidden="true">{(auth.viewer?.profile.display_name || "V").slice(0,1).toUpperCase()}</span>
      <div><strong>{auth.viewer?.profile.display_name}</strong><p className="muted-copy">@{auth.viewer?.profile.username}</p></div>
    </div>
    <div className="account-security-grid">
      <Panel title="Change password">
        <form className="stack" onSubmit={changePassword}>
          <label>Current password<input autoComplete="current-password" type="password" value={current} onChange={e => setCurrent(e.target.value)} required /></label>
          <label>New password<input autoComplete="new-password" type="password" value={next} onChange={e => setNext(e.target.value)} required minLength={8} /></label>
          {next && <div className="stack"><meter aria-label="Password length strength" min={0} max={3} value={strength} /><span className="muted-copy">{["Use at least 8 characters", "8–11 characters", "12–15 characters", "16 or more characters"][strength]}</span></div>}
          <label>Confirm new password<input autoComplete="new-password" type="password" value={confirm} required onChange={e => setConfirm(e.target.value)} aria-invalid={!!confirm && next !== confirm} /></label>
          {confirm && <span role="status">{next === confirm ? "Passwords match." : "Passwords do not match."}</span>}
          {error && <p role="alert" className="error-card">{error}</p>}
          <button className="primary-button" type="submit" disabled={busy || !current || next.length < 8 || next !== confirm}>{busy ? "Saving…" : "Change password"}</button>
        </form>
      </Panel>
      <Panel title="Signed-in devices">
        {activeDevices.length > 0 && <ul className="account-device-list">{activeDevices.map(session=><li key={session.id}><div><strong>{session.device?.name || "Device"}</strong><small>{session.device?.platform} · {new Date(Number(session.lastSeenAtMs)).toLocaleString()}</small></div>{session.id===auth.session?.id && <span>This device</span>}</li>)}</ul>}
        <ConfirmAction label="Sign me out everywhere" message="End every session for your account, including this browser?" confirmLabel="Confirm sign out" action={async () => {
          if (!id) throw new Error("Sign in to manage your sessions.");
          await expectGraphqlResult(client.mutation(`mutation RevokeUserSessions($userId: String!) { revokeUserSessions(userId: $userId) }`, {userId:id}).toPromise());
          invalidate(["identity","sessions","audit"]); clearBrowserSession("signed_out", null);
        }} />
      </Panel>
      <Panel title="Browser session cookie">
        {rotated && <p>Last rotated in this browser · {rotated.toLocaleString()}</p>}
        <ConfirmAction label="Refresh this browser session" message="Replace the refresh cookie for this browser session?" confirmLabel="Confirm rotation" action={async () => {
          await refreshBrowserSession(); setRotated(new Date()); setNotice("Browser session cookie rotated.");
        }} />
      </Panel>
      <Panel title="Server signing key">
        <ConfirmAction label="Rotate JWT signing key" message="Replace the server signing key? Existing access tokens become invalid. Devices with valid refresh credentials can sign in again." confirmLabel="Rotate signing key" action={async () => {
          await expectGraphqlResult(client.mutation("mutation RotateJwtSigningKey { rotateJwtSigningKey }", {}).toPromise());
          invalidate(["identity","sessions","audit"]); setNotice("Server signing key rotated.");
        }} />
      </Panel>
      {id && <TransferOwnership key={id} ownerId={id} username={auth.viewer?.profile.username}/>}
    </div>
  </PageSection>;
}
