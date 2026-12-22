import "./single-sign-on.css";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { insideVoltApp, t, rememberSingleSignOnTrip, type SingleSignOnProvider, type SingleSignOnTrip } from "@volt/web-foundation";

type Request = <T>(query: string, variables: Record<string, unknown>) => Promise<T>;

const PROVIDER = "query SingleSignOn{singleSignOn{name addresses}}";
const START = "mutation StartSingleSignOn($address:String!){startSingleSignOn(address:$address)}";
/** Leaving takes a moment on a slow connection, but not this long. */
const STUCK_AFTER_MS = 10_000;

/** Sends this browser to the provider, and notices when it never gets there. */
export function useSingleSignOnTrip() {
  const [leaving, setLeaving] = useState(false);
  const [stuck, setStuck] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const stay = useCallback(() => {
    window.clearTimeout(timer.current);
    setLeaving(false);
  }, []);
  useEffect(() => {
    // The Back button can bring this page back exactly as it was left.
    const returned = (event: PageTransitionEvent) => { if (event.persisted) stay(); };
    window.addEventListener("pageshow", returned);
    return () => {
      window.removeEventListener("pageshow", returned);
      window.clearTimeout(timer.current);
    };
  }, [stay]);
  const go = async (trip: SingleSignOnTrip, address: () => Promise<string>) => {
    if (leaving) return;
    setLeaving(true);
    setStuck(false);
    try {
      const url = await address();
      rememberSingleSignOnTrip(trip);
      window.location.assign(url);
      timer.current = window.setTimeout(() => { stay(); setStuck(true); }, STUCK_AFTER_MS);
    } catch (caught) {
      stay();
      throw caught;
    }
  };
  return { leaving, stuck, go };
}

/**
 * "Sign in with Authentik", under a password form. Shows nothing while the owner hasn't
 * set it up, and nothing when that can't be found out: the password always works.
 */
export function SingleSignOnButton({ request, returnTo, signInPath, appHelp }: {
  request: Request;
  /** The page to open once signed in. */
  returnTo: string;
  /** This page, for people who have to open it at another address first. */
  signInPath: string;
  /** What to do inside Volt's own apps, which can't open the provider's page. */
  appHelp: (name: string) => ReactNode;
}) {
  const [provider, setProvider] = useState<SingleSignOnProvider | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { leaving, stuck, go } = useSingleSignOnTrip();
  const ask = useRef(request);
  ask.current = request;
  useEffect(() => {
    let active = true;
    ask.current<{ singleSignOn: SingleSignOnProvider | null }>(PROVIDER, {})
      .then(data => { if (active) setProvider(data.singleSignOn); }, () => { /* The password form is still there. */ });
    return () => { active = false; };
  }, []);
  if (!provider) return null;

  const { name, addresses } = provider;
  const start = async () => {
    setError(null);
    try {
      await go({ name, returnTo, connecting: false }, async () =>
        (await request<{ startSingleSignOn: string }>(START, { address: window.location.origin })).startSingleSignOn);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    }
  };
  return <div className="single-sign-on">
    <span className="single-sign-on__or" aria-hidden="true">{t("or")}</span>
    {insideVoltApp() ? <p>{appHelp(name)}</p>
      : addresses.includes(window.location.origin)
        ? <button type="button" className="secondary-button" disabled={leaving} onClick={() => void start()}>
            {leaving ? t("Opening {name}…", { name }) : t("Sign in with {name}", { name })}</button>
        : addresses[0] ? <>
            <a className="secondary-button" href={`${addresses[0]}${signInPath}`}>{t("Sign in with {name}", { name })}</a>
            <small>{t("This opens {address}, where {name} works.", { address: new URL(addresses[0]).host, name })}</small>
          </> : null}
    {error && <div className="error-card" role="alert">{error}</div>}
    {stuck && <div className="error-card" role="alert">{t("The page of {name} didn’t open.", { name })} {appHelp(name)}</div>}
  </div>;
}
