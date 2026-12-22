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
  { group: "Watching", events: [
    { type: "playback.started", label: "Somebody starts watching" },
    { type: "playback.paused", label: "Somebody pauses" },
    { type: "playback.resumed", label: "Somebody continues" },
    { type: "playback.stopped", label: "Somebody stops or finishes" },
  ] },
  { group: "Library", events: [
    { type: "library.titles_added", label: "New films or episodes" },
    { type: "recording.completed", label: "A recording is ready" },
    { type: "recording.failed", label: "A recording fails" },
  ] },
  { group: "Server", events: [
    { type: "server.problem", label: "A problem needs attention" },
    { type: "server.problem_cleared", label: "A problem is over" },
    { type: "user.created", label: "A person is added" },
    { type: "user.sign_in_failed", label: "A sign-in fails" },
  ] },
];
const EVENT_LABELS = new Map(EVENTS.flatMap(({ events }) => events.map(({ type, label }) => [type, label] as const)));

const FORMATS: Array<{ format: Format; title: string; body: string; placeholder: string }> = [
  { format: "json", title: "Another app", body: "Signed JSON for Home Assistant, n8n, Node-RED or your own script.", placeholder: "https://example.com/hook" },
  { format: "discord", title: "Discord", body: "In Discord, open the channel’s settings, then Integrations and Webhooks, and copy the webhook URL.", placeholder: "https://discord.com/api/webhooks/…" },
  { format: "slack", title: "Slack", body: "Add an incoming webhook to a Slack app and copy its URL.", placeholder: "https://hooks.slack.com/services/…" },
];

const DELIVERY_STATES = {
  pending: { tone: "warn", label: "Waiting" },
  delivered: { tone: "good", label: "Delivered" },
  failed: { tone: "bad", label: "Failed" },
} as const;

function hostOf(url: string) {
  try { return new URL(url).host; } catch { return url; }
}

function stateOf(webhook: Webhook) {
  if (!webhook.enabled) return { tone: "neutral", label: "Off" } as const;
  if (webhook.lastDelivery?.state === "failed") return { tone: "bad", label: "Last message failed" } as const;
  if (webhook.lastDelivery) return { tone: "good", label: "Working" } as const;
  return { tone: "neutral", label: "Nothing sent yet" } as const;
}

export function WebhooksPage() {
  return <PageSection title="Webhooks" description="VOLT sends a message to another app when something happens here, such as somebody starting a film.">
    <OwnerOnly reason="Webhooks tell another service what people here watch, so they aren’t shared with other administrators."><Webhooks /></OwnerOnly>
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
    return result.error ? <EmptyCatalogState title="Webhooks couldn’t be loaded" body="Check the connection to the server and reload this page." /> : <AdminSkeleton label="Loading webhooks…" />;
  }

  const show = (next: Open) => { change.setError(null); setOpen(next); };
  async function test(webhook: Webhook) {
    setTested(null);
    const sent = await change.run<{ testWebhook: Delivery }>(TEST, { id: webhook.id }, []);
    if (sent) setTested({ id: webhook.id, delivery: sent.testWebhook });
    refresh();
  }

  return <div className="connections">
    {webhooks.length === 0 && <EmptyCatalogState title="No webhooks yet" body="Post to Discord when a new episode arrives, dim the lights when a film starts, or hear about a full disk." />}
    <div><button type="button" className="primary-button" onClick={() => show({ kind: "edit", webhook: null })}>Add webhook</button></div>
    {change.error && !open && <div className="error-card" role="alert">{change.error}</div>}
    {webhooks.length > 0 && <ul className="connection-list" aria-label="Webhooks">{webhooks.map(webhook => {
      const state = stateOf(webhook);
      return <li key={webhook.id} aria-label={webhook.name}>
        <div className="connection-heading"><h2>{webhook.name}</h2><StatusChip tone={state.tone}>{state.label}</StatusChip></div>
        <p className="muted-copy">{FORMATS.find(({ format }) => format === webhook.format)?.title} at {hostOf(webhook.url)} · {webhook.events.length === 1 ? EVENT_LABELS.get(webhook.events[0]) : `${webhook.events.length} events`}</p>
        {webhook.enabled && webhook.lastDelivery && <p className="muted-copy">{formatTimestamp(webhook.lastDelivery.finishedAtMs)}: {webhook.lastDelivery.summary}{webhook.lastDelivery.error && <><br />{webhook.lastDelivery.error}</>}</p>}
        {webhook.waiting > 0 && <p className="muted-copy">{webhook.waiting === 1 ? "1 message is" : `${webhook.waiting} messages are`} waiting to be sent.</p>}
        {tested?.id === webhook.id && <p role="status" className="connection-result">{tested.delivery.state === "delivered" ? "The test message arrived." : `The test message didn’t arrive. ${tested.delivery.error ?? ""}`}</p>}
        <div className="connection-actions">
          <button type="button" className="secondary-button" disabled={change.busy} onClick={() => void test(webhook)}>Send a test</button>
          <button type="button" className="secondary-button" onClick={() => show({ kind: "history", webhook })}>History</button>
          <button type="button" className="secondary-button" onClick={() => show({ kind: "edit", webhook })}>Edit</button>
          <button type="button" className="secondary-button secondary-button--danger" onClick={() => show({ kind: "delete", webhook })}>Delete</button>
        </div>
      </li>;
    })}</ul>}

    {open?.kind === "edit" && <WebhookDialog webhook={open.webhook} onClose={() => setOpen(null)}
      onSaved={secret => { setOpen(secret ? { kind: "secret", secret } : null); setTested(null); refresh(); }} />}
    {open?.kind === "history" && <HistoryDialog webhook={open.webhook} onClose={() => { setOpen(null); refresh(); }} />}
    {open?.kind === "secret" && <SecretDialog secret={open.secret} onClose={() => setOpen(null)} />}
    {open?.kind === "delete" && <ConfirmDialog title={`Delete ${open.webhook.name}?`} confirmLabel="Delete" busyLabel="Deleting…"
      body={<p>VOLT stops sending to {hostOf(open.webhook.url)}, and its history is removed.</p>}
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
    if (events.size === 0) return change.setError("Choose at least one event.");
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

  return <AdminDialog wide title={webhook ? "Edit webhook" : "Add a webhook"} busy={change.busy} onClose={onClose}>
    <form onSubmit={submit}>
      <fieldset className="dialog-fields" disabled={change.busy}>
        <div className="connection-choices" role="radiogroup" aria-label="Send to">
          {FORMATS.map(choice => <label key={choice.format} data-selected={format === choice.format}>
            <input type="radio" name="webhook-format" checked={format === choice.format} onChange={() => setFormat(choice.format)} />{choice.title}
          </label>)}
        </div>
        <p className="field-help">{chosen.body}</p>
        <label>Name<input required maxLength={80} value={name} onChange={event => setName(event.target.value)} placeholder={format === "json" ? "Home automation" : `${chosen.title} channel`} /></label>
        <label>Address<input required type="url" maxLength={2048} value={url} onChange={event => setUrl(event.target.value)} placeholder={chosen.placeholder} autoCapitalize="none" spellCheck={false} /></label>
        {format === "json" && <>
          <label className="connection-checkbox"><input type="checkbox" checked={allowHomeNetwork} onChange={event => setAllowHomeNetwork(event.target.checked)} aria-describedby="webhook-home-help" /><span>This is a device at home</span></label>
          <p className="field-help" id="webhook-home-help">Turn this on for an address on your own network, such as http://192.168.1.20:8123. VOLT doesn’t send to those otherwise.</p>
        </>}
        <div className="connection-events">
          {EVENTS.map(({ group, events: types }) => <fieldset key={group}><legend>{group}</legend>
            {types.map(({ type, label }) => <label className="connection-checkbox" key={type}>
              <input type="checkbox" checked={events.has(type)} onChange={event => toggle(type, event.target.checked)} /><span>{label}</span>
            </label>)}
          </fieldset>)}
        </div>
        {webhook && <label className="connection-checkbox"><input type="checkbox" checked={enabled} onChange={event => setEnabled(event.target.checked)} /><span>Send messages</span></label>}
        {webhook?.format === "json" && format === "json" && (replacing
          ? <div className="connection-secret" role="group" aria-label="Replace the signing secret">
            <p>The current secret stops working at once, and other changes here aren’t saved.</p>
            <button type="button" className="secondary-button secondary-button--danger" onClick={() => void replaceSecret()}>Replace it</button>
            <button type="button" className="secondary-button" onClick={() => setReplacing(false)}>Keep it</button>
          </div>
          : <div><button type="button" className="secondary-button" onClick={() => setReplacing(true)}>Replace the signing secret…</button></div>)}
        {change.error && <div className="error-card" role="alert">{change.error}</div>}
        <div className="dialog-actions">
          <button type="button" className="secondary-button" onClick={onClose}>Cancel</button>
          <button type="submit" className="primary-button">{change.busy ? "Checking…" : webhook ? "Save changes" : "Add webhook"}</button>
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
  return <AdminDialog title="Copy the signing secret" onClose={onClose}
    description="Your app can use it to check that a message really comes from this server. It follows the Standard Webhooks format. VOLT doesn’t show it again.">
    <div className="connection-copy">
      <input ref={field} readOnly aria-label="Signing secret" value={secret} onFocus={event => event.target.select()} />
      <button type="button" className="secondary-button" data-autofocus onClick={() => void copy()}>{copied ? "Copied" : "Copy"}</button>
    </div>
    <div className="dialog-actions"><button type="button" className="primary-button" onClick={onClose}>Done</button></div>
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
  return <AdminDialog wide title={`${webhook.name}: history`} description="The newest messages. One that doesn’t arrive is sent again for about nine hours." onClose={onClose}>
    {change.error && <div className="error-card" role="alert">{change.error}</div>}
    {!deliveries ? result.error ? <p role="alert">The history couldn’t be loaded.</p> : <AdminSkeleton label="Loading history…" /> :
      deliveries.length === 0 ? <p>Nothing has been sent yet.</p> :
      <ul className="connection-history">{deliveries.map(delivery => <li key={delivery.id}>
        <StatusChip tone={DELIVERY_STATES[delivery.state].tone}>{DELIVERY_STATES[delivery.state].label}</StatusChip>
        <div><strong>{delivery.summary}</strong>
          <small>{formatTimestamp(delivery.createdAtMs)}{delivery.attempts > 1 && ` · tried ${delivery.attempts} times`}{delivery.state === "pending" && delivery.attempts > 0 && ` · next try ${formatTimestamp(delivery.nextAttemptAtMs)}`}</small>
          {delivery.error && <small>{delivery.error}</small>}</div>
        {delivery.state !== "pending" && webhook.enabled && delivery.eventType !== "webhook.test" && <button type="button" className="secondary-button" disabled={change.busy}
          aria-label={`Send again: ${delivery.summary}`}
          onClick={async () => { if (await change.run(RESEND, { id: delivery.id }, [])) reload({ requestPolicy: "network-only" }); }}>Send again</button>}
      </li>)}</ul>}
  </AdminDialog>;
}
