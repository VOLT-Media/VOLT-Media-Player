import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AddTunerDialog } from "./tv-guide-page";
beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
});
afterEach(cleanup);
it("enables Volt-hosted video add-ons without a Kodi server address", async () => {
  const onAdd = vi.fn().mockResolvedValue(undefined);
  render(<AddTunerDialog onAdd={onAdd} onClose={() => {}} />);
  await userEvent.selectOptions(screen.getByLabelText("Tuner type"), "kodi");
  expect(screen.queryByLabelText(/address/i)).toBeNull();
  fireEvent.change(screen.getByLabelText("Name"), {target:{value:"Video add-ons"}});
  await userEvent.click(screen.getByRole("button", {name:"Connect & find channels"}));
  expect(onAdd).toHaveBeenCalledWith({kind:"kodi",name:"Video add-ons",url:"",guideUrl:null,deviceGuide:false});
});
it("connects an HDHomeRun with its optional guide and closes only on success", async () => {
  const onAdd = vi.fn().mockResolvedValue(undefined),
    onClose = vi.fn();
  render(<AddTunerDialog onAdd={onAdd} onClose={onClose} />);
  fireEvent.change(screen.getByLabelText("Name"), {
    target: { value: "Antenna" },
  });
  fireEvent.change(screen.getByLabelText("Tuner address"), {
    target: { value: "192.168.1.50" },
  });
  await userEvent.click(
    screen.getByRole("button", { name: "Connect & find channels" }),
  );
  expect(onAdd).toHaveBeenCalledExactlyOnceWith({
    kind: "hdhomerun",
    name: "Antenna",
    url: "192.168.1.50",
    guideUrl: null,
    deviceGuide: true,
  });
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
});
it("supports other network tuners and keeps input after a connection error", async () => {
  const onAdd = vi.fn().mockRejectedValue(Error("Tuner unavailable")),
    onClose = vi.fn();
  render(<AddTunerDialog onAdd={onAdd} onClose={onClose} />);
  await userEvent.selectOptions(screen.getByLabelText("Tuner type"), "m3u");
  expect(screen.queryByRole("checkbox")).toBeNull();
  fireEvent.change(screen.getByLabelText("Name"), {
    target: { value: "Network tuner" },
  });
  fireEvent.change(screen.getByLabelText("M3U channel-list address"), {
    target: { value: "http://tuner/playlist" },
  });
  fireEvent.change(screen.getByLabelText("XMLTV guide address (optional)"), {
    target: { value: "http://tuner/guide.xml" },
  });
  await userEvent.click(
    screen.getByRole("button", { name: "Connect & find channels" }),
  );
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Tuner unavailable",
  );
  expect(screen.getByLabelText("M3U channel-list address")).toHaveValue(
    "http://tuner/playlist",
  );
  expect(onClose).not.toHaveBeenCalled();
  expect(onAdd).toHaveBeenCalledWith({
    kind: "m3u",
    name: "Network tuner",
    url: "http://tuner/playlist",
    guideUrl: "http://tuner/guide.xml",
    deviceGuide: false,
    simultaneous: 1,
  });
});
