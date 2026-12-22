import { t } from "@volt/web-foundation";
import { useEffect, useRef, type ReactNode } from "react";

/**
 * A modal window for the server pages. Escape and the close button call
 * `onClose` unless `busy`, and focus returns to where it was afterwards.
 */
export function AdminDialog({ title, description, busy = false, wide = false, onClose, children }: {
  title: string; description?: ReactNode; busy?: boolean; wide?: boolean; onClose: () => void; children: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useRef(`dialog-${Math.random().toString(36).slice(2)}`).current;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    dialog.current?.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => { previous?.focus(); };
  }, []);
  return <dialog ref={dialog} className={wide ? "library-dialog admin-dialog--wide" : "library-dialog"} aria-labelledby={titleId}
    onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}>
    <div className="dialog-heading"><h2 id={titleId}>{title}</h2>
      <button className="icon-button" type="button" aria-label={t("Close")} disabled={busy} onClick={onClose}>×</button></div>
    {description && <p className="muted-copy">{description}</p>}
    {children}
  </dialog>;
}

/** Asks once more before doing something that is hard to undo. */
export function ConfirmDialog({ title, body, confirmLabel, busyLabel, busy, error, onConfirm, onClose }: {
  title: string; body: ReactNode; confirmLabel: string; busyLabel: string; busy: boolean; error?: string | null;
  onConfirm: () => void; onClose: () => void;
}) {
  return <AdminDialog title={title} busy={busy} onClose={onClose}>
    <div className="dialog-body">{body}</div>
    {error && <div className="error-card" role="alert">{error}</div>}
    <div className="dialog-actions">
      <button type="button" className="secondary-button" data-autofocus disabled={busy} onClick={onClose}>{t("Cancel")}</button>
      <button type="button" className="secondary-button secondary-button--danger" disabled={busy} onClick={onConfirm}>{busy ? busyLabel : confirmLabel}</button>
    </div>
  </AdminDialog>;
}
