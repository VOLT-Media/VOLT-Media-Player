import { useQuery } from "urql";

export const SETUP_STEPS = ["name", "libraries", "artwork", "remote-access", "people", "devices"] as const;
export type SetupStepId = typeof SETUP_STEPS[number];

export type SetupGuide = {
  started: boolean;
  finished: boolean;
  /** Steps someone moved past, done or skipped. */
  visited: string[];
  homeNetworkHost: string | null;
};

const FIELDS = "started finished visited homeNetworkHost";
export const SETUP_GUIDE_QUERY = `query SetupGuide { setupGuide { ${FIELDS} } }`;
export const UPDATE_SETUP_GUIDE = `mutation UpdateSetupGuide($visited: SetupStep, $finished: Boolean) {
  updateSetupGuide(visited: $visited, finished: $finished) { ${FIELDS} }
}`;

/** The server's name for a step: `remote-access` is `REMOTE_ACCESS`. */
export function serverStep(step: SetupStepId): string {
  return step.toUpperCase().replaceAll("-", "_");
}

export function wasVisited(guide: SetupGuide | undefined, step: SetupStepId): boolean {
  return guide?.visited.includes(serverStep(step)) ?? false;
}

export function useSetupGuide(pause = false) {
  return useQuery<{ setupGuide: SetupGuide }>({ query: SETUP_GUIDE_QUERY, pause, requestPolicy: "network-only" });
}
