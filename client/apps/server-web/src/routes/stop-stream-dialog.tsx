import { useState } from "react";
import { useAdminMutation } from "../admin-mutation";
import { AdminDialog } from "../dialog";
import type { ViewingSession } from "./streaming-analytics";

const SUGGESTIONS = ["The server is about to restart.", "Please try again later.", "It’s time for bed."];

export function StopStreamDialog({ session, onStopped, onClose }: {
  session: Pick<ViewingSession, "id" | "userName" | "title" | "deviceName">; onStopped: () => void; onClose: () => void;
}) {
  const { run, busy, error } = useAdminMutation();
  const [message, setMessage] = useState("");
  return <AdminDialog title={`Stop ${session.userName}’s stream?`} busy={busy} onClose={onClose}
    description={`${session.title} on ${session.deviceName} stops playing. Their place is kept, and they can press play again after a minute.`}>
    <form className="stack" onSubmit={async event => {
      event.preventDefault();
      if (await run("mutation StopStream($id: String!, $message: String) { stopStream(playbackSessionId: $id, message: $message) }",
        { id: session.id, message: message.trim() || null }, ["playback", "operations", "audit"])) { onStopped(); onClose(); }
    }}>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>Message to show them (optional)<textarea data-autofocus rows={2} maxLength={200} value={message} onChange={event => setMessage(event.target.value)} /></label>
        <div className="suggestions" role="group" aria-label="Suggested messages">{SUGGESTIONS.map(text => <button type="button" key={text} onClick={() => setMessage(text)}>{text}</button>)}</div>
      </fieldset>
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions"><button type="button" className="secondary-button" disabled={busy} onClick={onClose}>Cancel</button>
        <button type="submit" className="secondary-button secondary-button--danger" disabled={busy}>{busy ? "Stopping…" : "Stop stream"}</button></div>
    </form>
  </AdminDialog>;
}
