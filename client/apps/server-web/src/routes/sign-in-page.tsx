import { FormEvent, useRef, useState } from "react";
import { Navigate, useLocation, useNavigate } from "react-router-dom";
import { useQuery } from "urql";

import { ADMIN_SETUP_ROUTE, t, type OwnerBootstrapStatus } from "@volt/web-foundation";
import { ForgotPasswordHelp, OwnerSetupElsewhere, PasswordField, SingleSignOnButton, TwoStepHelp } from "@volt/web-ui";

import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import {
  bootstrapOwnerBrowserWithClient,
  signInBrowserWithClient,
  useSession,
  useSessionClient,
} from "../session";
import { FullPageMessage } from "../ui";

const LOAD_OWNER_BOOTSTRAP_STATUS_QUERY = `
  query LoadOwnerBootstrapStatus {
    ownerBootstrapStatus {
      allowed
    }
    serverIdentity {
      ownerSetupRequired
    }
  }
`;

const LOAD_AUTH_PROVIDERS_QUERY = `
  query LoadAuthProviders {
    authProviders
  }
`;

export function SignInPage() {
  const client = useSessionClient();
  const { auth, applyBrowserSession } = useSession();
  const navigate = useNavigate();
  const location = useLocation();
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [pin, setPin] = useState("");
  const [pinRequired, setPinRequired] = useState(false);
  const [factorRequired,setFactorRequired] = useState(false);
  const [changeRequired,setChangeRequired] = useState(false);
  const [newPassword,setNewPassword] = useState("");
  const [confirmation,setConfirmation] = useState("");
  const [changed,setChanged] = useState(false);
  const [factor,setFactor] = useState("");
  const [busy, setBusy] = useState(false);
  // Signing in renders this page once more before the navigation lands.
  const createdOwner = useRef(false);
  const [error, setError] = useState<string | null>(null);

  const [{ data: bootstrapData, error: bootstrapError }] = useQuery<{
    ownerBootstrapStatus: OwnerBootstrapStatus;
    serverIdentity?: { ownerSetupRequired: boolean };
  }>({
    query: LOAD_OWNER_BOOTSTRAP_STATUS_QUERY,
    requestPolicy: "network-only",
    pause: auth.is_authenticated,
  });

  const [{ data: providerData, error: providerError }] = useQuery<{
    authProviders: string[];
  }>({
    query: LOAD_AUTH_PROVIDERS_QUERY,
    requestPolicy: "network-only",
    pause: auth.is_authenticated,
  });

  if (auth.is_authenticated) {
    const destination = createdOwner.current ? ADMIN_SETUP_ROUTE
      : (location.state as { from?: string } | null)?.from ?? "/admin/operations";
    return <Navigate to={destination} replace />;
  }

  if (!bootstrapData || !providerData) {
    const loadingError = bootstrapError ?? providerError;
    if (loadingError) {
      return (
        <FullPageMessage
          title={t("Sign-in unavailable")}
          body={graphqlErrorMessage(loadingError)}
        />
      );
    }
    return (
      <FullPageMessage
        title={t("Loading Volt")}
        body={t("Connecting to your server…")}
      />
    );
  }

  const bootstrapAllowed = bootstrapData.ownerBootstrapStatus.allowed;
  if (!bootstrapAllowed && bootstrapData.serverIdentity?.ownerSetupRequired) {
    return <div className="sign-in-page"><OwnerSetupElsewhere path="/admin/" onRetry={() => window.location.reload()} /></div>;
  }
  const destination =
    (location.state as { from?: string } | null)?.from ?? "/admin/operations";

  const onSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      if(changeRequired) {
        if(newPassword !== confirmation) throw new Error(t("The new passwords do not match."));
        const result=await client.mutation("mutation CompleteRequiredPasswordChange($username:String!,$currentPassword:String!,$newPassword:String!,$authenticatorCode:String){completeRequiredPasswordChange(username:$username,currentPassword:$currentPassword,newPassword:$newPassword,authenticatorCode:$authenticatorCode)}",{username,currentPassword:password,newPassword,authenticatorCode:factor || null}).toPromise();
        if (result.error) throw result.error;
        if (!result.data?.completeRequiredPasswordChange) throw new Error(t("The new password could not be saved."));
        setPassword(newPassword);setNewPassword("");setConfirmation("");setChangeRequired(false);setFactor("");setChanged(true);
        if(!factorRequired && !factor) { const login=await signInBrowserWithClient(client,{username,password:newPassword,pin:pin || undefined});applyBrowserSession(login);navigate(destination,{replace:true}); }
        return;
      }
      if (bootstrapAllowed && password !== confirmPassword) {
        throw new Error(t("Passwords do not match."));
      }
      const payload = bootstrapAllowed
        ? await bootstrapOwnerBrowserWithClient(client, {
            username,
            displayName,
            password,
          })
        : await signInBrowserWithClient(client, {
            username,
            password,
            pin: pin || undefined,
            twoFactorCode:factor || undefined,
          });
      createdOwner.current = bootstrapAllowed;
      applyBrowserSession(payload);
      navigate(bootstrapAllowed ? ADMIN_SETUP_ROUTE : destination, { replace: true });
    } catch (caught) {
      const message = graphqlErrorMessage(caught as Error);
      if (/password.change.required|change your (?:temporary )?password|password (?:must|needs to) be changed/i.test(message) || (caught as {graphQLErrors?:Array<{extensions?:{code?:string}}>})?.graphQLErrors?.some(e=>e.extensions?.code==="PASSWORD_CHANGE_REQUIRED")) {setChangeRequired(true);setChanged(false);}
      if (/PIN/i.test(message)) setPinRequired(true);
      if(/authenticator|recovery code|two.factor/i.test(message)) setFactorRequired(true);
      setError(message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="sign-in-page">
      <form className="auth-card auth-card--server" onSubmit={onSubmit}>
        <span className="eyebrow">{t("Volt Admin")}</span>
        <h1>{bootstrapAllowed ? t("Create the first owner") : t("Server sign in")}</h1>
        <p>
          {bootstrapAllowed
            ? t("Welcome to Volt. Create your owner account to add libraries and set up your server.")
            : t("Manage your libraries, accounts, and playback settings.")}
        </p>
        <label>
          {t("Username")}
          <input required autoFocus autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} value={username} onChange={(event) => setUsername(event.target.value)} />
        </label>
        {bootstrapAllowed ? (
          <label>
            {t("Display name")}
            <input
              required
              autoComplete="nickname"
              value={displayName}
              onChange={(event) => setDisplayName(event.target.value)}
            />
          </label>
        ) : null}
        <PasswordField label={changeRequired ? t("Current password") : t("Password")} required autoComplete={bootstrapAllowed ? "new-password" : "current-password"}
          minLength={bootstrapAllowed ? 8 : undefined} value={password} onChange={(event) => setPassword(event.target.value)} />
        {bootstrapAllowed ? <PasswordField label={t("Confirm password")} required autoComplete="new-password" value={confirmPassword} onChange={(event) => setConfirmPassword(event.target.value)} /> : null}
        {changeRequired && <>
          <PasswordField label={t("New password")} autoComplete="new-password" minLength={8} required value={newPassword} onChange={(event) => setNewPassword(event.target.value)} />
          <PasswordField label={t("Confirm new password")} autoComplete="new-password" required value={confirmation} onChange={(event) => setConfirmation(event.target.value)} />
        </>}
        {changed && <p role="status">{t("Password updated. Use a fresh verification code to sign in.")}</p>}
        {!bootstrapAllowed && factorRequired && <label>{t("Authenticator or recovery code")}<input required autoFocus autoComplete="one-time-code" maxLength={32} value={factor} onChange={e=>setFactor(e.target.value)}/></label>}
        {!bootstrapAllowed && factorRequired ? <TwoStepHelp /> : null}
        {!bootstrapAllowed && pinRequired ? <label>{t("Account PIN")}
          <input type="password" inputMode="numeric" autoComplete="off" minLength={4} maxLength={6} required value={pin} onChange={event => setPin(event.target.value)} />
        </label> : null}
        {error ? <div className="error-card" role="alert">{error}</div> : null}
        <button className="primary-button" disabled={busy} type="submit">
          {changeRequired ? t("Change password") : busy
            ? bootstrapAllowed
              ? t("Creating owner…")
              : t("Signing in…")
            : bootstrapAllowed
              ? t("Create owner")
              : t("Sign in")}
        </button>
        {bootstrapAllowed || changeRequired ? null : <SingleSignOnButton returnTo={destination} signInPath="/admin/"
          request={(query, variables) => expectGraphqlResult(client.mutation(query, variables).toPromise())}
          appHelp={name => t("In a Volt app, open this page in your web browser instead to sign in with {name}.", { name })} />}
        {bootstrapAllowed || changeRequired ? null : <ForgotPasswordHelp />}
      </form>
    </div>
  );
}

