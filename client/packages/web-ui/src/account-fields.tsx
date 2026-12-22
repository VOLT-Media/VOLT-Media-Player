import { rich } from "./translate";
import { t } from "@volt/web-foundation";
import "./account-fields.css";
import { useId, useState, type ButtonHTMLAttributes, type ComponentType, type InputHTMLAttributes, type ReactNode } from "react";

type HelpButton = ComponentType<Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type" | "className">>;

const LinkButton: HelpButton = props => <button {...props} type="button" className="link-button" />;

/** A password box that can be shown while typing, for long passwords and remotes. */
export function PasswordField({ label, hint, ...input }: {
  label: string;
  hint?: ReactNode;
} & Omit<InputHTMLAttributes<HTMLInputElement>, "type">) {
  const id = useId();
  const [visible, setVisible] = useState(false);
  return (
    <div className="password-field">
      <label htmlFor={id}>{label}</label>
      <div className="password-field__control">
        <input {...input} id={id} type={visible ? "text" : "password"} autoCapitalize="none" autoCorrect="off" spellCheck={false}
          aria-describedby={hint ? `${id}-hint` : undefined} />
        <button type="button" aria-controls={id} aria-pressed={visible} title={visible ? t("Hide") : t("Show")}
          aria-label={visible ? t("Hide what you typed") : t("Show what you typed")} onClick={() => setVisible(value => !value)}>
          {visible ? t("Hide") : t("Show")}
        </button>
      </div>
      {hint ? <div id={`${id}-hint`}>{hint}</div> : null}
    </div>
  );
}

/** Volt sends no email, so a forgotten password goes through whoever runs the server. */
export function ForgotPasswordHelp({ Button = LinkButton }: { Button?: HelpButton }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div className="forgot-password">
      <Button aria-expanded={open} aria-controls={id} onClick={() => setOpen(value => !value)}>
        {t("Forgot your password?")}
      </Button>
      <div id={id} hidden={!open} className="forgot-password__help">
        <p>{rich("Ask the person who runs this server for a <b>password reset link</b>. They can make one on the Users page in the server settings.", { b: text => <strong>{text}</strong> })}</p>
        <p>{t("If you run this server, open a terminal on the server computer and run:")}</p>
        <code>volt users set-password --username YOUR_NAME --password-stdin</code>
        <p>{t("Type the new password, press Enter, then press Ctrl+D (Ctrl+Z and Enter on Windows).")}</p>
      </div>
    </div>
  );
}

/** What an authenticator app reads from the setup QR code. */
export function authenticatorLink(secret: string, username: string): string {
  return `otpauth://totp/${encodeURIComponent(`Volt:${username}`)}?secret=${secret}&issuer=Volt`;
}

/** A setup key in groups of four, for typing by hand. */
export function spacedKey(secret: string): string {
  return secret.replace(/(.{4})(?=.)/g, "$1 ");
}

/** The way back in without the authenticator app. */
export function TwoStepHelp({ Button = LinkButton }: { Button?: HelpButton }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div className="forgot-password">
      <Button aria-expanded={open} aria-controls={id} onClick={() => setOpen(value => !value)}>
        {t("Can't get a code?")}
      </Button>
      <div id={id} hidden={!open} className="forgot-password__help">
        <p>{rich("Use one of the <b>recovery codes</b> you saved when you turned on two-step verification. Each one works once.", { b: text => <strong>{text}</strong> })}</p>
        <p>{t("No recovery codes left? Ask the person who runs this server to turn off your two-step sign-in on the Users page.")}</p>
        <p>{t("If you run this server, open a terminal on the server computer and run this, then sign in with just your password:")}</p>
        <code>volt users clear-two-step --username YOUR_NAME</code>
      </div>
    </div>
  );
}

/** Shown on every device but the server itself until the server has an owner. */
export function OwnerSetupElsewhere({ path, onRetry }: { path: "/player/" | "/admin/"; onRetry: () => void }) {
  const { protocol, port } = window.location;
  return (
    <section className="auth-card auth-card--server" aria-labelledby="owner-setup-title">
      <span className="eyebrow">{t("First-time setup")}</span>
      <h1 id="owner-setup-title">{t("Finish setup on the server")}</h1>
      <p>{t("This server is new and has no owner yet. To keep strangers from claiming it, the first account can only be created on the computer Volt runs on.")}</p>
      <ol className="owner-setup-steps">
        <li>{rich("On that computer, open {address}", { address: <strong>{`${protocol}//localhost${port ? `:${port}` : ""}${path}`}</strong> })}</li>
        <li>{t("No screen on it? Run this there, type a password, press Enter, then Ctrl+D:")}
          <code>volt users bootstrap-owner --username YOUR_NAME --display-name "Your name" --password-stdin</code></li>
        <li>{t("Runs in Docker? Use the same command inside its container:")}
          <code>docker exec -it CONTAINER /app/volt users bootstrap-owner --username YOUR_NAME --display-name "Your name" --password-stdin</code></li>
      </ol>
      <button className="primary-button" type="button" autoFocus onClick={onRetry}>{t("I've done that")}</button>
    </section>
  );
}
