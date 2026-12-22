import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { t } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "../runtime/module";
import { loadMyRequests } from "./api";
import { requestSearchRoute } from "./page";
import "./requests.css";

/** The way from a search in the library to asking for something that isn't in it. */
export function AskForTitle({ runtime, query }: { runtime: VoltRuntimeLike; query: string }) {
  const [available, setAvailable] = useState(false);
  useEffect(() => {
    let active = true;
    loadMyRequests(runtime).then(mine => { if (active) setAvailable(mine.accepting && mine.canSearch); }).catch(() => undefined);
    return () => { active = false; };
  }, [runtime]);
  if (!available || query.length < 2) return null;
  return <p className="ask-for-title">{t("Not what you were looking for?")} <Link className="secondary-button" to={requestSearchRoute(query)}>{t("Ask for something new")}</Link></p>;
}
