import { t } from "@volt/web-foundation";
import type { ReactNode } from "react";
import { useQuery } from "urql";

import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState } from "../ui";

/** Shows its content to the server owner, and says why to everybody else. */
export function OwnerOnly({ reason, children }: { reason: string; children: ReactNode }) {
  const [owner] = useQuery<{ viewer: { isOwner: boolean } | null }>({ query: "query OwnerOnly { viewer { isOwner } }" });
  useHandleGraphqlError(owner.error);
  if (owner.data?.viewer?.isOwner) return <>{children}</>;
  if (owner.data) return <EmptyCatalogState title={t("Only the server owner can change this")} body={reason} />;
  if (owner.error) return <EmptyCatalogState title={t("This page couldn’t be loaded")} body={t("Check the connection to the server and reload this page.")} />;
  return <AdminSkeleton />;
}
