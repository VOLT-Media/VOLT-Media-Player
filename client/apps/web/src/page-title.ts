import { useEffect } from "react";

const PRODUCT = "VOLT";

/** Names the browser tab, window and history entry after the page. Restores the product name on leaving. */
export function usePageTitle(name: string | null | undefined) {
  useEffect(() => {
    if (!name) return;
    const title = `${name} · ${PRODUCT}`;
    document.title = title;
    return () => { if (document.title === title) document.title = PRODUCT; };
  }, [name]);
}
