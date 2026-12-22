import { t } from "@volt/web-foundation";
import qrcode from "qrcode-generator";
import { useMemo, useState, type FormEvent } from "react";
import { useQuery } from "urql";
import { authenticatorLink, spacedKey } from "@volt/web-ui";
import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useSessionClient } from "../session";
import { Panel } from "../ui";

type Setup = { secret:string; recoveryCodes:string[] };

/** The setup key as a QR code, in the format every authenticator app reads. */
function SetupCode({secret,username}:{secret:string;username:string}) {
  const svg=useMemo(()=>{
    const qr=qrcode(0,"M");
    qr.addData(authenticatorLink(secret,username));
    qr.make();
    return qr.createSvgTag({cellSize:6,margin:2,scalable:true});
  },[secret,username]);
  return <div className="authenticator-qr" role="img" aria-label={t("QR code for your authenticator app")} dangerouslySetInnerHTML={{__html:svg}}/>;
}

export function AuthenticatorPanel({username}:{username:string}) {
  const client=useSessionClient();
  const [status,refresh]=useQuery<{authenticatorEnabled:boolean}>({query:"query MyAuthenticator { authenticatorEnabled }",requestPolicy:"network-only"});
  const [setup,setSetup]=useState<Setup | null>(null);
  const [password,setPassword]=useState("");
  const [code,setCode]=useState("");
  const [saved,setSaved]=useState(false);
  const [copied,setCopied]=useState("");
  const [busy,setBusy]=useState(false);
  const [confirmDisable,setConfirmDisable]=useState(false);
  const [error,setError]=useState("");
  const [notice,setNotice]=useState("");
  const enabled=status.data?.authenticatorEnabled;
  async function submit(e:FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);setError("");setNotice("");
    try {
      if(enabled) {
        if (!confirmDisable) {setConfirmDisable(true);return;}
        await expectGraphqlResult(client.mutation("mutation DisableAuthenticator($currentPassword:String!,$code:String!){disableAuthenticator(currentPassword:$currentPassword,code:$code)}",{currentPassword:password,code}).toPromise());
        setConfirmDisable(false);setNotice(t("Two-step verification disabled."));
      } else if(setup) {
        await expectGraphqlResult(client.mutation("mutation ConfirmAuthenticator($currentPassword:String!,$code:String!){confirmAuthenticator(currentPassword:$currentPassword,code:$code)}",{currentPassword:password,code}).toPromise());
        setSetup(null);setSaved(false);setNotice(t("Two-step verification enabled. Other sessions were signed out."));
      } else {
        const data=await expectGraphqlResult<{beginAuthenticator:Setup},{currentPassword:string}>(client.mutation("mutation BeginAuthenticator($currentPassword:String!){beginAuthenticator(currentPassword:$currentPassword)}",{currentPassword:password}).toPromise());
        setSetup(data.beginAuthenticator);setSaved(false);setCopied("");return;
      }
      setPassword("");setCode("");refresh({requestPolicy:"network-only"});
    } catch(reason) {setError(graphqlErrorMessage(reason as Error));}
    finally {setBusy(false);}
  }
  return <Panel title={t("Two-step verification")}>
    {enabled === undefined ? <p role="status">{status.error ? t("Verification settings could not load.") : t("Loading verification settings…")}</p> :
      <form onSubmit={submit} className="stack">
        <p>{enabled ? t("On · Sign-ins require an authenticator code or a single-use recovery code.") : t("Use a time-based authenticator app to protect password sign-ins.")}</p>
        <label>{t("Current password for two-step verification")}<input type="password" autoComplete="current-password" required value={password} onChange={e=>setPassword(e.target.value)}/></label>
        {setup && <><p>{t("Scan this with an authenticator app on your phone.")}</p><SetupCode secret={setup.secret} username={username}/>
          <p>{t("Can't scan it? Add a time-based account named VOLT with this setup key instead.")}</p><code>{spacedKey(setup.secret)}</code>
          <p>{t("Save these single-use recovery codes somewhere private before continuing. They appear once.")}</p>
          <ul aria-label={t("Recovery codes")}>{setup.recoveryCodes.map(value=><li key={value}><code>{value}</code></li>)}</ul>
          <div className="card-actions"><button type="button" className="secondary-button" onClick={async()=>{
            try {await navigator.clipboard.writeText(setup.recoveryCodes.join("\n"));setCopied(t("Copied."));}
            catch {setCopied(t("This browser can't copy from here. Select the codes and copy them."));}
          }}>{t("Copy recovery codes")}</button><span role="status">{copied}</span></div>
          <label className="checkbox-field"><input type="checkbox" checked={saved} onChange={e=>setSaved(e.target.checked)} required/> {t("I saved my recovery codes")}</label>
          <small>{t("Setup expires in ten minutes. Enabling verification signs out your other sessions.")}</small></>}
        {(setup || enabled) && <label>{enabled ? t("Authenticator or recovery code") : t("Six-digit authenticator code")}<input required autoComplete="one-time-code" maxLength={enabled ? 32 : 7} value={code} onChange={e=>setCode(e.target.value)}/></label>}
        {confirmDisable && <p role="status">{t("Disable two-step verification for this account?")}</p>}
        <div className="card-actions"><button className={enabled ? "secondary-button" : "primary-button"} disabled={busy || !password || (!!setup && (!code || !saved)) || (!!enabled && !code)}>{enabled ? confirmDisable ? t("Confirm disable") : t("Disable verification") : setup ? t("Verify and enable") : t("Set up authenticator")}</button>
          {(setup || confirmDisable) && <button type="button" className="secondary-button" disabled={busy} onClick={()=>{setSetup(null);setConfirmDisable(false);setSaved(false);setPassword("");setCode("");setError("");}}>{t("Cancel")}</button>}</div>
      </form>}
    {status.error && <button className="text-button" onClick={()=>refresh({requestPolicy:"network-only"})}>{t("Retry verification settings")}</button>}
    {notice && <p role="status">{notice}</p>}{error && <p role="alert">{error}</p>}
  </Panel>;
}
