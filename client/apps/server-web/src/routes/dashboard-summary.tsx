import { Link, Navigate, useLocation } from "react-router-dom";
import { useQuery } from "urql";
import { ADMIN_SETUP_ROUTE, type AuthSnapshot } from "@volt/web-foundation";

import { useAdminMutation } from "../admin-mutation";
import { useReexecuteOnInvalidation } from "../invalidation";
import { canManageLibrary, canManageUsers, isAdmin } from "../permissions";
import type { Attention } from "../server-problems";
import type { LibraryAccess } from "./library-access-fields";
import { SETUP_STEPS, UPDATE_SETUP_GUIDE, useSetupGuide } from "./setup-guide";

type People = {
  users: Array<{ id: string; displayName: string; role: string; disabled: boolean; libraryAccess: LibraryAccess }>;
  clients: Array<{ id: string; state: string }>;
};
type Libraries = { libraryRootPipelineSummaries: Array<{
  root: { id: string }; ingestCounts: { total: number; unavailable: number }; metadataCounts: { failed: number }; probeCounts: { failed: number };
}> };

const count = (value: number, one: string, many: string) => `${value} ${value === 1 ? one : many}`;

/** First steps on a new server, then whatever needs a look, then shortcuts. */
export function DashboardSummary({ auth, problems = [] }: { auth: AuthSnapshot; problems?: Attention[] }) {
  const people = canManageUsers(auth);
  const media = canManageLibrary(auth);
  const [peopleResult, refreshPeople] = useQuery<People>({
    query: `query DashboardPeople { users { id displayName role disabled libraryAccess { allLibraries libraryIds } } clients { id state } }`,
    pause: !people, requestPolicy: "cache-and-network",
  });
  const [libraryResult, refreshLibraries] = useQuery<Libraries>({
    query: `query DashboardLibraries { libraryRootPipelineSummaries { root { id } ingestCounts { total unavailable } metadataCounts { failed } probeCounts { failed } } }`,
    pause: !media, requestPolicy: "cache-and-network",
  });
  useReexecuteOnInvalidation(["identity"], refreshPeople, !people);
  useReexecuteOnInvalidation(["library"], refreshLibraries, !media);

  const [guideResult, refreshGuide] = useSetupGuide(!isAdmin(auth));
  const guideChange = useAdminMutation();
  const fromSetup = (useLocation().state as { fromSetup?: boolean } | null)?.fromSetup === true;

  const libraries = libraryResult.data?.libraryRootPipelineSummaries;
  const users = peopleResult.data?.users;
  const waiting = peopleResult.data?.clients.filter(client => client.state === "PENDING").length ?? 0;
  const blind = users?.filter(user => user.role !== "ADMIN" && !user.disabled && !user.libraryAccess.allLibraries && !user.libraryAccess.libraryIds.length) ?? [];
  const unreadable = libraries?.reduce((sum, item) => sum + item.probeCounts.failed, 0) ?? 0;
  const unmatched = libraries?.reduce((sum, item) => sum + item.metadataCounts.failed, 0) ?? 0;
  const missing = libraries?.reduce((sum, item) => sum + item.ingestCounts.unavailable, 0) ?? 0;

  const attention: Attention[] = [
    ...problems,
    ...(waiting ? [{ text: `${count(waiting, "device is", "devices are")} waiting to be let in.`, to: "/admin/clients", action: "Review" }] : []),
    ...(blind.length ? [{ text: blind.length === 1 ? `${blind[0]!.displayName} can’t see any libraries.` : `${blind.length} people can’t see any libraries.`, to: "/admin/users", action: "Choose libraries" }] : []),
    ...(unreadable ? [{ text: `${count(unreadable, "file", "files")} couldn’t be read.`, to: "/admin/library", action: "Review" }] : []),
    ...(unmatched ? [{ text: `${count(unmatched, "title", "titles")} couldn’t be matched.`, to: "/admin/library", action: "Review" }] : []),
    ...(missing ? [{ text: `${count(missing, "file has", "files have")} gone missing.`, to: "/admin/library", action: "Review" }] : []),
  ];
  const steps = libraries && users ? [
    { done: libraries.length > 0, label: "Add a library", help: "Tell VOLT where your films, shows or music are.", to: "/admin/library?add=1" },
    { done: users.length > 1, label: "Add the people you share with", help: "Everyone gets their own history and list.", to: "/admin/users?add=1" },
  ] : [];
  const settingUp = steps.length > 0 && !steps[0]!.done;
  const guide = guideResult.data?.setupGuide;
  // A server that already had libraries before the guide existed doesn't need it.
  const guideOpen = !!guide && !guide.finished && (guide.started || settingUp);
  if (guide && !guide.started && settingUp && !fromSetup) return <Navigate to={ADMIN_SETUP_ROUTE} replace />;

  return <>
    {guideOpen && <section className="setup-steps" aria-labelledby="setup-title"><h2 id="setup-title">Finish setting up your server</h2>
      <div className="setup-resume"><span>You’ve been through {guide.visited.length} of {SETUP_STEPS.length} steps.</span>
        <span className="row-actions"><button type="button" className="text-button" disabled={guideChange.busy} onClick={async () => {
          if (await guideChange.run(UPDATE_SETUP_GUIDE, { finished: true }, [])) refreshGuide({ requestPolicy: "network-only" });
        }}>Don’t show this again</button><Link className="primary-button" to={ADMIN_SETUP_ROUTE}>Continue setup</Link></span></div>
      {guideChange.error && <p className="error-card" role="alert">{guideChange.error}</p>}</section>}
    {settingUp && !guideOpen && <section className="setup-steps" aria-labelledby="setup-title"><h2 id="setup-title">Get your server ready</h2>
      <ol>{steps.map(step => <li key={step.label} data-done={step.done}><span><strong>{step.label}</strong><small>{step.done ? "Done" : step.help}</small></span>
        {!step.done && <Link className="primary-button" to={step.to}>{step.label}</Link>}</li>)}</ol></section>}
    {attention.length > 0 && <section className="attention-list" aria-labelledby="attention-title"><h2 id="attention-title">Needs a look</h2>
      <ul>{attention.map(item => <li key={item.text}><span>{item.text}</span>{item.to && <Link to={item.to}>{item.action}</Link>}</li>)}</ul></section>}
    {!settingUp && (media || people) && <nav className="quick-actions" aria-label="Shortcuts">
      {media && <Link to="/admin/library?add=1">+ Add library</Link>}
      {people && <Link to="/admin/users?add=1">+ Add person</Link>}
      {people && <Link to="/admin/clients">Approve a device</Link>}
      <Link to="/admin/statistics">See what’s being watched</Link>
    </nav>}
  </>;
}
