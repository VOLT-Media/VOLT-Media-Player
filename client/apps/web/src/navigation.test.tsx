import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { BrowseNavigationSupport, directionalTarget } from "./navigation";
function place(element: HTMLElement, left: number, top: number, width = 100, height = 60) {
  vi.spyOn(element, "getBoundingClientRect").mockReturnValue({left,top,width,height,right:left+width,bottom:top+height,x:left,y:top,toJSON:()=>({})});
}
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
describe("browse navigation", () => {
  it("keeps a remote on the same shelf before moving between rows", () => {
    const items = Array.from({length:4}, () => document.createElement("button"));
    place(items[0], 0, 0); place(items[1], 120, 0); place(items[2], 120, 120); place(items[3], 0, 120);
    expect(directionalTarget(items[0], items, "ArrowRight")).toBe(items[1]);
    expect(directionalTarget(items[0], items, "ArrowDown")).toBe(items[3]);
    expect(directionalTarget(items[0], items, "ArrowLeft")).toBeUndefined();
  });
  it.each([["VIDAA/7.0",true],["Windows NT 10.0",false]])("only TVs use spatial arrow navigation (%s)", (agent, television) => {
    vi.spyOn(navigator,"userAgent","get").mockReturnValue(String(agent));
    render(<MemoryRouter initialEntries={["/player"]}><BrowseNavigationSupport/><button>First</button><button>Second</button><input aria-label="Search"/></MemoryRouter>);
    const first=screen.getByText("First"), second=screen.getByText("Second");
    place(first,0,0);place(second,120,0); first.focus();
    fireEvent.keyDown(first,{key:"ArrowRight"});
    expect(document.activeElement).toBe(television ? second:first);
    const input=screen.getByLabelText("Search"); input.focus();fireEvent.keyDown(input,{key:"ArrowLeft"});
    expect(input).toHaveFocus();
  });
});
