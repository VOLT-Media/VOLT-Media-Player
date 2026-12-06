import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import { GuideReminderAlerts, RemindButton } from "./guide-reminders";

afterEach(() => { cleanup(); vi.useRealTimers(); localStorage.clear(); });

it("restores a profile's scheduled reminder after reload and consumes it when the channel is opened", () => {
  vi.useFakeTimers();
  const now = Date.now();
  const program = {title:"News at noon",description:"News",startsAt:now+60_000,endsAt:now+3_600_000};
  const channel = {id:"news",name:"News",number:"1",group:"",sourceName:"Tuner",programs:[program]};
  const reminder = render(<RemindButton profile="one" channel={channel} program={program}/>);
  fireEvent.click(screen.getByRole("button",{name:"Remind me"}));
  expect(screen.getByRole("button",{name:"Remove reminder"})).toHaveAttribute("aria-pressed","true");
  reminder.unmount();
  act(()=>vi.setSystemTime(now+70_000));
  const page = render(<MemoryRouter><GuideReminderAlerts profile="two"/></MemoryRouter>);
  expect(screen.queryByRole("status")).toBeNull();
  page.rerender(<MemoryRouter><GuideReminderAlerts profile="one"/></MemoryRouter>);
  expect(screen.getByRole("status")).toHaveTextContent("News at noon");
  const link = screen.getByRole("link",{name:"Open channel"});
  expect(link).toHaveAttribute("href","/player/live-tv?channel=news");
  fireEvent.click(link);
  expect(screen.queryByRole("status")).toBeNull();
});
