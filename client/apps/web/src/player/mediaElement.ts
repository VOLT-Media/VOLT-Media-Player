export type MediaElementStatus = "detached" | "attached";

export type MediaElementSnapshot = {
  status: MediaElementStatus;
  tagName: string | null;
};

export interface MediaElementAdapter {
  attach(element: HTMLMediaElement): void;
  detach(): void;
  snapshot(): MediaElementSnapshot;
}

export class BrowserMediaElementAdapter implements MediaElementAdapter {
  private element: HTMLMediaElement | null = null;

  attach(element: HTMLMediaElement): void {
    this.element = element;
  }

  detach(): void {
    this.element = null;
  }

  snapshot(): MediaElementSnapshot {
    return {
      status: this.element ? "attached" : "detached",
      tagName: this.element?.tagName.toLowerCase() ?? null,
    };
  }
}
