import { BrowserTransportAdapter } from "../runtime/adapters";
import { FormEvent, ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Navigate, useLocation, useNavigate } from "react-router-dom";
import { QuickConnectCard } from "./quick-connect";
import { isTelevision } from "../device";

import {
  PLAYER_ROOT_ROUTE,
  browserDeviceId,
  normalizeAuthSnapshot,
} from "@volt/web-foundation";
import type { AuthSnapshot, OwnerBootstrapStatus, VoltRuntimeLike } from "../runtime/module";
import {
  LOCAL_SERVER_ID,
  PASSWORD_MIN_LENGTH,
  browserClientDevice,
  errorMessage,
  initials,
  isClientNotAuthorized,
  lastUsedLabel,
  parseAuthorizationRequest,
  parseHandshake,
  parseSavedAccounts,
  parseServerIdentity,
  passwordStrength,
  pollDelayMs,
  readActiveAccount,
  validateNewAccount,
  writeActiveAccount,
  type ClientAuthorizationRequest,
  type HandshakeAuthorization,
  type SavedAccount,
  type ServerHandshake,
} from "./session";

// The browser player is served by the server it talks to, so there is no
// Connect step: the flow starts at the handshake and walks through
// approval → owner setup | account selector → sign in / create account.

type Stage =
  | { kind: "loading" }
  | { kind: "approval"; request: ClientAuthorizationRequest; waiting: boolean }
  | { kind: "owner-setup" }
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

export type AuthFlowLocationState = { from?: string; switchAccount?: boolean } | null;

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
  const device = useMemo(() => browserClientDevice(), []);
  const [stage, setStage] = useState<Stage>({ kind: "loading" });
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
  const settled = auth.is_authenticated && !switchAccount && operation === null;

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
    async (current: HandshakeAuthorization, probe: () => Promise<void>) => {
      if (!runtime.requestClientAuthorization || !runtime.clientAuthorizationStatus) {
        setStage({
          kind: "unavailable",
          message: "This server has to approve this browser, but this player cannot request approval.",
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
      if (!request) throw new Error("The server returned an unreadable authorisation response.");
      if (request.state === "APPROVED") {
        // First-run and loopback clients are approved immediately.
        await probe();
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
        await beginApproval(handshake.clientAuthorization, probe);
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
        setStage({ kind: "owner-setup" });
        return;
      }
      const saved = await loadAccounts(serverId);
      if (!mounted.current) return;
      // TVs start with code / QR sign-in: typing a password with a remote is slow.
      const tv = typeof navigator !== "undefined" && isTelevision(navigator.userAgent);
      setStage(saved.length > 0 ? { kind: "accounts" } : tv ? { kind: "quick-connect" } : { kind: "sign-in", username: "", notice: null });
    } catch (caught) {
      if (!mounted.current) return;
      if (isClientNotAuthorized(caught)) {
        setStage({ kind: "approval", request: { state: "REVOKED" }, waiting: false });
        return;
      }
      setStage({ kind: "unavailable", message: errorMessage(caught) });
    }
  }, [beginApproval, device, loadAccounts, runtime]);

  useEffect(() => {
    if (settled || opening.current) return;
    opening.current = true;
    void (async () => {
      try {
        if (switchAccount && auth.is_authenticated) {
          if (!runtime.lockProfile) throw new Error("Update this player to switch protected accounts.");
          await runtime.lockProfile();
          setProfileLocked(true);
          writeActiveAccount(null);
        }
        await probe();
      } catch (caught) { setStage({ kind: "unavailable", message: errorMessage(caught) }); }
    })();
    // The flow runs once per mount; later transitions are explicit.
  }, []);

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
    const snapshot = normalizeAuthSnapshot(runtime.authSnapshot());
    const viewer = snapshot.viewer;
    if (!snapshot.is_authenticated || !viewer) {
      throw new Error("Browser session did not reach an authenticated state.");
    }
    const account: SavedAccount = {
      serverId: server.serverId,
      userId: viewer.profile.id,
      username: viewer.profile.username,
      displayName: viewer.profile.display_name,
      avatarUrl: null,
      lastUsedAtMs: 0,
      signedIn: true,
    };
    try {
      await runtime.rememberAccount?.(account);
    } catch (caught) {
      console.warn("Failed to remember browser account", caught);
    }
    writeActiveAccount({ serverId: server.serverId, userId: viewer.profile.id });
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
    void run(`Opening ${account.displayName}…`, async () => {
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
          notice: `${account.displayName}'s session has ended. Enter the password to continue.`,
        });
        return;
      }
      await completeSignIn();
    });
  };

  const signOutAccount = (account: SavedAccount, removeFromDevice: boolean) => {
    void run(removeFromDevice ? "Removing account…" : "Signing out…", async () => {
      const previousUserId = currentUserId;
      if (account.userId === currentUserId) {
        await runtime.signOutBrowser(auth.session?.id ?? null);
      } else if (account.signedIn) {
        // End the server session too, not just the local tile: resume that
        // account's cookie, sign it out, then return to whoever was active.
        let revocationFailure: unknown = null;
        try {
          await runtime.refreshBrowserSession(account.userId);
          const snapshot = normalizeAuthSnapshot(runtime.authSnapshot());
          await runtime.signOutBrowser(snapshot.session?.id ?? null);
        } catch (caught) {
          revocationFailure = caught;
        }
        if (previousUserId) {
          await runtime.refreshBrowserSession(previousUserId).catch(() => undefined);
        }
        // A session that has already ended is fine to forget. Any other failure
        // means the server may still honour this browser's cookie for the account,
        // so keep the tile and let the user try again.
        if (revocationFailure !== null) {
          const failure = revocationFailure as { code?: string; status?: number } | null;
          const ended = failure?.code === "UNAUTHENTICATED" || failure?.status === 401 ||
            /invalid refresh token|refresh token.*(?:expired|revoked)|session.*(?:expired|revoked)|refresh cookie is missing|HTTP 401/i.test(errorMessage(revocationFailure));
          if (!ended) {
            throw new Error(`Couldn't sign ${account.displayName} out on the server. Check the connection and try again.`);
          }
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
  const serverLabel = server.name ?? (typeof window === "undefined" ? "this server" : window.location.host);

  return (
    <div className="sign-in-page auth-flow">
      <div className="auth-flow-brand" aria-hidden="true">
        <svg viewBox="0 0 28 42"><path d="M15 1H28L17 17H27L3 41L10 23H1Z" fill="currentColor" /></svg>
        <span>VOLT</span>
      </div>
      {stage.kind === "loading" ? (
        <AuthCard eyebrow="Volt" title="Connecting">
          <p role="status">Connecting to your server…</p>
        </AuthCard>
      ) : null}
      {stage.kind === "unavailable" ? (
        <AuthCard eyebrow="Volt" title="Server unavailable">
          <div className="error-card" role="alert">{stage.message}</div>
          <button className="primary-button" type="button" onClick={() => { if (switchAccount && auth.is_authenticated) {
              void runtime.lockProfile?.().then(() => { setProfileLocked(true); writeActiveAccount(null); return probe(); }).catch(caught => setStage({ kind: "unavailable", message: errorMessage(caught) }));
            } else { void probe(); } }}>
            Try again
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
            void run("Requesting approval…", () => beginApproval("required", probe))
          }
          busy={busy}
          error={error}
        />
      ) : null}
      {stage.kind === "owner-setup" ? (
        <NewAccountForm
          eyebrow="First-time setup"
          title="Create the owner account"
          body="This server has no owner yet. The owner manages libraries, users and which devices may connect."
          submitLabel="Create owner"
          busyLabel="Creating owner…"
          busy={busy}
          error={error}
          onSubmit={(input) =>
            run("Creating owner…", async () => {
              await runtime.bootstrapOwnerBrowser(input.username, input.displayName, input.password, device);
              await completeSignIn();
            })
          }
        />
      ) : null}
      {stage.kind === "pin" ? (
        <AuthCard eyebrow={serverLabel} title={`Unlock ${stage.account.displayName}`}>
          <form className="stack" onSubmit={event => { event.preventDefault(); void run("Unlocking…", async () => {
            await runtime.refreshBrowserSession(stage.account.userId, pin); setPin(""); await completeSignIn();
          }); }}>
            <label>Account PIN<input autoFocus type="password" inputMode="numeric" autoComplete="off" pattern="[0-9]{4,6}" minLength={4} maxLength={6} required value={pin} onChange={event => setPin(event.target.value)} /></label>
            <p>Forgot your PIN? Ask a server administrator to reset it.</p>
            {error ? <div className="error-card" role="alert">{error}</div> : null}
            <button className="primary-button" type="submit" disabled={busy}>{busy ? "Unlocking…" : "Unlock account"}</button>
            <button className="link-button" type="button" disabled={busy} onClick={() => { setPin(""); setError(null); setStage({ kind: "accounts" }); }}>Back to accounts</button>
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
          onSubmit={(username, password, pin, twoFactorCode) =>
            run("Signing in…", async () => {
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
          title="Create account"
          body="Pick a username and password. You can add more accounts to this browser later."
          submitLabel="Create account"
          busyLabel="Creating account…"
          busy={busy}
          error={error}
          onBack={() => {
            setError(null);
            setStage(accounts.length > 0 ? { kind: "accounts" } : { kind: "sign-in", username: "", notice: null });
          }}
          onSubmit={(input) =>
            run("Creating account…", async () => {
              if (!runtime.createAccountBrowser) {
                throw new Error("This player cannot create accounts on this server.");
              }
              await runtime.createAccountBrowser(input.username, input.displayName, input.password, device);
              await completeSignIn();
            })
          }
        />
      ) : null}
    </div>
  );
}

function AuthCard({
  eyebrow,
  title,
  body,
  children,
  wide = false,
}: {
  eyebrow: string;
  title: string;
  body?: ReactNode;
  children?: ReactNode;
  wide?: boolean;
}) {
  return (
    <section className={`auth-card${wide ? " auth-card-wide" : ""}`} aria-labelledby="auth-flow-title">
      <span className="eyebrow">{eyebrow}</span>
      <h1 id="auth-flow-title">{title}</h1>
      {body ? <p>{body}</p> : null}
      {children}
    </section>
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
        eyebrow="Volt server found"
        title={denied ? "Access denied" : "Access revoked"}
        body={
          denied
            ? "The server owner declined this browser. Ask them to approve it, then request access again."
            : "The server owner revoked this browser's access. Signed-in accounts were ended on the server."
        }
      >
        <ServerFact label="Server" value={host} />
        {error ? <div className="error-card" role="alert">{error}</div> : null}
        <button className="primary-button" type="button" disabled={busy} onClick={onRequestAgain}>
          {busy ? "Requesting…" : "Request access again"}
        </button>
      </AuthCard>
    );
  }
  const code = request.pairingCode ?? "······";
  return (
    <AuthCard
      eyebrow="Volt server found"
      title="Waiting for approval"
      body="This server only shows its library to devices its owner has approved."
    >
      <div className="pairing-code" aria-label={`Pairing code ${code}`}>
        {code.split("").map((character, index) => (
          <span key={index} className={character === "-" ? "pairing-code-gap" : undefined}>
            {character}
          </span>
        ))}
      </div>
      <ServerFact label="Server" value={host} />
      <ol className="approval-steps">
        <li>
          Open <strong>Volt admin → Clients</strong> and approve code <strong>{code}</strong>
        </li>
        <li>
          or run <code>volt clients approve {code}</code> on the server.
        </li>
      </ol>
      <p className="approval-status" role="status">
        {waiting ? "Checking for approval automatically…" : "Stopped checking for approval."}
      </p>
      {error ? <div className="error-card" role="alert">{error}</div> : null}
      {waiting ? (
        <button className="secondary-button" type="button" onClick={onCancel}>
          Cancel
        </button>
      ) : (
        <button className="primary-button" type="button" onClick={onResume}>
          Check again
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
  const now = Date.now();
  return (
    <section className="account-selector" aria-labelledby="auth-flow-title">
      <span className="eyebrow">{serverLabel}</span>
      <h1 id="auth-flow-title">Who's watching?</h1>
      <ul className="account-grid" aria-label="Accounts on this browser">
        {accounts.map((account) => {
          const current = account.userId === currentUserId;
          const menuOpen = menuFor === account.userId;
          return (
            <li key={account.userId} className="account-tile-wrap">
              <button
                type="button"
                className={`account-tile${current ? " current" : ""}`}
                disabled={busy}
                onClick={() => onResume(account)}
                aria-label={`Continue as ${account.displayName}`}
              >
                <span className={`account-avatar tone-${avatarTone(account.userId)}`} aria-hidden="true">
                  {account.avatarUrl ? <img src={account.avatarUrl} alt="" /> : initials(account.displayName)}
                </span>
                <strong>{account.displayName}</strong>
                <small>@{account.username}</small>
                <small className="account-tile-meta">
                  {current ? "Current" : account.signedIn ? lastUsedLabel(account.lastUsedAtMs, now) : "Signed out"}
                </small>
              </button>
              <button
                type="button"
                className="account-tile-menu-button"
                aria-label={`Options for ${account.displayName}`}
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
                      Sign out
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
                    Remove from this device
                  </button>
                </div>
              ) : null}
            </li>
          );
        })}
        <li className="account-tile-wrap">
          <button type="button" className="account-tile account-tile-action" disabled={busy} onClick={onAddAccount}>
            <span className="account-avatar account-avatar-add" aria-hidden="true">+</span>
            <strong>Add account</strong>
            <small>Sign in with a username</small>
          </button>
        </li>
        {accountCreationAllowed ? (
          <li className="account-tile-wrap">
            <button type="button" className="account-tile account-tile-action" disabled={busy} onClick={onCreateAccount}>
              <span className="account-avatar account-avatar-add" aria-hidden="true">✦</span>
              <strong>Create account</strong>
              <small>New on this server</small>
            </button>
          </li>
        ) : null}
      </ul>
      {operation ? <p role="status">{operation}</p> : null}
      {error ? <div className="error-card" role="alert">{error}</div> : null}
      {onDone ? (
        <button type="button" className="secondary-button account-selector-done" onClick={onDone}>
          Back to Volt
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

function SignInForm({
  initialUsername,
  notice,
  busy,
  error,
  accountCreationAllowed,
  onBack,
  onCreateAccount,
  onQuickConnect,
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
    if (!username.trim()) return setLocalError("Username is required.");
    if (!password) return setLocalError("Password is required.");
    setLocalError(null);
    if(changeRequired) {
      if (newPassword !== confirmation) return setLocalError("The new passwords do not match.");
      setChanging(true);
      try {
        const transport=new BrowserTransportAdapter(window.location.origin);
        const result=await transport.execute({query:"mutation CompleteRequiredPasswordChange($username:String!,$currentPassword:String!,$newPassword:String!,$authenticatorCode:String){completeRequiredPasswordChange(username:$username,currentPassword:$currentPassword,newPassword:$newPassword,authenticatorCode:$authenticatorCode)}",variables:{username:username.trim(),currentPassword:password,newPassword,authenticatorCode:factor || null}}) as {data?:{completeRequiredPasswordChange:boolean};errors?:Array<{message?:string;extensions?:{code?:string}}>};
        if(!result.data?.completeRequiredPasswordChange) {
          const error=result.errors?.[0];
          if(/TWO_FACTOR/.test(error?.extensions?.code ?? "")) setFactorRequired(true);
          throw new Error(error?.message || "The new password could not be saved.");
        }
        setPassword(newPassword);setNewPassword("");setConfirmation("");setChangeRequired(false);setFactor("");setChanged(true);
        if(!factorRequired && !factor) await onSubmit(username.trim(),newPassword,pin || undefined);
      } catch(reason) {setLocalError(reason instanceof Error ? reason.message : "The new password could not be saved.");}
      finally {setChanging(false);}
      return;
    }
    await onSubmit(username.trim(), password, pin || undefined, factor || undefined);
  };

  return (
    <form className="auth-card" onSubmit={(event) => void submit(event)} aria-labelledby="auth-flow-title">
      <span className="eyebrow">Volt</span>
      <h1 id="auth-flow-title">{prefilled ? `Welcome back` : "Sign in"}</h1>
      <p>{notice ?? "Use the same Volt username and password on every device connected to this server."}</p>
      <label>
        Username
        <input
          value={username}
          autoComplete="username"
          autoCapitalize="none"
          spellCheck={false}
          autoFocus={!prefilled}
          onChange={(event) => setUsername(event.target.value)}
        />
      </label>
      <label>
        Password
        <input
          type="password"
          value={password}
          autoComplete="current-password"
          autoFocus={prefilled}
          onChange={(event) => setPassword(event.target.value)}
        />
      </label>
      {changeRequired && <><label>New password<input type="password" autoComplete="new-password" minLength={8} required value={newPassword} onChange={e=>setNewPassword(e.target.value)}/></label><label>Confirm new password<input type="password" autoComplete="new-password" required value={confirmation} onChange={e=>setConfirmation(e.target.value)}/></label></>}
      {changed && <p role="status">Password updated. Use a fresh verification code to sign in.</p>}
      {factorRequired && <label>Authenticator or recovery code<input autoFocus autoComplete="one-time-code" required maxLength={32} value={factor} onChange={e=>setFactor(e.target.value)} /></label>}
      {pinRequired ? <label>Account PIN<input autoFocus type="password" inputMode="numeric" autoComplete="off" minLength={4} maxLength={6} required value={pin} onChange={event => setPin(event.target.value)} /></label> : null}
      {localError ?? error ? <div className="error-card" role="alert">{localError ?? error}</div> : null}
      <button className="primary-button" disabled={busy || changing} type="submit">
        {changing ? "Saving…" : changeRequired ? "Change password" : busy ? "Signing in…" : "Sign in"}
      </button>
      <div className="auth-links">
        {onBack ? (
          <button type="button" className="link-button" onClick={onBack}>
            Back to accounts
          </button>
        ) : null}
        {accountCreationAllowed ? (
          <button type="button" className="link-button" onClick={onCreateAccount}>
            Create account
          </button>
        ) : null}
        {onQuickConnect ? (
          <button type="button" className="link-button" onClick={onQuickConnect}>
            Use a code from your phone instead
          </button>
        ) : null}
      </div>
    </form>
  );
}

type NewAccountInput = { displayName: string; username: string; password: string };

function NewAccountForm({
  eyebrow,
  title,
  body,
  submitLabel,
  busyLabel,
  busy,
  error,
  onBack,
  onSubmit,
}: {
  eyebrow: string;
  title: string;
  body: string;
  submitLabel: string;
  busyLabel: string;
  busy: boolean;
  error: string | null;
  onBack?: () => void;
  onSubmit: (input: NewAccountInput) => Promise<void>;
}) {
  const [displayName, setDisplayName] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);
  const strength = passwordStrength(password);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const problem = validateNewAccount({ displayName, username, password, confirmPassword });
    setLocalError(problem);
    if (problem) return;
    await onSubmit({ displayName: displayName.trim(), username: username.trim(), password });
  };

  return (
    <form className="auth-card" onSubmit={(event) => void submit(event)} aria-labelledby="auth-flow-title">
      <span className="eyebrow">{eyebrow}</span>
      <h1 id="auth-flow-title">{title}</h1>
      <p>{body}</p>
      <label>
        Display name
        <input value={displayName} autoComplete="name" onChange={(event) => setDisplayName(event.target.value)} />
      </label>
      <label>
        Username
        <input value={username} autoComplete="username" onChange={(event) => setUsername(event.target.value)} />
      </label>
      <label>
        Password
        <input
          type="password"
          value={password}
          autoComplete="new-password"
          aria-describedby="password-strength"
          onChange={(event) => setPassword(event.target.value)}
        />
      </label>
      <div className={`password-strength score-${password ? strength.score : 0}`} id="password-strength">
        <span aria-hidden="true" />
        <small>{password ? strength.label : `At least ${PASSWORD_MIN_LENGTH} characters`}</small>
      </div>
      <label>
        Confirm password
        <input
          type="password"
          value={confirmPassword}
          autoComplete="new-password"
          onChange={(event) => setConfirmPassword(event.target.value)}
        />
      </label>
      {localError ?? error ? <div className="error-card" role="alert">{localError ?? error}</div> : null}
      <button className="primary-button" disabled={busy} type="submit">
        {busy ? busyLabel : submitLabel}
      </button>
      {onBack ? (
        <div className="auth-links">
          <button type="button" className="link-button" onClick={onBack}>
            Back
          </button>
        </div>
      ) : null}
    </form>
  );
}

