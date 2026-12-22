import { msg, plural, t } from "@volt/web-foundation";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useQuery } from "urql";

import { useAdminMutation } from "../admin-mutation";
import { AdminDialog, ConfirmDialog } from "../dialog";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, PageSection, StatusChip, formatTimestamp } from "../ui";
import { OwnerOnly } from "./owner-only";
import "./connections.css";

export const ADMIN_WEBHOOKS_ROUTE = "/admin/webhooks";

type Format = "json" | "discord" | "slack";
type Delivery = {
  id: string; eventType: string; summary: string; state: "pending" | "delivered" | "failed"; attempts: number;
  nextAttemptAtMs: number; responseStatus: number | null; error: string | null; createdAtMs: number; finishedAtMs: number | null;
};
export type Webhook = {
  id: string; name: string; url: string; format: Format; events: string[]; allowHomeNetwork: boolean; enabled: boolean;
  createdAtMs: number; lastDelivery: Delivery | null; waiting: number;
};
type Secret = { id: string; secret: string };

const LIST = "query Webhooks { webhooks }";
const DELIVERIES = "query WebhookDeliveries($id: String!) { webhookDeliveries(id: $id) }";
const CREATE = "mutation CreateWebhook($input: WebhookInput!) { createWebhook(input: $input) }";
const UPDATE = "mutation UpdateWebhook($id: String!, $input: WebhookInput!) { updateWebhook(id: $id, input: $input) }";
const DELETE = "mutation DeleteWebhook($id: String!) { deleteWebhook(id: $id) }";
const REPLACE_SECRET = "mutation ReplaceWebhookSecret($id: String!) { replaceWebhookSecret(id: $id) }";
const TEST = "mutation TestWebhook($id: String!) { testWebhook(id: $id) }";
const RESEND = "mutation ResendWebhookDelivery($id: String!) { resendWebhookDelivery(deliveryId: $id) }";

const EVENTS: Array<{ group: string; events: Array<{ type: string; label: string }> }> = [
  { group: msg("Watching"), events: [
    { type: "playback.started", label: msg("Somebody starts watching") },
    { type: "playback.paused", label: msg("Somebody pauses") },
    { type: "playback.resumed", label: msg("Somebody continues") },
    { type: "playback.stopped", label: msg("Somebody stops or finishes") },
  ] },
  { group: msg("Library"), events: [
    { type: "library.titles_added", label: msg("New films or episodes") },
    { type: "recording.completed", label: msg("A recording is ready") },
    { type: "recording.failed", label: msg("A recording fails") },
  ] },
  { group: msg("Server"), events: [
    { type: "server.problem", label: msg("A problem needs attention") },
    { type: "server.problem_cleared", label: msg("A problem is over") },
    { type: "user.created", label: msg("A person is added") },
    { type: "user.sign_in_failed", label: msg("A sign-in fails") },
  ] },
];
const EVENT_LABELS = new Map(EVENTS.flatMap(({ events }) => events.map(({ type, label }) => [type, label] as const)));

const FORMATS: Array<{ format: Format; title: string; body: string; placeholder: string }> = [
  { format: "json", title: msg("Another app"), body: msg("Signed JSON for Home Assistant, n8n, Node-RED or your own script."), placeholder: "https://example.com/hook" },
  { format: "discord", title: "Discord", body: msg("In Discord, open the channel’s settings, then Integrations and Webhooks, and copy the webhook URL."), placeholder: "https://discord.com/api/webhooks/…" },
  { format: "slack", title: "Slack", body: msg("Add an incoming webhook to a Slack app and copy its URL."), placeholder: "https://hooks.slack.com/services/…" },
];

function eventLabel(type: string): string {
  const label = EVENT_LABELS.get(type);
  return label ? t(label) : type;
}

function formatTitle(format: Format): string {
  const choice = FORMATS.find(candidate => candidate.format === format);
  return choice ? t(choice.title) : format;
}

const DELIVERY_STATES = {
  pending: { tone: "warn", label: msg("Waiting") },
  delivered: { tone: "good", label: msg("Delivered") },
  failed: { tone: "bad", label: msg("Failed") },
} as const;

function hostOf(url: string) {
  try { return new URL(url).host; } catch { return url; }
}

function stateOf(webhook: Webhook) {
  if (!webhook.enabled) return { tone: "neutral", label: t("Off") } as const;
  if (webhook.lastDelivery?.state === "failed") return { tone: "bad", label: t("Last message failed") } as const;
  if (webhook.lastDelivery) return { tone: "good", label: t("Working") } as const;
  return { tone: "neutral", label: t("Nothing sent yet") } as const;
}

export function WebhooksPage() {
  return <PageSection title={t("Webhooks")} description={t("VOLT sends a message to another app when something happens here, such as somebody starting a film.")}>
    <OwnerOnly reason={t("Webhooks tell another service what people here watch, so they aren’t shared with other administrators.")}><Webhooks /></OwnerOnly>
  </PageSection>;
}

type Open = { kind: "edit"; webhook: Webhook | null } | { kind: "history" | "delete"; webhook: Webhook } | { kind: "secret"; secret: string };

function Webhooks() {
  const [result, reload] = useQuery<{ webhooks: Webhook[] }>({ query: LIST, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const [open, setOpen] = useState<Open | null>(null);
  const [tested, setTested] = useState<{ id: string; delivery: Delivery } | null>(null);
  const change = useAdminMutation();
  const refresh = () => reload({ requestPolicy: "network-only" });
  useEffect(() => {
    const timer = window.setInterval(() => reload({ requestPolicy: "network-only" }), 15_000);
    return () => window.clearInterval(timer);
  }, [reload]);

  const webhooks = result.data?.webhooks;
  if (!webhooks) {
    return result.error ? <EmptyCatalogState title={t("Webhooks couldn’t be loaded")} body={t("Check the connection to the server and reload this page.")} /> : <AdminSkeleton label={t("Loading webhooks…")} />;
  }

  const show = (next: Open) => { change.setError(null); setOpen(next); };
  async function test(webhook: Webhook) {
    setTested(null);
    const sent = await change.run<{ testWebhook: Delivery }>(TEST, { id: webhook.id }, []);
    if (sent) setTested({ id: webhook.id, delivery: sent.testWebhook });
    refresh();
  }

  return <div className="connections">
    {webhooks.length === 0 && <EmptyCatalogState title={t("No webhooks yet")} body={t("Post to Discord when a new episode arrives, dim the lights when a film starts, or hear about a full disk.")} />}
    <div><button type="button" className="primary-button" onClick={() => show({ kind: "edit", webhook: null })}>{t("Add webhook")}</button></div>
    {change.error && !open && <div className="error-card" role="alert">{change.error}</div>}
    {webhooks.length > 0 && <ul className="connection-list" aria-label={t("Webhooks")}>{webhooks.map(webhook => {
      const state = stateOf(webhook);
      return <li key={webhook.id} aria-label={webhook.name}>
        <div className="connection-heading"><h2>{webhook.name}</h2><StatusChip tone={state.tone}>{state.label}</StatusChip></div>
        <p className="muted-copy">{t("{app} at {address}", { app: formatTitle(webhook.format), address: hostOf(webhook.url) })} · {webhook.events.length === 1 ? eventLabel(webhook.events[0]) : plural(webhook.events.length, "{count} event", "{count} events")}</p>
        {webhook.enabled && webhook.lastDelivery && <p className="muted-copy">{formatTimestamp(webhook.lastDelivery.finishedAtMs)}: {webhook.lastDelivery.summary}{webhook.lastDelivery.error && <><br />{webhook.lastDelivery.error}</>}</p>}
        {webhook.waiting > 0 && <p className="muted-copy">{plural(webhook.waiting, "{count} message is waiting to be sent.", "{count} messages are waiting to be sent.")}</p>}
        {tested?.id === webhook.id && <p role="status" className="connection-result">{tested.delivery.state === "delivered" ? t("The test message arrived.") : t("The test message didn’t arrive. {error}", { error: tested.delivery.error ?? "" })}</p>}
        <div className="connection-actions">
          <button type="button" className="secondary-button" disabled={change.busy} onClick={() => void test(webhook)}>{t("Send a test")}</button>
          <button type="button" className="secondary-button" onClick={() => show({ kind: "history", webhook })}>{t("History")}</button>
          <button type="button" className="secondary-button" onClick={() => show({ kind: "edit", webhook })}>{t("Edit")}</button>
          <button type="button" className="secondary-button secondary-button--danger" onClick={() => show({ kind: "delete", webhook })}>{t("Delete")}</button>
        </div>
      </li>;
    })}</ul>}

    {open?.kind === "edit" && <WebhookDialog webhook={open.webhook} onClose={() => setOpen(null)}
      onSaved={secret => { setOpen(secret ? { kind: "secret", secret } : null); setTested(null); refresh(); }} />}
    {open?.kind === "history" && <HistoryDialog webhook={open.webhook} onClose={() => { setOpen(null); refresh(); }} />}
    {open?.kind === "secret" && <SecretDialog secret={open.secret} onClose={() => setOpen(null)} />}
    {open?.kind === "delete" && <ConfirmDialog title={t("Delete {webhook}?", { webhook: open.webhook.name })} confirmLabel={t("Delete")} busyLabel={t("Deleting…")}
      body={<p>{t("VOLT stops sending to {hostOf}, and its history is removed.", { hostOf: hostOf(open.webhook.url) })}</p>}
      busy={change.busy} error={change.error} onClose={() => setOpen(null)}
      onConfirm={async () => { if (await change.run(DELETE, { id: open.webhook.id }, [])) { setOpen(null); refresh(); } }} />}
  </div>;
}

function WebhookDialog({ webhook, onClose, onSaved }: {
  webhook: Webhook | null; onClose: () => void; onSaved: (secret: string | null) => void;
}) {
  const change = useAdminMutation();
  const [name, setName] = useState(webhook?.name ?? "");
  const [url, setUrl] = useState(webhook?.url ?? "");
  const [format, setFormat] = useState<Format>(webhook?.format ?? "json");
  const [events, setEvents] = useState(() => new Set(webhook?.events ?? []));
  const [allowHomeNetwork, setAllowHomeNetwork] = useState(webhook?.allowHomeNetwork ?? false);
  const [enabled, setEnabled] = useState(webhook?.enabled ?? true);
  const [replacing, setReplacing] = useState(false);
  const chosen = FORMATS.find(choice => choice.format === format)!;

  function toggle(type: string, on: boolean) {
    setEvents(current => {
      const next = new Set(current);
      if (on) next.add(type); else next.delete(type);
      return next;
    });
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (events.size === 0) return change.setError(t("Choose at least one event."));
    // Chat services are never at home, so the choice doesn't apply to them.
    const input = { name, url, format: format.toUpperCase(), events: [...events], allowHomeNetwork: format === "json" && allowHomeNetwork, enabled };
    if (webhook) {
      if (await change.run(UPDATE, { id: webhook.id, input }, [])) onSaved(null);
      return;
    }
    const created = await change.run<{ createWebhook: Secret }>(CREATE, { input }, []);
    if (created) onSaved(format === "json" ? created.createWebhook.secret : null);
  }

  async function replaceSecret() {
    const replaced = await change.run<{ replaceWebhookSecret: Secret }>(REPLACE_SECRET, { id: webhook!.id }, []);
    if (replaced) onSaved(replaced.replaceWebhookSecret.secret);
  }

  return <AdminDialog wide title={webhook ? t("Edit webhook") : t("Add a webhook")} busy={change.busy} onClose={onClose}>
    <form onSubmit={submit}>
      <fieldset className="dialog-fields" disabled={change.busy}>
        <div className="connection-choices" role="radiogroup" aria-label={t("Send to")}>
          {FORMATS.map(choice => <label key={choice.format} data-selected={format === choice.format}>
            <input type="radio" name="webhook-format" checked={format === choice.format} onChange={() => setFormat(choice.format)} />{t(choice.title)}
          </label>)}
        </div>
        <p className="field-help">{t(chosen.body)}</p>
        <label>{t("Name")}<input required maxLength={80} value={name} onChange={event => setName(event.target.value)} placeholder={format === "json" ? t("Home automation") : t("{app} channel", { app: chosen.title })} /></label>
        <label>{t("Address")}<input required type="url" maxLength={2048} value={url} onChange={event => setUrl(event.target.value)} placeholder={chosen.placeholder} autoCapitalize="none" spellCheck={false} /></label>
        {format === "json" && <>
          <label className="connection-checkbox"><input type="checkbox" checked={allowHomeNetwork} onChange={event => setAllowHomeNetwork(event.target.checked)} aria-describedby="webhook-home-help" /><span>{t("This is a device at home")}</span></label>
          <p className="field-help" id="webhook-home-help">{t("Turn this on for an address on your own network, such as http://192.168.1.20:8123. VOLT doesn’t send to those otherwise.")}</p>
        </>}
        <div className="connection-events">
          {EVENTS.map(({ group, events: types }) => <fieldset key={group}><legend>{t(group)}</legend>
            {types.map(({ type, label }) => <label className="connection-checkbox" key={type}>
              <input type="checkbox" checked={events.has(type)} onChange={event => toggle(type, event.target.checked)} /><span>{t(label)}</span>
            </label>)}
          </fieldset>)}
        </div>
        {webhook && <label className="connection-checkbox"><input type="checkbox" checked={enabled} onChange={event => setEnabled(event.target.checked)} /><span>{t("Send messages")}</span></label>}
        {webhook?.format === "json" && format === "json" && (replacing
          ? <div className="connection-secret" role="group" aria-label={t("Replace the signing secret")}>
            <p>{t("The current secret stops working at once, and other changes here aren’t saved.")}</p>
            <button type="button" className="secondary-button secondary-button--danger" onClick={() => void replaceSecret()}>{t("Replace it")}</button>
            <button type="button" className="secondary-button" onClick={() => setReplacing(false)}>{t("Keep it")}</button>
          </div>
          : <div><button type="button" className="secondary-button" onClick={() => setReplacing(true)}>{t("Replace the signing secret…")}</button></div>)}
        {change.error && <div className="error-card" role="alert">{change.error}</div>}
        <div className="dialog-actions">
          <button type="button" className="secondary-button" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="primary-button">{change.busy ? t("Checking…") : webhook ? t("Save changes") : t("Add webhook")}</button>
        </div>
      </fieldset>
    </form>
  </AdminDialog>;
}

function SecretDialog({ secret, onClose }: { secret: string; onClose: () => void }) {
  const field = useRef<HTMLInputElement>(null);
  const [copied, setCopied] = useState(false);
  async function copy() {
    field.current?.select();
    try {
      // Browsers only offer the clipboard on secure pages.
      if (navigator.clipboard) await navigator.clipboard.writeText(secret);
      else if (!document.execCommand("copy")) return;
      setCopied(true);
    } catch { /* It is selected, so the keyboard shortcut still works. */ }
  }
  return <AdminDialog title={t("Copy the signing secret")} onClose={onClose}
    description={t("Your app can use it to check that a message really comes from this server. It follows the Standard Webhooks format. VOLT doesn’t show it again.")}>
    <div className="connection-copy">
      <input ref={field} readOnly aria-label={t("Signing secret")} value={secret} onFocus={event => event.target.select()} />
      <button type="button" className="secondary-button" data-autofocus onClick={() => void copy()}>{copied ? t("Copied") : t("Copy")}</button>
    </div>
    <div className="dialog-actions"><button type="button" className="primary-button" onClick={onClose}>{t("Done")}</button></div>
  </AdminDialog>;
}

function HistoryDialog({ webhook, onClose }: { webhook: Webhook; onClose: () => void }) {
  const [result, reload] = useQuery<{ webhookDeliveries: Delivery[] }>({
    query: DELIVERIES, variables: { id: webhook.id }, requestPolicy: "network-only",
  });
  useHandleGraphqlError(result.error);
  const change = useAdminMutation();
  useEffect(() => {
    const timer = window.setInterval(() => reload({ requestPolicy: "network-only" }), 5_000);
    return () => window.clearInterval(timer);
  }, [reload]);
  const deliveries = result.data?.webhookDeliveries;
  return <AdminDialog wide title={t("{webhook}: history", { webhook: webhook.name })} description={t("The newest messages. One that doesn’t arrive is sent again for about nine hours.")} onClose={onClose}>
    {change.error && <div className="error-card" role="alert">{change.error}</div>}
    {!deliveries ? result.error ? <p role="alert">{t("The history couldn’t be loaded.")}</p> : <AdminSkeleton label={t("Loading history…")} /> :
      deliveries.length === 0 ? <p>{t("Nothing has been sent yet.")}</p> :
      <ul className="connection-history">{deliveries.map(delivery => <li key={delivery.id}>
        <StatusChip tone={DELIVERY_STATES[delivery.state].tone}>{t(DELIVERY_STATES[delivery.state].label)}</StatusChip>
        <div><strong>{delivery.summary}</strong>
          <small>{formatTimestamp(delivery.createdAtMs)}{delivery.attempts > 1 && ` · ${t("tried {count} times", { count: delivery.attempts })}`}{delivery.state === "pending" && delivery.attempts > 0 && ` · ${t("next try {timestamp}", { timestamp: formatTimestamp(delivery.nextAttemptAtMs) })}`}</small>
          {delivery.error && <small>{delivery.error}</small>}</div>
        {delivery.state !== "pending" && webhook.enabled && delivery.eventType !== "webhook.test" && <button type="button" className="secondary-button" disabled={change.busy}
          aria-label={t("Send again: {summary}", { summary: delivery.summary })}
          onClick={async () => { if (await change.run(RESEND, { id: delivery.id }, [])) reload({ requestPolicy: "network-only" }); }}>{t("Send again")}</button>}
      </li>)}</ul>}
  </AdminDialog>;
}
