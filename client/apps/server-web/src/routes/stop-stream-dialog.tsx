import { msg, t } from "@volt/web-foundation";
import { useState } from "react";
import { useAdminMutation } from "../admin-mutation";
import { AdminDialog } from "../dialog";
import type { ViewingSession } from "./streaming-analytics";

const SUGGESTIONS = [msg("The server is about to restart."), msg("Please try again later."), msg("It’s time for bed.")];

export function StopStreamDialog({ session, onStopped, onClose }: {
  session: Pick<ViewingSession, "id" | "userName" | "title" | "deviceName">; onStopped: () => void; onClose: () => void;
}) {
  const { run, busy, error } = useAdminMutation();
  const [message, setMessage] = useState("");
  return <AdminDialog title={t("Stop {userName}’s stream?", { userName: session.userName })} busy={busy} onClose={onClose}
    description={t("{title} on {device} stops playing. Their place is kept, and they can press play again after a minute.", { title: session.title, device: session.deviceName })}>
    <form className="stack" onSubmit={async event => {
      event.preventDefault();
      if (await run("mutation StopStream($id: String!, $message: String) { stopStream(playbackSessionId: $id, message: $message) }",
        { id: session.id, message: message.trim() || null }, ["playback", "operations", "audit"])) { onStopped(); onClose(); }
    }}>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>{t("Message to show them (optional)")}<textarea data-autofocus rows={2} maxLength={200} value={message} onChange={event => setMessage(event.target.value)} /></label>
        <div className="suggestions" role="group" aria-label={t("Suggested messages")}>{SUGGESTIONS.map(text => <button type="button" key={text} onClick={() => setMessage(t(text))}>{t(text)}</button>)}</div>
      </fieldset>
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions"><button type="button" className="secondary-button" disabled={busy} onClick={onClose}>{t("Cancel")}</button>
        <button type="submit" className="secondary-button secondary-button--danger" disabled={busy}>{busy ? t("Stopping…") : t("Stop stream")}</button></div>
    </form>
  </AdminDialog>;
}
