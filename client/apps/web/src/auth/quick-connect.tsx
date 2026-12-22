import { rich } from "@volt/web-ui";
import { t } from "@volt/web-foundation";
import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import qrcode from "qrcode-generator";
import type { DeviceRegistration } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "../runtime/adapters";
import { OtherWayButton } from "./forms";

// Quick Connect (Jellyfin-compatible): a TV shows a six-digit code and a QR
// link; a phone that is already signed in approves it, and the TV signs in
// without typing a password with the remote.

export const QUICK_CONNECT_ROUTE = "/player/link";
export const SESSION_HINT_KEY = "volt.browser.session_hint";
const POLL_MS = 3_000;

export type QuickConnectRequest = {
  Authenticated: boolean;
  Secret: string;
  Code: string;
  DeviceName?: string;
  AppName?: string;
};

function mediaBrowserHeader(device: DeviceRegistration): string {
  const quote = (value: string) => value.replace(/"/g, "'");
  return `MediaBrowser Client="Volt ${quote(device.platform)}", Device="${quote(device.name)}", DeviceId="${quote(device.clientDeviceId)}", Version="1"`;
}

export async function initiateQuickConnect(device: DeviceRegistration): Promise<QuickConnectRequest> {
  const response = await fetch("/QuickConnect/Initiate", {
    method: "POST",
    credentials: "same-origin",
    headers: { authorization: mediaBrowserHeader(device) },
  });
  if (!response.ok) throw new Error(t("This server could not create a sign-in code."));
  return response.json() as Promise<QuickConnectRequest>;
}

export async function quickConnectStatus(secret: string): Promise<QuickConnectRequest | null> {
  const response = await fetch(`/QuickConnect/Connect?secret=${encodeURIComponent(secret)}`, {
    credentials: "same-origin",
    cache: "no-store",
  });
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(t("Could not check the sign-in code."));
  return response.json() as Promise<QuickConnectRequest>;
}

/** Exchanges an approved secret for this browser's session cookies. */
export async function signInWithQuickConnect(secret: string, device: DeviceRegistration): Promise<void> {
  const transport = new BrowserTransportAdapter(window.location.origin);
  const result = (await transport.execute({
    query:
      "mutation SignInBrowserWithQuickConnect($secret:String!,$device:DeviceRegistrationInput!){signInBrowserWithQuickConnect(secret:$secret,device:$device){viewer{id}}}",
    variables: { secret, device },
  })) as { data?: { signInBrowserWithQuickConnect?: unknown }; errors?: Array<{ message?: string }> };
  if (!result.data?.signInBrowserWithQuickConnect) {
    throw new Error(result.errors?.[0]?.message || t("Sign-in with the code failed."));
  }
  // The runtime restores a browser session from its cookies only when this
  // hint says one exists.
  window.localStorage.setItem(SESSION_HINT_KEY, "1");
}

export async function approveQuickConnect(code: string, accessToken: string): Promise<void> {
  const digits = code.replace(/\D/g, "");
  const response = await fetch(`/QuickConnect/Authorize?code=${encodeURIComponent(digits)}`, {
    method: "POST",
    credentials: "same-origin",
    headers: { authorization: `Bearer ${accessToken}` },
  });
  if (response.status === 404) throw new Error(t("That code is not valid or has expired. Check the code on your TV."));
  if (!response.ok) throw new Error(t("The device could not be approved. Try again."));
}

export function quickConnectLink(code: string): string {
  return `${window.location.origin}${QUICK_CONNECT_ROUTE}?code=${code}`;
}

export function QrCode({ value, label }: { value: string; label: string }) {
  const svg = useMemo(() => {
    const qr = qrcode(0, "M");
    qr.addData(value);
    qr.make();
    return qr.createSvgTag({ cellSize: 6, margin: 2, scalable: true });
  }, [value]);
  return <div className="quick-connect-qr" role="img" aria-label={label} dangerouslySetInnerHTML={{ __html: svg }} />;
}

/** Shown on the device that wants to sign in (TVs default to it). */
export function QuickConnectCard({
  device,
  onSignedIn,
  onUsePassword,
}: {
  device: DeviceRegistration;
  onSignedIn: () => Promise<void>;
  onUsePassword: () => void;
}) {
  const [request, setRequest] = useState<QuickConnectRequest | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const finishing = useRef(false);

  useEffect(() => {
    let active = true;
    setError(null);
    setRequest(null);
    initiateQuickConnect(device)
      .then(next => { if (active) setRequest(next); })
      .catch((reason: unknown) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)); });
    return () => { active = false; };
  }, [device, attempt]);

  useEffect(() => {
    if (!request) return;
    let active = true;
    const timer = window.setInterval(() => {
      void quickConnectStatus(request.Secret).then(async status => {
        if (!active) return;
        if (!status) {
          // Codes expire after ten minutes: show a fresh one.
          setAttempt(value => value + 1);
          return;
        }
        if (!status.Authenticated || finishing.current) return;
        finishing.current = true;
        window.clearInterval(timer);
        try {
          await signInWithQuickConnect(request.Secret, device);
          await onSignedIn();
        } catch (reason) {
          finishing.current = false;
          if (active) setError(reason instanceof Error ? reason.message : String(reason));
        }
      }).catch(() => { /* Transient network failures retry on the next tick. */ });
    }, POLL_MS);
    return () => { active = false; window.clearInterval(timer); };
  }, [request, device, onSignedIn]);

  const code = request?.Code ?? "······";
  const spaced = `${code.slice(0, 3)} ${code.slice(3)}`;
  return (
    <section className="auth-card auth-split" aria-labelledby="auth-flow-title">
      <div className="auth-split-intro">
        <h1 id="auth-flow-title">{t("Sign in with your phone")}</h1>
        <p>{t("Scan the QR code with a phone or computer that is already signed in.")}</p>
        <p>{rich("No camera? Open <b>Settings → Sign in a device</b> there and enter this code:", { b: text => <strong>{text}</strong> })}</p>
        <div className="pairing-code" aria-label={t("Sign-in code {code}", { code: spaced })}>
          {spaced.split("").map((character, index) => (
            <span key={index} className={character === " " ? "pairing-code-gap" : undefined}>{character}</span>
          ))}
        </div>
        {error
          ? <div className="error-card" role="alert">{error}</div>
          : <p className="approval-status" role="status">{request ? t("Waiting for approval…") : t("Getting a code…")}</p>}
      </div>
      <div className="auth-split-main">
        {request ? <QrCode value={quickConnectLink(request.Code)} label={t("QR code to approve sign-in code {code}", { code: spaced })} /> : <div className="quick-connect-qr quick-connect-qr-loading" aria-hidden="true" />}
      </div>
      <div className="auth-links">
        {error ? <OtherWayButton onClick={() => setAttempt(value => value + 1)}>{t("Get a new code")}</OtherWayButton> : null}
        <OtherWayButton autoFocus onClick={onUsePassword}>{t("Use username and password")}</OtherWayButton>
      </div>
    </section>
  );
}

/** Shown on the signed-in device that approves another device's code. */
export function ApproveDeviceForm({ accessToken, initialCode = "" }: { accessToken: string | null; initialCode?: string }) {
  const [code, setCode] = useState(initialCode.replace(/\D/g, "").slice(0, 6));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [approved, setApproved] = useState(false);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (code.length !== 6) return setError(t("Enter the six-digit code shown on the other device."));
    if (!accessToken) return setError(t("Sign in on this device first."));
    setBusy(true);
    setError(null);
    try {
      await approveQuickConnect(code, accessToken);
      setApproved(true);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  if (approved) {
    return <p role="status" className="quick-connect-approved">{t("Approved. The other device is signing in to your account now.")}</p>;
  }
  return (
    <form className="settings-form quick-connect-approve" onSubmit={event => void submit(event)}>
      <label>
        {t("Code shown on the other device")}
        <input
          inputMode="numeric"
          autoComplete="one-time-code"
          pattern="[0-9 ]*"
          maxLength={7}
          value={code}
          autoFocus={!initialCode}
          onChange={event => setCode(event.target.value.replace(/\D/g, "").slice(0, 6))}
        />
      </label>
      <p>{t("Only approve a code from a device you are using right now. It signs in to your account.")}</p>
      {error ? <div className="error-card" role="alert">{error}</div> : null}
      <button className="primary-button" type="submit" disabled={busy}>{busy ? t("Approving…") : t("Sign in this device")}</button>
    </form>
  );
}

/** `/player/link?code=123456`: where the TV's QR code lands. */
export function LinkDevicePage({ accessToken }: { accessToken: string | null }) {
  const code = typeof window === "undefined" ? "" : new URLSearchParams(window.location.search).get("code") ?? "";
  return (
    <section className="quick-connect-page" aria-labelledby="link-device-title">
      <h1 id="link-device-title">{t("Sign in a device")}</h1>
      <p>{t("Approve the code shown on your TV or other device to sign it in to your account.")}</p>
      <ApproveDeviceForm accessToken={accessToken} initialCode={code} />
    </section>
  );
}
