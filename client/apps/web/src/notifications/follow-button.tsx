import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { BrowseIcon } from "../browse";
import type { VoltRuntimeLike } from "../runtime/module";
import { followSeries, loadSeriesAlerts } from "./api";

/** Turns alerts for one show's new episodes on or off. Hidden until the server has said which it is. */
export function FollowButton({ runtime, titleRef, title }: { runtime: VoltRuntimeLike; titleRef: string; title: string }) {
  const seriesId = titleRef.startsWith("series:") ? titleRef.slice("series:".length) : null;
  const [following, setFollowing] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let active = true;
    setFollowing(null); setFailed(false);
    const token = runtime.authSnapshot?.()?.access_token;
    if (seriesId && token) loadSeriesAlerts(token, seriesId)
      .then(alerts => { if (active && typeof alerts?.following === "boolean") setFollowing(alerts.following); })
      .catch(() => undefined);
    return () => { active = false; };
  }, [runtime, seriesId]);
  if (!seriesId || following === null) return null;
  async function toggle() {
    if (saving) return;
    const next = !following;
    setFollowing(next); setSaving(true); setFailed(false);
    try { await followSeries(runtime.authSnapshot().access_token ?? "", seriesId!, next); }
    catch { setFollowing(!next); setFailed(true); }
    finally { setSaving(false); }
  }
  return <>
    <button type="button" className="secondary-button follow-button" aria-pressed={following} aria-busy={saving}
      aria-label={t("New episode alerts for {title}", { title })} title={following ? t("You’ll be told about new episodes") : t("Tell me about new episodes")} onClick={() => void toggle()}>
      <BrowseIcon name="bell" />{following ? t("Alerts on") : t("Alerts off")}
    </button>
    {failed ? <span className="title-action-error" role="alert">{t("Couldn’t save alerts for {title}. Try again.", { title })}</span> : null}
  </>;
}
