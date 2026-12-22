import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { Navigate, useLocation, useNavigate } from "react-router-dom";
import { accountRequest } from "./account-request";
import { QuickConnectCard } from "./quick-connect";
import { ChangeServerButton } from "../television-app";
import { OwnerSetupElsewhere, SingleSignOnButton, rich } from "@volt/web-ui";
import { AuthCard, NewAccountForm, OtherWayButton, SignInForm } from "./forms";
import { singleSignOnAppHelp } from "./single-sign-on";
import { isTelevision, isTelevisionBackKey } from "../device";

import {
  ADMIN_SETUP_ROUTE,
  PLAYER_ROOT_ROUTE,
  PLAYER_SIGN_IN_ROUTE,
  browserDeviceId,
  t,
} from "@volt/web-foundation";
import type { AuthSnapshot, OwnerBootstrapStatus, VoltRuntimeLike } from "../runtime/module";
import {
  LOCAL_SERVER_ID,
  browserClientDevice,
  errorMessage,
  initials,
  isClientNotAuthorized,
  lastUsedLabel,
  parseAuthorizationRequest,
  parseHandshake,
  parseSavedAccounts,
  parseServerIdentity,
  pollDelayMs,
  readActiveAccount,
  rememberSignedInAccount,
  writeActiveAccount,
  type ClientAuthorizationRequest,
  type HandshakeAuthorization,
  type SavedAccount,
  type ServerHandshake,
} from "./session";

// The browser player is served by the server it talks to, so there is no
// Connect step: the flow starts at the handshake and walks through
// approval → owner setup | account selector → sign in / create account.

const SIGN_OUT_SAVED_ACCOUNT = "mutation SignOutSavedAccount($userId:String!){signOutSavedAccount(userId:$userId)}";

type Stage =
  | { kind: "loading" }
  | { kind: "approval"; request: ClientAuthorizationRequest; waiting: boolean }
  | { kind: "owner-setup" }
  | { kind: "owner-setup-elsewhere" }
  | { kind: "owner-ready" }
  | { kind: "accounts" }
  | { kind: "pin"; account: SavedAccount }
  | { kind: "sign-in"; username: string; notice: string | null }
  | { kind: "create-account" }
  | { kind: "quick-connect" }
  | { kind: "unavailable"; message: string };

type ServerInfo = {
  serverId: string;
  name: string | null;
  accountCreationAllowed: boolean;
};

export type AuthFlowLocationState = {
  from?: string;
  switchAccount?: boolean;
  /** Opens the sign-in form for this account, e.g. after its password was reset. */
  username?: string;
  notice?: string;
  /** Set while the owner is being created, so the welcome survives the sign-in. */
  ownerSetup?: boolean;
} | null;

export function AuthFlow({
  runtime,
  auth,
}: {
  runtime: VoltRuntimeLike;
  auth: AuthSnapshot;
}) {
  const navigate = useNavigate();
  const location = useLocation();
  const locationState = location.state as AuthFlowLocationState;
  const switchAccount = locationState?.switchAccount === true;
  const destination = locationState?.from ?? PLAYER_ROOT_ROUTE;
  const requestedUsername = locationState?.username ?? null;
  const requestedNotice = locationState?.notice ?? null;
  const device = useMemo(() => browserClientDevice(), []);
  const television = isTelevision(navigator.userAgent);
  // Signing in rebuilds the page around the new account, so this can't be component state.
  const ownerWelcome = locationState?.ownerSetup === true && auth.is_authenticated;
  const [stage, setStage] = useState<Stage>(ownerWelcome ? { kind: "owner-ready" } : { kind: "loading" });
  const [server, setServer] = useState<ServerInfo>({
    serverId: readActiveAccount()?.serverId ?? LOCAL_SERVER_ID,
    name: null,
    accountCreationAllowed: false,
  });
  const [accounts, setAccounts] = useState<SavedAccount[]>([]);
  const [operation, setOperation] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pin, setPin] = useState("");
  const [profileLocked, setProfileLocked] = useState(false);
  const opening = useRef(false);
  const pollAttempt = useRef(0);
  const mounted = useRef(true);
  const currentUserId = !profileLocked && auth.is_authenticated ? auth.viewer?.profile.id ?? null : null;
  const settled = auth.is_authenticated && !switchAccount && operation === null && !ownerWelcome;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const loadAccounts = useCallback(
    async (serverId: string): Promise<SavedAccount[]> => {
      if (!runtime.savedAccounts) return [];
      try {
        const saved = parseSavedAccounts(await runtime.savedAccounts(serverId));
        if (mounted.current) setAccounts(saved);
        return saved;
      } catch {
        return [];
      }
    },
    [runtime],
  );

  const beginApproval = useCallback(
    async (current: HandshakeAuthorization, probe: () => Promise<void>, ownerSetupRequired = false) => {
      if (!runtime.requestClientAuthorization || !runtime.clientAuthorizationStatus) {
        setStage({
          kind: "unavailable",
          message: t("This server has to approve this browser, but this player cannot request approval."),
        });
        return;
      }
      if (current === "denied") {
        setStage({ kind: "approval", request: { state: "DENIED" }, waiting: false });
        return;
      }
      // "pending" means a request already exists (e.g. after a reload): ask
      // for its status so the pairing code is shown again.
      let raw: unknown;
      try {
        raw = await runtime.requestClientAuthorization(device);
      } catch (error) {
        if (!isClientNotAuthorized(error)) throw error;
        // Lost cookies cannot prove ownership of the old install. Request a
        // new approval without modifying that install or its live sessions.
        device.clientDeviceId = browserDeviceId(true);
        raw = await runtime.requestClientAuthorization(device);
      }
      const request = parseAuthorizationRequest(raw);
      if (!mounted.current) return;
      if (!request) throw new Error(t("The server returned an unreadable authorisation response."));
      if (request.state === "APPROVED") {
        // First-run and loopback clients are approved immediately.
        await probe();
        return;
      }
      if (ownerSetupRequired) {
        // There is nobody to approve this device until the server has an owner.
        setStage({ kind: "owner-setup-elsewhere" });
        return;
      }
      pollAttempt.current = 0;
      setStage({ kind: "approval", request, waiting: request.state === "PENDING" });
    },
    [device, runtime],
  );

  const probe = useCallback(async (): Promise<void> => {
    setError(null);
    setStage({ kind: "loading" });
    let handshake: ServerHandshake | null = null;
    if (runtime.handshake) {
      try {
        handshake = parseHandshake(await runtime.handshake(device.clientDeviceId));
      } catch {
        // Older servers have no handshake route; they predate client
        // authorisation, so treat them as approved.
        handshake = null;
      }
    }
    try {
      if (handshake && handshake.clientAuthorization !== "approved") {
        await beginApproval(handshake.clientAuthorization, probe, handshake.ownerSetupRequired === true);
        return;
      }
      let identity = null;
      if (runtime.loadServerIdentity) {
        try {
          identity = parseServerIdentity(await runtime.loadServerIdentity());
        } catch (caught) {
          if (isClientNotAuthorized(caught)) {
            await beginApproval("required", probe);
            return;
          }
        }
      }
      let ownerSetupRequired = handshake?.ownerSetupRequired ?? identity?.ownerSetupRequired ?? null;
      if (ownerSetupRequired === null) {
        const status = (await runtime.loadOwnerBootstrapStatus()) as {
          ownerBootstrapStatus?: OwnerBootstrapStatus;
        };
        ownerSetupRequired = status?.ownerBootstrapStatus?.allowed === true;
      }
      const serverId = identity?.id ?? handshake?.serverId ?? LOCAL_SERVER_ID;
      if (!mounted.current) return;
      setServer({
        serverId,
        name: identity?.name ?? handshake?.serverName ?? null,
        accountCreationAllowed: identity?.accountCreationAllowed === true,
      });
      if (ownerSetupRequired) {
        // Only the server computer may create the owner; say so before the form is filled in.
        const status = (await runtime.loadOwnerBootstrapStatus()) as {
          ownerBootstrapStatus?: OwnerBootstrapStatus;
        } | null;
        if (!mounted.current) return;
        setStage({ kind: status?.ownerBootstrapStatus?.allowed === false ? "owner-setup-elsewhere" : "owner-setup" });
        return;
      }
      const saved = await loadAccounts(serverId);
      if (!mounted.current) return;
      if (requestedUsername) {
        setStage({ kind: "sign-in", username: requestedUsername, notice: requestedNotice });
        return;
      }
      // TVs start with code / QR sign-in: typing a password with a remote is slow.
      setStage(saved.length > 0 ? { kind: "accounts" } : television ? { kind: "quick-connect" } : { kind: "sign-in", username: "", notice: null });
    } catch (caught) {
      if (!mounted.current) return;
      if (isClientNotAuthorized(caught)) {
        setStage({ kind: "approval", request: { state: "REVOKED" }, waiting: false });
        return;
      }
      setStage({ kind: "unavailable", message: errorMessage(caught) });
    }
  }, [beginApproval, device, loadAccounts, requestedNotice, requestedUsername, runtime, television]);

  useEffect(() => {
    if (settled || ownerWelcome || opening.current) return;
    opening.current = true;
    void (async () => {
      try {
        if (switchAccount && auth.is_authenticated) {
          if (!runtime.lockProfile) throw new Error(t("Update this player to switch protected accounts."));
          await runtime.lockProfile();
          setProfileLocked(true);
          writeActiveAccount(null);
        }
        await probe();
      } catch (caught) { setStage({ kind: "unavailable", message: errorMessage(caught) }); }
    })();
    // The flow runs once per mount; later transitions are explicit.
  }, []);

  // Once the previous account is locked the request to switch is done. Left in place,
  // it would lock the account that signs in next.
  useEffect(() => {
    if (switchAccount && !auth.is_authenticated) {
      navigate(location.pathname, { replace: true, state: { ...locationState, switchAccount: false } });
    }
  }, [auth.is_authenticated, switchAccount]);

  // Poll while waiting for an admin: 3 s backing off to 15 s.
  useEffect(() => {
    if (stage.kind !== "approval" || !stage.waiting || stage.request.state !== "PENDING") return;
    const pending = stage.request;
    const delay = pending.nextPollDelayMs ?? pollDelayMs(pollAttempt.current, pending.pollAfterSeconds);
    pollAttempt.current += 1;
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const next = parseAuthorizationRequest(
          await runtime.clientAuthorizationStatus!(device.clientDeviceId),
        );
        if (cancelled || !mounted.current || !next) return;
        if (next.state === "APPROVED") {
          await probe();
          return;
        }
        setStage({
          kind: "approval",
          request: { ...next, pairingCode: next.pairingCode ?? pending.pairingCode },
          waiting: next.state === "PENDING",
        });
      } catch {
        if (cancelled || !mounted.current) return;
        // Transient failure: keep the code on screen and try again later.
        setStage({
          kind: "approval",
          request: { ...pending, nextPollDelayMs: undefined },
          waiting: true,
        });
      }
    }, delay);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [device, probe, runtime, stage]);

  const completeSignIn = useCallback(async () => {
    await rememberSignedInAccount(runtime, server.serverId);
    navigate(destination, { replace: true });
  }, [destination, navigate, runtime, server.serverId]);

  const run = useCallback(
    async (label: string, body: () => Promise<void>) => {
      setOperation(label);
      setError(null);
      try {
        await body();
      } catch (caught) {
        if (!mounted.current) return;
        if (isClientNotAuthorized(caught)) {
          await probe();
          return;
        }
        setError(errorMessage(caught));
      } finally {
        if (mounted.current) setOperation(null);
      }
    },
    [probe],
  );

  const resumeAccount = (account: SavedAccount) => {
    if (account.userId === currentUserId && !switchAccount) {
      navigate(destination, { replace: true });
      return;
    }
    if (!account.signedIn) {
      setError(null);
      setStage({ kind: "sign-in", username: account.username, notice: null });
      return;
    }
    void run(t("Opening {displayName}…", { displayName: account.displayName }), async () => {
      try {
        await runtime.refreshBrowserSession(account.userId);
      } catch (caught) {
        if (isClientNotAuthorized(caught)) throw caught;
        if (/PIN/i.test(errorMessage(caught))) {
          setPin(""); setStage({ kind: "pin", account }); return;
        }
        const failure = caught as { code?: string; status?: number } | null;
        const ended = failure?.code === "UNAUTHENTICATED" || failure?.status === 401 ||
          /invalid refresh token|refresh token.*(?:expired|revoked)|session.*(?:expired|revoked)|refresh cookie is missing|HTTP 401/i.test(errorMessage(caught));
        if (!ended) throw caught;
        await runtime.signOutSavedAccount?.(account.serverId, account.userId).catch(() => false);
        setStage({
          kind: "sign-in",
          username: account.username,
          notice: t("{displayName}'s session has ended. Enter the password to continue.", { displayName: account.displayName }),
        });
        return;
      }
      await completeSignIn();
    });
  };

  const signOutAccount = (account: SavedAccount, removeFromDevice: boolean) => {
    void run(removeFromDevice ? t("Removing account…") : t("Signing out…"), async () => {
      if (account.userId === currentUserId) {
        await runtime.signOutBrowser(auth.session?.id ?? null);
      } else if (account.signedIn) {
        // End the server session too, not just the local tile. The server reads this
        // browser's own cookie for the account, so nobody is switched and an account
        // locked with a PIN can be signed out. If it fails the server may still honour
        // that cookie, so keep the tile and let the user try again.
        try {
          await accountRequest(SIGN_OUT_SAVED_ACCOUNT, { userId: account.userId });
        } catch (caught) {
          if (isClientNotAuthorized(caught)) throw caught;
          throw new Error(t("Couldn't sign {displayName} out on the server. Check the connection and try again.", { displayName: account.displayName }));
        }
      }
      if (removeFromDevice) {
        await runtime.removeSavedAccount?.(account.serverId, account.userId);
      } else {
        await runtime.signOutSavedAccount?.(account.serverId, account.userId);
      }
      if (readActiveAccount()?.userId === account.userId) writeActiveAccount(null);
      const saved = await loadAccounts(server.serverId);
      if (mounted.current && saved.length === 0) {
        setStage({ kind: "sign-in", username: "", notice: null });
      }
    });
  };

  if (settled) {
    return <Navigate to={destination} replace />;
  }

  const busy = operation !== null;
  const serverLabel = server.name ?? (typeof window === "undefined" ? t("this server") : window.location.host);

  return (
    <div className="sign-in-page auth-flow">
      <div className="auth-flow-brand" aria-hidden="true">
        <svg viewBox="0 0 28 42"><path d="M15 1H28L17 17H27L3 41L10 23H1Z" fill="currentColor" /></svg>
        <span>VOLT</span>
      </div>
      {stage.kind === "loading" ? (
        <AuthCard title={t("Connecting")}>
          <p role="status">{t("Connecting to your server…")}</p>
        </AuthCard>
      ) : null}
      {stage.kind === "unavailable" ? (
        <AuthCard title={t("Server unavailable")}>
          <div className="error-card" role="alert">{stage.message}</div>
          <button className="primary-button" type="button" onClick={() => { if (switchAccount && auth.is_authenticated) {
              void runtime.lockProfile?.().then(() => { setProfileLocked(true); writeActiveAccount(null); return probe(); }).catch(caught => setStage({ kind: "unavailable", message: errorMessage(caught) }));
            } else { void probe(); } }}>
            {t("Try again")}
          </button>
        </AuthCard>
      ) : null}
      {stage.kind === "approval" ? (
        <ApprovalCard
          request={stage.request}
          waiting={stage.waiting}
          host={typeof window === "undefined" ? "" : window.location.host}
          onCancel={() => setStage({ ...stage, waiting: false })}
          onResume={() => {
            // "Check again" checks now, then backs off from 3 s again.
            pollAttempt.current = 0;
            setStage({ ...stage, request: { ...stage.request, nextPollDelayMs: 0 }, waiting: true });
          }}
          onRequestAgain={() =>
            void run(t("Requesting approval…"), () => beginApproval("required", probe))
          }
          busy={busy}
          error={error}
        />
      ) : null}
      {stage.kind === "owner-setup" ? (
        <NewAccountForm
          eyebrow={t("First-time setup")}
          title={t("Create the owner account")}
          body={t("This server has no owner yet. The owner manages libraries, users and which devices may connect.")}
          submitLabel={t("Create owner")}
          busyLabel={t("Creating owner…")}
          busy={busy}
          error={error}
          onSubmit={(input) =>
            run(t("Creating owner…"), async () => {
              navigate(location.pathname, { replace: true, state: { ...locationState, ownerSetup: true } });
              await runtime.bootstrapOwnerBrowser(input.username, input.displayName, input.password, device);
              await rememberSignedInAccount(runtime, server.serverId);
              setStage({ kind: "owner-ready" });
            })
          }
        />
      ) : null}
      {stage.kind === "owner-setup-elsewhere" ? (
        <OwnerSetupElsewhere path="/player/" onRetry={() => void probe()} />
      ) : null}
      {stage.kind === "owner-ready" ? (
        <AuthCard
          eyebrow={t("All set")}
          title={t("Welcome, {name}", { name: auth.viewer?.profile.display_name ?? t("owner") })}
          body={television
            ? t("Your account is ready. Finish setting up from a phone or computer, and your films and shows will appear here.")
            : t("Your account is ready. Next, add your films, shows and music, and connect your TV or phone. Setup takes you through it one step at a time.")}
        >
          {television
            ? <ServerFact label={t("Server settings")} value={`${window.location.host}/admin`} />
            : <a className="primary-button" href={ADMIN_SETUP_ROUTE}>{t("Set up your server")}</a>}
          <button className={television ? "primary-button" : "secondary-button"} type="button" autoFocus={television} onClick={() => navigate(destination, { replace: true })}>
            {television ? t("Start using Volt") : t("I'll do this later")}
          </button>
        </AuthCard>
      ) : null}
      {stage.kind === "pin" ? (
        <AuthCard eyebrow={serverLabel} title={t("Unlock {displayName}", { displayName: stage.account.displayName })}>
          <form className="stack" onSubmit={event => { event.preventDefault(); void run(t("Unlocking…"), async () => {
            await runtime.refreshBrowserSession(stage.account.userId, pin); setPin(""); await completeSignIn();
          }); }}>
            <label>{t("Account PIN")}<input autoFocus type="password" inputMode="numeric" autoComplete="off" pattern="[0-9]{4,6}" minLength={4} maxLength={6} required value={pin} onChange={event => setPin(event.target.value)} /></label>
            <p>{rich("Forgot your PIN? Ask the person who runs this server to make a new one on the Users page. On the server computer, {command} removes it.", { command: <code>volt users clear-pin --username {stage.account.username}</code> })}</p>
            {error ? <div className="error-card" role="alert">{error}</div> : null}
            <button className="primary-button" type="submit" disabled={busy}>{busy ? t("Unlocking…") : t("Unlock account")}</button>
            <OtherWayButton disabled={busy} onClick={() => { setPin(""); setError(null); setStage({ kind: "accounts" }); }}>{t("Back to accounts")}</OtherWayButton>
          </form>
        </AuthCard>
      ) : null}
      {stage.kind === "accounts" ? (
        <AccountSelector
          accounts={accounts}
          currentUserId={currentUserId}
          serverLabel={serverLabel}
          accountCreationAllowed={server.accountCreationAllowed}
          busy={busy}
          operation={operation}
          error={error}
          onResume={resumeAccount}
          onSignOut={(account) => signOutAccount(account, false)}
          onRemove={(account) => signOutAccount(account, true)}
          onAddAccount={() => {
            setError(null);
            setStage({ kind: "sign-in", username: "", notice: null });
          }}
          onCreateAccount={() => {
            setError(null);
            setStage({ kind: "create-account" });
          }}
          onDone={switchAccount && currentUserId ? () => navigate(destination, { replace: true }) : null}
        />
      ) : null}
      {stage.kind === "quick-connect" ? (
        <QuickConnectCard
          device={device}
          onSignedIn={async () => {
            await runtime.maybeRestoreBrowserSession();
            await completeSignIn();
          }}
          onUsePassword={() => {
            setError(null);
            setStage({ kind: "sign-in", username: "", notice: null });
          }}
        />
      ) : null}
      {stage.kind === "sign-in" ? (
        <SignInForm
          key={stage.username}
          initialUsername={stage.username}
          notice={stage.notice}
          busy={busy}
          error={error}
          accountCreationAllowed={server.accountCreationAllowed}
          onBack={
            accounts.length > 0
              ? () => {
                  setError(null);
                  setStage({ kind: "accounts" });
                }
              : null
          }
          onCreateAccount={() => {
            setError(null);
            setStage({ kind: "create-account" });
          }}
          onQuickConnect={() => {
            setError(null);
            setStage({ kind: "quick-connect" });
          }}
          otherWay={television ? null : (
            <SingleSignOnButton request={accountRequest} returnTo={destination} signInPath={PLAYER_SIGN_IN_ROUTE} appHelp={singleSignOnAppHelp} />
          )}
          onSubmit={(username, password, pin, twoFactorCode) =>
            run(t("Signing in…"), async () => {
              if (twoFactorCode) await runtime.signInBrowser(username, password, device, pin, twoFactorCode);
              else await runtime.signInBrowser(username, password, device, pin);
              await completeSignIn();
            })
          }
        />
      ) : null}
      {stage.kind === "create-account" ? (
        <NewAccountForm
          eyebrow={serverLabel}
          title={t("Create account")}
          body={t("Pick a username and password. You can add more accounts to this browser later.")}
          submitLabel={t("Create account")}
          busyLabel={t("Creating account…")}
          busy={busy}
          error={error}
          onBack={() => {
            setError(null);
            setStage(accounts.length > 0 ? { kind: "accounts" } : { kind: "sign-in", username: "", notice: null });
          }}
          onSubmit={(input) =>
            run(t("Creating account…"), async () => {
              if (!runtime.createAccountBrowser) {
                throw new Error(t("This player cannot create accounts on this server."));
              }
              await runtime.createAccountBrowser(input.username, input.displayName, input.password, device);
              await completeSignIn();
            })
          }
        />
      ) : null}
      <ChangeServerButton />
    </div>
  );
}

function ApprovalCard({
  request,
  waiting,
  host,
  busy,
  error,
  onCancel,
  onResume,
  onRequestAgain,
}: {
  request: ClientAuthorizationRequest;
  waiting: boolean;
  host: string;
  busy: boolean;
  error: string | null;
  onCancel: () => void;
  onResume: () => void;
  onRequestAgain: () => void;
}) {
  if (request.state === "DENIED" || request.state === "REVOKED") {
    const denied = request.state === "DENIED";
    return (
      <AuthCard
        eyebrow={t("Volt server found")}
        title={denied ? t("Access denied") : t("Access revoked")}
        body={
          denied
            ? t("The server owner declined this browser. Ask them to approve it, then request access again.")
            : t("The server owner revoked this browser's access. Signed-in accounts were ended on the server.")
        }
      >
        <ServerFact label={t("Server")} value={host} />
        {error ? <div className="error-card" role="alert">{error}</div> : null}
        <button className="primary-button" type="button" disabled={busy} onClick={onRequestAgain}>
          {busy ? t("Requesting…") : t("Request access again")}
        </button>
      </AuthCard>
    );
  }
  const code = request.pairingCode ?? "······";
  return (
    <AuthCard
      eyebrow={t("Volt server found")}
      title={t("Waiting for approval")}
      body={t("This server only shows its library to devices its owner has approved.")}
    >
      <div className="pairing-code" aria-label={t("Pairing code {code}", { code })}>
        {code.split("").map((character, index) => (
          <span key={index} className={character === "-" ? "pairing-code-gap" : undefined}>
            {character}
          </span>
        ))}
      </div>
      <ServerFact label={t("Server")} value={host} />
      <ol className="approval-steps">
        <li>{rich("Ask the owner to open <b>Server settings → Devices</b> and approve code {code}", { b: text => <strong>{text}</strong>, code: <strong>{code}</strong> })}</li>
        <li>{rich("or run {command} on the server.", { command: <code>volt clients approve {code}</code> })}</li>
      </ol>
      <p className="approval-status" role="status">
        {waiting ? t("Checking for approval automatically…") : t("Stopped checking for approval.")}
      </p>
      {error ? <div className="error-card" role="alert">{error}</div> : null}
      {waiting ? (
        <button className="secondary-button" type="button" onClick={onCancel}>
          {t("Cancel")}
        </button>
      ) : (
        <button className="primary-button" type="button" onClick={onResume}>
          {t("Check again")}
        </button>
      )}
    </AuthCard>
  );
}

function ServerFact({ label, value }: { label: string; value: string }) {
  return (
    <dl className="auth-fact">
      <dt>{label}</dt>
      <dd>{value}</dd>
    </dl>
  );
}

function AccountSelector({
  accounts,
  currentUserId,
  serverLabel,
  accountCreationAllowed,
  busy,
  operation,
  error,
  onResume,
  onSignOut,
  onRemove,
  onAddAccount,
  onCreateAccount,
  onDone,
}: {
  accounts: SavedAccount[];
  currentUserId: string | null;
  serverLabel: string;
  accountCreationAllowed: boolean;
  busy: boolean;
  operation: string | null;
  error: string | null;
  onResume: (account: SavedAccount) => void;
  onSignOut: (account: SavedAccount) => void;
  onRemove: (account: SavedAccount) => void;
  onAddAccount: () => void;
  onCreateAccount: () => void;
  onDone: (() => void) | null;
}) {
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const menu = useRef<HTMLLIElement>(null);
  const now = Date.now();
  useEffect(() => {
    if (!menuFor) return;
    menu.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    const outside = (event: PointerEvent) => {
      if (!menu.current?.contains(event.target as Node)) setMenuFor(null);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [menuFor]);
  // Escape, or Back on a TV remote, closes the menu and returns to its button.
  const menuKeys = (event: ReactKeyboardEvent<HTMLLIElement>) => {
    if (!menuFor) return;
    if (event.key === "Escape" || isTelevisionBackKey(event.nativeEvent)) {
      event.preventDefault();
      event.stopPropagation();
      menu.current?.querySelector<HTMLElement>('[aria-haspopup="menu"]')?.focus();
      setMenuFor(null);
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const items = [...(menu.current?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
      const step = event.key === "ArrowDown" ? 1 : -1;
      const next = items[(items.indexOf(document.activeElement as HTMLElement) + step + items.length) % items.length];
      event.preventDefault();
      event.stopPropagation();
      next?.focus();
    }
  };
  return (
    <section className="account-selector" aria-labelledby="auth-flow-title">
      <span className="eyebrow">{serverLabel}</span>
      <h1 id="auth-flow-title">{t("Who's watching?")}</h1>
      <ul className="account-grid" aria-label={t("Accounts on this browser")}>
        {accounts.map((account) => {
          const current = account.userId === currentUserId;
          const menuOpen = menuFor === account.userId;
          return (
            <li key={account.userId} className="account-tile-wrap" ref={menuOpen ? menu : undefined} onKeyDown={menuOpen ? menuKeys : undefined}>
              <button
                type="button"
                className={`account-tile${current ? " current" : ""}`}
                disabled={busy}
                onClick={() => onResume(account)}
                aria-label={t("Continue as {displayName}", { displayName: account.displayName })}
              >
                <span className={`account-avatar tone-${avatarTone(account.userId)}`} aria-hidden="true">
                  {account.avatarUrl ? <img src={account.avatarUrl} alt="" /> : initials(account.displayName)}
                </span>
                <strong>{account.displayName}</strong>
                <small>@{account.username}</small>
                <small className="account-tile-meta">
                  {current ? t("Current") : account.signedIn ? lastUsedLabel(account.lastUsedAtMs, now) : t("Signed out")}
                </small>
              </button>
              <button
                type="button"
                className="account-tile-menu-button"
                aria-label={t("Options for {displayName}", { displayName: account.displayName })}
                aria-haspopup="menu"
                aria-expanded={menuOpen}
                disabled={busy}
                onClick={() => setMenuFor(menuOpen ? null : account.userId)}
              >
                <span aria-hidden="true">⋯</span>
              </button>
              {menuOpen ? (
                <div className="account-tile-menu" role="menu">
                  {account.signedIn || current ? (
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        setMenuFor(null);
                        onSignOut(account);
                      }}
                    >
                      {t("Sign out")}
                    </button>
                  ) : null}
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setMenuFor(null);
                      onRemove(account);
                    }}
                  >
                    {t("Remove from this device")}
                  </button>
                </div>
              ) : null}
            </li>
          );
        })}
        <li className="account-tile-wrap">
          <button type="button" className="account-tile account-tile-action" disabled={busy} onClick={onAddAccount}>
            <span className="account-avatar account-avatar-add" aria-hidden="true">+</span>
            <strong>{t("Add account")}</strong>
            <small>{t("Sign in with a username")}</small>
          </button>
        </li>
        {accountCreationAllowed ? (
          <li className="account-tile-wrap">
            <button type="button" className="account-tile account-tile-action" disabled={busy} onClick={onCreateAccount}>
              <span className="account-avatar account-avatar-add" aria-hidden="true">✦</span>
              <strong>{t("Create account")}</strong>
              <small>{t("New on this server")}</small>
            </button>
          </li>
        ) : null}
      </ul>
      {operation ? <p role="status">{operation}</p> : null}
      {error ? <div className="error-card" role="alert">{error}</div> : null}
      {onDone ? (
        <button type="button" className="secondary-button account-selector-done" onClick={onDone}>
          {t("Back to Volt")}
        </button>
      ) : null}
    </section>
  );
}

function avatarTone(userId: string): number {
  let hash = 0;
  for (const character of userId) hash = (hash * 31 + character.charCodeAt(0)) >>> 0;
  return hash % 6;
}
