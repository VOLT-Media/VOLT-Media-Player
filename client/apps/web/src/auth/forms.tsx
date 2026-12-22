import { t } from "@volt/web-foundation";
import { ButtonHTMLAttributes, FormEvent, ReactNode, useEffect, useState } from "react";
import { ForgotPasswordHelp, PasswordField, TwoStepHelp } from "@volt/web-ui";

import { BrowserTransportAdapter } from "../runtime/adapters";
import { isTelevision } from "../device";
import { PASSWORD_MIN_LENGTH, passwordProblem, passwordStrength, validateNewAccount } from "./session";

/** A quieter way to go on. On a TV it is a full button, because a bare link is hard to spot with a remote. */
export function OtherWayButton(props: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type" | "className">) {
  return <button {...props} type="button" className={isTelevision(navigator.userAgent) ? "secondary-button" : "link-button"} />;
}

export function AuthCard({
  eyebrow,
  title,
  body,
  children,
  wide = false,
}: {
  eyebrow?: string;
  title: string;
  body?: ReactNode;
  children?: ReactNode;
  wide?: boolean;
}) {
  return (
    <section className={`auth-card${wide ? " auth-card-wide" : ""}`} aria-labelledby="auth-flow-title">
      {eyebrow ? <span className="eyebrow">{eyebrow}</span> : null}
      <h1 id="auth-flow-title">{title}</h1>
      {body ? <p>{body}</p> : null}
      {children}
    </section>
  );
}

export function SignInForm({
  initialUsername,
  notice,
  busy,
  error,
  accountCreationAllowed,
  onBack,
  onCreateAccount,
  onQuickConnect,
  otherWay,
  onSubmit,
}: {
  initialUsername: string;
  notice: string | null;
  busy: boolean;
  error: string | null;
  accountCreationAllowed: boolean;
  onBack: (() => void) | null;
  onCreateAccount: () => void;
  onQuickConnect?: () => void;
  /** Another way to sign in, under the password button. */
  otherWay?: ReactNode;
  onSubmit: (username: string, password: string, pin?: string, twoFactorCode?:string) => Promise<void>;
}) {
  const [username, setUsername] = useState(initialUsername);
  const [password, setPassword] = useState("");
  const [pin, setPin] = useState("");
  const [pinRequired, setPinRequired] = useState(false);
  const [factorRequired,setFactorRequired] = useState(false);
  const [changeRequired,setChangeRequired] = useState(false);
  const [newPassword,setNewPassword] = useState("");
  const [confirmation,setConfirmation] = useState("");
  const [changing,setChanging] = useState(false);
  const [changed,setChanged] = useState(false);
  useEffect(()=>{if(error && /password.change.required|change your (?:temporary )?password|password (?:must|needs to) be changed/i.test(error)){setChangeRequired(true);setChanged(false);}},[error]);
  const [factor,setFactor] = useState("");
  useEffect(() => {if(error && /authenticator|recovery code|two.factor/i.test(error)) setFactorRequired(true);},[error]);
  useEffect(() => { if (error && /PIN/i.test(error)) setPinRequired(true); }, [error]);
  const [localError, setLocalError] = useState<string | null>(null);
  const prefilled = initialUsername.length > 0;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!username.trim()) return setLocalError(t("Username is required."));
    if (!password) return setLocalError(t("Password is required."));
    setLocalError(null);
    if(changeRequired) {
      const problem = passwordProblem(newPassword, confirmation);
      if (problem) return setLocalError(problem);
      setChanging(true);
      try {
        const transport=new BrowserTransportAdapter(window.location.origin);
        const result=await transport.execute({query:"mutation CompleteRequiredPasswordChange($username:String!,$currentPassword:String!,$newPassword:String!,$authenticatorCode:String){completeRequiredPasswordChange(username:$username,currentPassword:$currentPassword,newPassword:$newPassword,authenticatorCode:$authenticatorCode)}",variables:{username:username.trim(),currentPassword:password,newPassword,authenticatorCode:factor || null}}) as {data?:{completeRequiredPasswordChange:boolean};errors?:Array<{message?:string;extensions?:{code?:string}}>};
        if(!result.data?.completeRequiredPasswordChange) {
          const error=result.errors?.[0];
          if(/TWO_FACTOR/.test(error?.extensions?.code ?? "")) setFactorRequired(true);
          throw new Error(error?.message || t("The new password could not be saved."));
        }
        setPassword(newPassword);setNewPassword("");setConfirmation("");setChangeRequired(false);setFactor("");setChanged(true);
        if(!factorRequired && !factor) await onSubmit(username.trim(),newPassword,pin || undefined);
      } catch(reason) {setLocalError(reason instanceof Error ? reason.message : t("The new password could not be saved."));}
      finally {setChanging(false);}
      return;
    }
    await onSubmit(username.trim(), password, pin || undefined, factor || undefined);
  };

  return (
    <form className="auth-card auth-split" onSubmit={(event) => void submit(event)} aria-labelledby="auth-flow-title">
      <div className="auth-split-intro">
        <h1 id="auth-flow-title">{prefilled ? t("Welcome back") : t("Sign in")}</h1>
        <p>{notice ?? t("Use the same username and password as on your other devices.")}</p>
      </div>
      <div className="auth-split-main">
        <label>
          {t("Username")}
          <input
            value={username}
            autoComplete="username"
            autoCapitalize="none"
            spellCheck={false}
            autoFocus={!prefilled}
            onChange={(event) => setUsername(event.target.value)}
          />
        </label>
        <PasswordField
          label={changeRequired ? t("Current password") : t("Password")}
          value={password}
          autoComplete="current-password"
          autoFocus={prefilled}
          onChange={(event) => setPassword(event.target.value)}
        />
        {changeRequired ? (
          <NewPasswordFields password={newPassword} confirmation={confirmation} onPassword={setNewPassword} onConfirmation={setConfirmation} />
        ) : null}
        {changed && <p role="status">{t("Password updated. Use a fresh verification code to sign in.")}</p>}
        {factorRequired && <label>{t("Authenticator or recovery code")}<input autoFocus autoComplete="one-time-code" required maxLength={32} value={factor} onChange={e=>setFactor(e.target.value)} /></label>}
        {factorRequired ? <TwoStepHelp Button={OtherWayButton} /> : null}
        {pinRequired ? <label>{t("Account PIN")}<input autoFocus type="password" inputMode="numeric" autoComplete="off" minLength={4} maxLength={6} required value={pin} onChange={event => setPin(event.target.value)} /></label> : null}
        {localError ?? error ? <div className="error-card" role="alert">{localError ?? error}</div> : null}
        <button className="primary-button" disabled={busy || changing} type="submit">
          {changing ? t("Saving…") : changeRequired ? t("Change password") : busy ? t("Signing in…") : t("Sign in")}
        </button>
        {changeRequired ? null : otherWay}
      </div>
      <div className="auth-links">
        {onBack ? (
          <OtherWayButton onClick={onBack}>{t("Back to accounts")}</OtherWayButton>
        ) : null}
        {accountCreationAllowed ? (
          <OtherWayButton onClick={onCreateAccount}>{t("Create account")}</OtherWayButton>
        ) : null}
        {onQuickConnect ? (
          <OtherWayButton onClick={onQuickConnect}>{t("Use your phone instead")}</OtherWayButton>
        ) : null}
        {changeRequired ? null : <ForgotPasswordHelp Button={OtherWayButton} />}
      </div>
    </form>
  );
}

/** Choosing a password: strength while typing, then typed again to catch slips. */
export function NewPasswordFields({
  password,
  confirmation,
  onPassword,
  onConfirmation,
  label = t("New password"),
  confirmLabel = t("Confirm new password"),
}: {
  password: string;
  confirmation: string;
  onPassword: (value: string) => void;
  onConfirmation: (value: string) => void;
  label?: string;
  confirmLabel?: string;
}) {
  const strength = passwordStrength(password);
  return (
    <>
      <PasswordField
        label={label}
        value={password}
        autoComplete="new-password"
        required
        onChange={(event) => onPassword(event.target.value)}
        hint={
          <div className={`password-strength score-${password ? strength.score : 0}`}>
            <span aria-hidden="true" />
            <small>{password ? strength.label : t("At least {count} characters", { count: PASSWORD_MIN_LENGTH })}</small>
          </div>
        }
      />
      <PasswordField
        label={confirmLabel}
        value={confirmation}
        autoComplete="new-password"
        required
        onChange={(event) => onConfirmation(event.target.value)}
      />
    </>
  );
}

export type NewAccountInput = { displayName: string; username: string; password: string };

export function NewAccountForm({
  eyebrow,
  title,
  body,
  submitLabel,
  busyLabel,
  busy,
  error,
  backLabel = t("Back"),
  onBack,
  onSubmit,
}: {
  eyebrow: string;
  title: string;
  body: ReactNode;
  submitLabel: string;
  busyLabel: string;
  busy: boolean;
  error: string | null;
  backLabel?: string;
  onBack?: () => void;
  onSubmit: (input: NewAccountInput) => Promise<void>;
}) {
  const [displayName, setDisplayName] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const problem = validateNewAccount({ displayName, username, password, confirmPassword });
    setLocalError(problem);
    if (problem) return;
    await onSubmit({ displayName: displayName.trim(), username: username.trim(), password });
  };

  return (
    <form className="auth-card" noValidate onSubmit={(event) => void submit(event)} aria-labelledby="auth-flow-title">
      <span className="eyebrow">{eyebrow}</span>
      <h1 id="auth-flow-title">{title}</h1>
      <p>{body}</p>
      <label>
        {t("Display name")}
        <input value={displayName} autoComplete="name" autoFocus maxLength={64} onChange={(event) => setDisplayName(event.target.value)} />
      </label>
      <label>
        {t("Username")}
        <input value={username} autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} maxLength={64} onChange={(event) => setUsername(event.target.value)} />
      </label>
      <NewPasswordFields
        label={t("Password")}
        confirmLabel={t("Confirm password")}
        password={password}
        confirmation={confirmPassword}
        onPassword={setPassword}
        onConfirmation={setConfirmPassword}
      />
      {localError ?? error ? <div className="error-card" role="alert">{localError ?? error}</div> : null}
      <button className="primary-button" disabled={busy} type="submit">
        {busy ? busyLabel : submitLabel}
      </button>
      {onBack ? (
        <div className="auth-links">
          <OtherWayButton onClick={onBack}>{backLabel}</OtherWayButton>
        </div>
      ) : null}
    </form>
  );
}

