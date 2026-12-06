import {
  useCallback,
  createContext,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { dataDomainsForTopic, type DataDomain } from "@volt/web-foundation";
import type { OperationContext } from "urql";

import { subscribeToGraphql } from "./graphql";
import { useSession } from "./session";

type DomainVersions = Record<DataDomain, number>;

const DEFAULT_DOMAIN_VERSIONS: DomainVersions = {
  identity: 0,
  sessions: 0,
  devices: 0,
  audit: 0,
  library: 0,
  playback: 0,
  personalization: 0,
  collections: 0,
  playlists: 0,
  artifacts: 0,
  artwork: 0,
  jobs: 0,
  operations: 0,
  search: 0,
};

type InvalidationContextValue = {
  versions: DomainVersions;
  invalidate: (domains: DataDomain[]) => void;
};

const InvalidationContext = createContext<InvalidationContextValue | null>(null);

export function InvalidationProvider({ children }: { children: ReactNode }) {
  const { auth, endpoint } = useSession();
  const [versions, setVersions] = useState<DomainVersions>(DEFAULT_DOMAIN_VERSIONS);

  const invalidate = useCallback((domains: DataDomain[]) => {
    if (domains.length === 0) {
      return;
    }
    setVersions((current) => {
      const next = { ...current };
      for (const domain of domains) {
        next[domain] += 1;
      }
      return next;
    });
  }, []);

  const onAdminEvent = useCallback((payload: { events?: { topic: string } }) => {
    const topic = payload.events?.topic;
    if (topic) {
      invalidate(dataDomainsForTopic(topic));
    }
  }, [invalidate]);

  useEffect(() => {
    if (!auth.access_token) {
      return;
    }
    return subscribeToGraphql<{ events?: { topic: string } }>(
      endpoint,
      auth.access_token,
      {
        query: `
          subscription BrowserAdminEvents {
            events {
              topic
            }
          }
        `,
      },
      {
        next: onAdminEvent,
        error: (error) => {
          console.error("Volt admin events subscription failed", error);
        },
      },
    );
  }, [auth.access_token, endpoint, onAdminEvent]);

  const value = useMemo(
    () => ({
      versions,
      invalidate,
    }),
    [versions, invalidate],
  );

  return <InvalidationContext.Provider value={value}>{children}</InvalidationContext.Provider>;
}

export function useInvalidation() {
  const value = useContext(InvalidationContext);
  if (!value) {
    throw new Error("useInvalidation must be used within an InvalidationProvider");
  }
  return value;
}

export function useDomainVersion(domain: DataDomain): number {
  return useInvalidation().versions[domain];
}

export function useReexecuteOnInvalidation(
  domains: DataDomain[],
  reexecute: (context?: Partial<OperationContext> | undefined) => void,
  pause = false,
): void {
  const { versions } = useInvalidation();
  const initialRender = useRef(true);
  const revision = domains.map((domain) => versions[domain]).join(":");

  useEffect(() => {
    if (pause) {
      return;
    }
    if (initialRender.current) {
      initialRender.current = false;
      return;
    }
    reexecute({ requestPolicy: "network-only" });
  }, [pause, reexecute, revision]);
}

export function useJobEvents(jobIds: string[], enabled = true): void {
  const { auth, endpoint } = useSession();
  const { invalidate } = useInvalidation();
  const activeJobIds = useMemo(
    () =>
      Array.from(
        new Set(jobIds.map((jobId) => jobId.trim()).filter((jobId) => jobId.length > 0)),
      ),
    [jobIds],
  );

  const onJobEvent = useCallback(
    (payload: { jobEvents?: { job?: { id?: string } | null } | null }) => {
      const jobId = payload.jobEvents?.job?.id;
      if (!jobId || !activeJobIds.includes(jobId)) {
        return;
      }
      invalidate(
        jobId.startsWith("artifacts.")
          ? ["jobs", "artifacts", "library"]
          : ["jobs", "library"],
      );
    },
    [activeJobIds, invalidate],
  );

  useEffect(() => {
    const accessToken = auth.access_token;
    if (!enabled || !accessToken || activeJobIds.length === 0) {
      return;
    }
    return subscribeToGraphql<{ jobEvents?: { job?: { id?: string } | null } | null }>(
      endpoint,
      accessToken,
      {
        query: `
          subscription LibraryJobEvents {
            jobEvents {
              job {
                id
              }
            }
          }
        `,
      },
      {
        next: onJobEvent,
        error: (error) => {
          console.error("Volt job event subscription failed", error);
        },
      },
    );
  }, [activeJobIds, auth.access_token, enabled, endpoint, onJobEvent]);
}
