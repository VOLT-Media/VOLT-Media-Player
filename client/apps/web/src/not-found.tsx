import { PLAYER_HOME_ROUTE, t } from "@volt/web-foundation";
import { Link } from "react-router-dom";
import { usePageTitle } from "./page-title";

/** Shown for every address that leads nowhere. `body` says more when the page knows more. */
export function PageNotFound({ body }: { body?: string }) {
  usePageTitle(t("Page not found"));
  return <section className="empty-note page-not-found">
    <h1>{t("Page not found")}</h1>
    <p>{body ?? t("There is nothing at this address.")}</p>
    <Link className="primary-button" to={PLAYER_HOME_ROUTE}>{t("Go home")}</Link>
  </section>;
}
