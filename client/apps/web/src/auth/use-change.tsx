import { useState } from "react";

import { errorMessage } from "./session";

/** One change at a time, with its outcome next to the form it belongs to. */
export function useChange() {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ tone: "status" | "alert"; text: string } | null>(null);
  const run = async (done: string, body: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setMessage(null);
    try {
      await body();
      if (done) setMessage({ tone: "status", text: done });
    } catch (caught) {
      setMessage({ tone: "alert", text: errorMessage(caught) });
    } finally {
      setBusy(false);
    }
  };
  const fail = (text: string) => setMessage({ tone: "alert", text });
  const clear = () => setMessage(null);
  return { busy, run, fail, clear, notice: message && <p role={message.tone} className={message.tone === "alert" ? "error-card" : "settings-saved"}>{message.text}</p> };
}
