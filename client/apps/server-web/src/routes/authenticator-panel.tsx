import { useState, type FormEvent } from "react";
import { useQuery } from "urql";
import { expectGraphqlResult } from "../graphql";
import { useSessionClient } from "../session";
import { Panel } from "../ui";

type Setup = { secret:string; recoveryCodes:string[] };
export function AuthenticatorPanel({owner}:{owner:boolean}) {
  const client=useSessionClient();
  const [status,refresh]=useQuery<{authenticatorEnabled:boolean}>({query:"query MyAuthenticator { authenticatorEnabled }",requestPolicy:"network-only"});
  const [setup,setSetup]=useState<Setup | null>(null);
  const [password,setPassword]=useState("");
  const [code,setCode]=useState("");
  const [saved,setSaved]=useState(false);
  const [busy,setBusy]=useState(false);
  const [confirmDisable,setConfirmDisable]=useState(false);
  const [error,setError]=useState("");
  const [notice,setNotice]=useState("");
  const enabled=status.data?.authenticatorEnabled;
  if (!owner && !enabled) return null;
  async function submit(e:FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);setError("");setNotice("");
    try {
      if(enabled) {
        if (!confirmDisable) {setConfirmDisable(true);return;}
        await expectGraphqlResult(client.mutation("mutation DisableAuthenticator($currentPassword:String!,$code:String!){disableAuthenticator(currentPassword:$currentPassword,code:$code)}",{currentPassword:password,code}).toPromise());
        setConfirmDisable(false);setNotice("Two-step verification disabled.");
      } else if(setup) {
        await expectGraphqlResult(client.mutation("mutation ConfirmAuthenticator($currentPassword:String!,$code:String!){confirmAuthenticator(currentPassword:$currentPassword,code:$code)}",{currentPassword:password,code}).toPromise());
        setSetup(null);setSaved(false);setNotice("Two-step verification enabled. Other sessions were signed out.");
      } else {
        const data=await expectGraphqlResult<{beginAuthenticator:Setup},{currentPassword:string}>(client.mutation("mutation BeginAuthenticator($currentPassword:String!){beginAuthenticator(currentPassword:$currentPassword)}",{currentPassword:password}).toPromise());
        setSetup(data.beginAuthenticator);setSaved(false);return;
      }
      setPassword("");setCode("");refresh({requestPolicy:"network-only"});
    } catch(reason) {setError(reason instanceof Error ? reason.message : "Unable to update two-step verification.");}
    finally {setBusy(false);}
  }
  return <Panel title="Two-step verification">
    {enabled === undefined ? <p role="status">{status.error ? "Verification settings could not load." : "Loading verification settings…"}</p> :
      <form onSubmit={submit} className="stack">
        <p>{enabled ? "On · Sign-ins require an authenticator code or a single-use recovery code." : "Use a time-based authenticator app to protect password sign-ins."}</p>
        <label>Current password for two-step verification<input type="password" autoComplete="current-password" required value={password} onChange={e=>setPassword(e.target.value)}/></label>
        {setup && <><p>In your authenticator, add a time-based account named Volt using this setup key.</p><code>{setup.secret}</code>
          <p>Save these single-use recovery codes somewhere private before continuing. They appear once.</p>
          <ul aria-label="Recovery codes">{setup.recoveryCodes.map(value=><li key={value}><code>{value}</code></li>)}</ul>
          <label><input type="checkbox" checked={saved} onChange={e=>setSaved(e.target.checked)} required/> I saved my recovery codes</label>
          <small>Setup expires in ten minutes. Enabling verification signs out your other sessions.</small></>}
        {(setup || enabled) && <label>{enabled ? "Authenticator or recovery code" : "Six-digit authenticator code"}<input required autoComplete="one-time-code" maxLength={enabled ? 32 : 6} value={code} onChange={e=>setCode(e.target.value)}/></label>}
        {confirmDisable && <p role="status">Disable two-step verification for this account?</p>}
        <div className="card-actions"><button className={enabled ? "secondary-button" : "primary-button"} disabled={busy || !password || (!!setup && (!code || !saved)) || (!!enabled && !code)}>{enabled ? confirmDisable ? "Confirm disable" : "Disable verification" : setup ? "Verify and enable" : "Set up authenticator"}</button>
          {(setup || confirmDisable) && <button type="button" className="secondary-button" disabled={busy} onClick={()=>{setSetup(null);setConfirmDisable(false);setSaved(false);setPassword("");setCode("");setError("");}}>Cancel</button>}</div>
      </form>}
    {status.error && <button className="text-button" onClick={()=>refresh({requestPolicy:"network-only"})}>Retry verification settings</button>}
    {notice && <p role="status">{notice}</p>}{error && <p role="alert">{error}</p>}
  </Panel>;
}
