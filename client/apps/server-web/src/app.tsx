import { useEffect, useState, type ReactNode } from "react";
import { useQuery } from "urql";
import {TvGuidePage} from "./routes/tv-guide-page";
import { BrowserRouter, Navigate, Route, Routes, useLocation, useSearchParams } from "react-router-dom";

import {
  firstAllowedAdminRoute,
  ADMIN_AUDIT_ROUTE,
  ADMIN_HARDWARE_ACCELERATION_ROUTE,
  ADMIN_LIBRARY_ROUTE,
  ADMIN_OPERATIONS_ROUTE,
  ADMIN_SETUP_ROUTE,
  ADMIN_SIGN_IN_ROUTE,
  ADMIN_USERS_ROUTE,
  type AuthSnapshot,
  type ConnectionSnapshot, t,
} from "@volt/web-foundation";

import { useLanguage, useSavedLanguage } from "@volt/web-ui";
import { ClientAuthorizationProvider } from "./client-authorization";
import { AdminNavigation } from "./navigation";
import { InvalidationProvider, useReexecuteOnInvalidation } from "./invalidation";
import {
  canManageBackups,
  canManageLibrary,
  isAdmin,
  canManageUsers,
  canManageOperations,
  canReadOperations,
} from "./permissions";
import { AuditPage } from "./routes/audit-page";
import { ADMIN_BACKUPS_ROUTE, BackupsPage } from "./routes/backups";
import { ADMIN_CLIENTS_ROUTE, ClientsPage } from "./routes/clients-page";
import { HardwareAccelerationPage } from "./routes/hardware-acceleration-page";
import { LibraryPage } from "./routes/library-page";
import { ADMIN_REMOTE_ACCESS_ROUTE, RemoteAccessPage } from "./routes/remote-access-page";
import { StreamingAnalytics } from "./routes/streaming-analytics";
import { OperationsPage } from "./routes/operations-page";
import { SignInPage } from "./routes/sign-in-page";
import { ADMIN_TITLES_ROUTE, TitlesPage } from "./routes/titles-page";
import { MyAccountPage, UserHistoryPage, UsersPage } from "./routes/users-page";
import { usePluginPages } from "./plugins";
import { ADMIN_PLUGIN_ROUTE, ADMIN_PLUGINS_ROUTE, AdminPluginPage, PluginsPage } from "./routes/plugins-page";
import { SettingsPage } from "./routes/settings-page";
import { SetupPage } from "./routes/setup-page";
import { ADMIN_SINGLE_SIGN_ON_ROUTE, SingleSignOnPage } from "./routes/single-sign-on-page";
import { ADMIN_TRAKT_ROUTE, TraktPage } from "./routes/trakt-page";
import { ADMIN_WEBHOOKS_ROUTE, WebhooksPage } from "./routes/webhooks-page";
import { StatisticsPage } from "./routes/statistics-page";
import { TasksPage } from "./routes/tasks-page";
import { ScanStatusPopup } from "./scan-status-popup";
import { SessionProvider, useSession } from "./session";
import { ADMIN_ABOUT_ROUTE, AboutPage, useUpdateStatus } from "./updates";
import { AdminSkeleton, FullPageMessage, PageSection } from "./ui";

/** Links ending in ?add=1 open a page with its "add" window showing, once. */
function AddFromLink({ children }: { children: (startAdding: boolean) => ReactNode }) {
  const [params, setParams] = useSearchParams();
  const [startAdding] = useState(params.get("add") === "1");
  useEffect(() => {
    if (startAdding) setParams({}, { replace: true });
  }, []);
  return children(startAdding);
}

export function App() {
  useLanguage();
  return (
    <ClientAuthorizationProvider>
      <SessionProvider>
        <InvalidationProvider>
          <BrowserRouter>
            <AppRouter />
          </BrowserRouter>
        </InvalidationProvider>
      </SessionProvider>
    </ClientAuthorizationProvider>
  );
}

function AppRouter() {
  const session = useSession();
  useSavedLanguage(session.auth.viewer?.profile.id, session.auth.access_token);

  if (!session.ready) {
    return (
      <main className="admin-session-loading"><AdminSkeleton label={t("Connecting to your server…")} /></main>
    );
  }

  return (
    <Routes>
      <Route path={ADMIN_SIGN_IN_ROUTE} element={<SignInPage />} />
      <Route path="/*" element={<ProtectedShell auth={session.auth} connection={session.connection} />} />
    </Routes>
  );
}

function ProtectedShell({
  auth,
  connection,
}: {
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
}) {
  const location = useLocation();

  if (!auth.is_authenticated) {
    return <Navigate to={ADMIN_SIGN_IN_ROUTE} replace state={{ from: location.pathname }} />;
  }

  const defaultRoute = firstAllowedAdminRoute(auth);
  if (!defaultRoute) {
    return <main className="admin-access-message"><FullPageMessage title={t("Server settings")} body={t("An administrator account is needed to manage this server.")} /><a className="secondary-button" href="/player/">{t("Back to VOLT")}</a></main>;
  }

  if (location.pathname.replace(/\/$/, "") === ADMIN_SETUP_ROUTE && isAdmin(auth)) return <SetupPage auth={auth} />;

  return (
    <div className="app-shell">
      <a className="skip-link" href="#server-content">{t("Skip to content")}</a>
      <Sidebar auth={auth} connection={connection} />
      {isAdmin(auth) ? <ScanStatusPopup /> : null}
      <main className="main-column" id="server-content" tabIndex={-1}>
        <div className="page-wrap">
          <Routes>
            <Route path="/" element={<Navigate to={defaultRoute} replace />} />
            <Route path="*" element={<Navigate to={defaultRoute} replace />} />
            <Route path="/admin/tv-guide" element={<TvGuidePage auth={auth} />} />
            <Route path="/admin/kodi" element={isAdmin(auth) ? <TvGuidePage auth={auth} addonsOnly /> : <Navigate to={defaultRoute} replace />} />
            <Route path="/admin/statistics" element={canReadOperations(auth) ? <StatisticsPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path="/admin/tasks" element={canReadOperations(auth) ? <TasksPage auth={auth} /> : <Navigate to={defaultRoute} replace />} />
            <Route path="/admin/settings" element={isAdmin(auth) ? <SettingsPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path="/admin/watching" element={canReadOperations(auth) ? <PageSection title={t("Watching now")} description={t("Everything playing on this server right now.")}><StreamingAnalytics watchingOnly canStop={canManageOperations(auth)} /></PageSection> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_REMOTE_ACCESS_ROUTE} element={isAdmin(auth) ? <RemoteAccessPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_WEBHOOKS_ROUTE} element={isAdmin(auth) ? <WebhooksPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_SINGLE_SIGN_ON_ROUTE} element={isAdmin(auth) ? <SingleSignOnPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_PLUGINS_ROUTE} element={isAdmin(auth) ? <PluginsPage auth={auth} /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_PLUGIN_ROUTE} element={isAdmin(auth) ? <AdminPluginPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_TRAKT_ROUTE} element={isAdmin(auth) ? <TraktPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_BACKUPS_ROUTE} element={canManageBackups(auth) ? <BackupsPage /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_TITLES_ROUTE} element={canManageLibrary(auth) ? <TitlesPage auth={auth} /> : <Navigate to={defaultRoute} replace />} />
            <Route path={ADMIN_ABOUT_ROUTE} element={canReadOperations(auth) ? <AboutPage canManage={isAdmin(auth)} /> : <Navigate to={defaultRoute} replace />} />
            <Route path="/admin/account" element={<MyAccountPage auth={auth} />} />
            <Route path="/admin/users/history" element={canManageUsers(auth) ? <UserHistoryPage /> : <Navigate to={defaultRoute} replace />} />
            <Route
              path={ADMIN_OPERATIONS_ROUTE}
              element={
                canReadOperations(auth) ? (
                  <OperationsPage auth={auth} />
                ) : (
                  <Navigate to={defaultRoute} replace />
                )
              }
            />
            <Route
              path={ADMIN_HARDWARE_ACCELERATION_ROUTE}
              element={
                canReadOperations(auth) ? (
                  <HardwareAccelerationPage auth={auth} />
                ) : (
                  <Navigate to={defaultRoute} replace />
                )
              }
            />
            <Route
              path={ADMIN_AUDIT_ROUTE}
              element={
                canReadOperations(auth) ? <AuditPage auth={auth} /> : <Navigate to={defaultRoute} replace />
              }
            />
            <Route
              path={ADMIN_LIBRARY_ROUTE}
              element={
                canManageLibrary(auth) ? (
                  <AddFromLink>{startAdding => <LibraryPage auth={auth} startAdding={startAdding} />}</AddFromLink>
                ) : (
                  <Navigate to={defaultRoute} replace />
                )
              }
            />
            <Route
              path={ADMIN_USERS_ROUTE}
              element={
                canManageUsers(auth) ? (
                  <AddFromLink>{startAdding => <UsersPage auth={auth} startAdding={startAdding} />}</AddFromLink>
                ) : (
                  <Navigate to={defaultRoute} replace />
                )
              }
            />
            <Route
              path={ADMIN_CLIENTS_ROUTE}
              element={
                canManageUsers(auth) ? (
                  <ClientsPage auth={auth} />
                ) : (
                  <Navigate to={defaultRoute} replace />
                )
              }
            />
          </Routes>
        </div>
      </main>
    </div>
  );
}

function Sidebar({ auth, connection }: { auth: AuthSnapshot; connection: ConnectionSnapshot }) {
  const { signOutBrowser } = useSession();
  const [identity, refreshIdentity] = useQuery<{serverIdentity:{name:string; version:string}}>({query:"query AdminServerIdentity { serverIdentity { name version } }"});
  useReexecuteOnInvalidation(["operations"], refreshIdentity);
  const [signOutError, setSignOutError] = useState<string | null>(null);
  const [updates] = useUpdateStatus(!canReadOperations(auth));
  const pluginPages = usePluginPages(isAdmin(auth));
  return <AdminNavigation auth={auth} pluginPages={pluginPages} updateAvailable={Boolean(updates.data?.serverUpdateStatus?.available)} server={identity.data?.serverIdentity} connection={connection} signOutError={signOutError}
    onSignOut={() => {
      setSignOutError(null);
      void signOutBrowser(auth.session?.id ?? null).then((signedOut) => {
        if (!signedOut) setSignOutError(t("Couldn't reach the server to sign out. Check the connection and try again."));
      });
    }} />;
}
