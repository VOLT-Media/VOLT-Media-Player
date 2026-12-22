import { accountRequest } from "../auth/account-request";
import type { VoltRuntimeLike } from "../runtime/module";

export type RequestKind = "movie" | "series";
export type RequestState = "waiting" | "approved" | "declined" | "arrived";

export type MyRequest = {
  id: string; kind: RequestKind; title: string; year: number | null; posterUrl: string | null;
  state: RequestState; reason: string | null; askedAtMs: number;
  /** Set once this person can watch it. */
  itemRef: string | null;
};

export type MyRequests = {
  /** The owner can turn requests off. */
  accepting: boolean;
  /** False until the server has a source to look titles up in. */
  canSearch: boolean;
  requests: MyRequest[];
};

export type RequestableTitle = {
  kind: RequestKind; reference: string; title: string; year: number | null; overview: string | null; posterUrl: string | null;
  /** Set when this person can watch it already. */
  itemRef: string | null;
  /** Set when this person asked for it before. */
  state: RequestState | null;
};

const token = (runtime: VoltRuntimeLike) => runtime.authSnapshot?.()?.access_token;

export const loadMyRequests = async (runtime: VoltRuntimeLike) =>
  (await accountRequest<{ myTitleRequests: MyRequests }>("query MyTitleRequests { myTitleRequests }", {}, token(runtime))).myTitleRequests;

export const searchRequestable = async (runtime: VoltRuntimeLike, query: string) =>
  (await accountRequest<{ searchRequestableTitles: RequestableTitle[] }>(
    "query SearchRequestableTitles($query: String!) { searchRequestableTitles(query: $query) }", { query }, token(runtime))).searchRequestableTitles;

export const askFor = async (runtime: VoltRuntimeLike, title: RequestableTitle) =>
  (await accountRequest<{ requestTitle: RequestState }>(
    "mutation RequestTitle($kind: TitleRequestKind!, $reference: String!) { requestTitle(kind: $kind, reference: $reference) }",
    { kind: title.kind.toUpperCase(), reference: title.reference }, token(runtime))).requestTitle;

export const withdraw = (runtime: VoltRuntimeLike, id: string) =>
  accountRequest("mutation WithdrawTitleRequest($id: String!) { withdrawTitleRequest(id: $id) }", { id }, token(runtime));
