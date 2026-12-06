import type { ReactNode } from "react";

export function FullPageMessage({ title, body }: { title: string; body: string }) {
  return (
    <div className="sign-in-page">
      <div className="auth-card">
        <span className="eyebrow">Volt</span>
        <h1>{title}</h1>
        <p>{body}</p>
      </div>
    </div>
  );
}

export function EmptyCatalogState({ title, body }: { title: string; body: string }) {
  return (
    <div className="empty-state">
      <h3>{title}</h3>
      <p>{body}</p>
    </div>
  );
}

export function PageSection({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <section className="page-section">
      <header className="page-section__header">
        <div>
          <span className="eyebrow">Volt</span>
          <h1>{title}</h1>
        </div>
        <p>{description}</p>
      </header>
      {children}
    </section>
  );
}

export function Panel({ title, children }: { title: string; children: ReactNode }) {
  return (
    <article className="panel-card">
      <header className="panel-card__header">
        <h3>{title}</h3>
      </header>
      <div className="panel-card__body">{children}</div>
    </article>
  );
}
