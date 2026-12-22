import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import type { AuthSnapshot } from "@volt/web-foundation";

import { canManageBackups, canManageLibrary } from "./permissions";

export type Attention = { text: string; to?: string; action?: string };
export type ServerProblem = { code: string; key: string; title: string; message: string };

const CHECK_EVERY_MS = 60_000;

/** What the server has raised an alert about and is not fixed yet. Empty while it can't be asked. */
export function useServerProblems(auth: AuthSnapshot): ServerProblem[] {
  const [problems, setProblems] = useState<ServerProblem[]>([]);
  const accessToken = auth.access_token;
  useEffect(() => {
    const abort = new AbortController();
    const check = async () => {
      try {
        const response = await fetch("/api/volt/server-problems", {
          credentials: "include",
          headers: accessToken ? { Authorization: `Bearer ${accessToken}` } : undefined,
          signal: abort.signal,
        });
        if (!response.ok) return;
        const answer = await response.json() as { problems: ServerProblem[] };
        if (!abort.signal.aborted) setProblems(answer.problems);
      } catch {
        // The dashboard already says when the server is out of reach.
      }
    };
    void check();
    const timer = window.setInterval(() => void check(), CHECK_EVERY_MS);
    return () => { abort.abort(); window.clearInterval(timer); };
  }, [accessToken]);
  return problems;
}

/** The problem in one line, with the page where it can be fixed. */
export function problemAttention(problem: ServerProblem, auth: AuthSnapshot): Attention {
  const text = `${problem.title}. ${problem.message}`;
  switch (problem.code) {
    case "library_unavailable":
      return canManageLibrary(auth) ? { text, to: "/admin/library", action: t("Open library") } : { text };
    case "backup_failed":
      return canManageBackups(auth) ? { text, to: "/admin/backups", action: t("Open backups") } : { text };
    case "job_failed":
      return { text, to: "/admin/tasks", action: t("Open tasks") };
    default:
      return { text };
  }
}
