import {cleanup, fireEvent, render, screen} from "@testing-library/react";
import {afterEach, describe, expect, it, vi} from "vitest";
import {BrowseShelf} from "./browse";

afterEach(()=>{cleanup();vi.restoreAllMocks();});
describe("artwork rail controls",()=>{
  it("centers arrows on artwork and pages the rail without scrolling the document",()=>{
    vi.spyOn(HTMLElement.prototype,"clientWidth","get").mockReturnValue(300);
    vi.spyOn(HTMLElement.prototype,"scrollWidth","get").mockReturnValue(900);
    vi.spyOn(HTMLElement.prototype,"getBoundingClientRect").mockImplementation(function(this:HTMLElement){
      const art=this.classList.contains("browse-artwork");
      return {x:0,y:art?30:10,left:0,top:art?30:10,right:300,bottom:art?210:240,width:300,height:art?180:230,toJSON:()=>({})};
    });
    const {container}=render(<BrowseShelf title="Test titles"><div className="browse-artwork"/></BrowseShelf>);
    const next=screen.getByRole("button",{name:"Next in Test titles"});
    expect(next).toHaveStyle({top:"110px"});
    const rail=container.querySelector<HTMLElement>(".browse-shelf-items")!;
    rail.scrollBy=vi.fn();
    fireEvent.click(next);
    expect(rail.scrollBy).toHaveBeenCalledWith({left:240,behavior:"smooth"});
    rail.scrollLeft=600;fireEvent.scroll(rail);
    expect(next).toHaveAttribute("aria-disabled","true");
    fireEvent.click(next);
    expect(rail.scrollBy).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button",{name:"Previous in Test titles"})).toBeVisible();
  });
  it("omits arrows for a rail that fits on screen",()=>{
    vi.spyOn(HTMLElement.prototype,"clientWidth","get").mockReturnValue(600);
    vi.spyOn(HTMLElement.prototype,"scrollWidth","get").mockReturnValue(600);
    render(<BrowseShelf title="Short shelf"><div className="browse-artwork"/></BrowseShelf>);
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });
});
