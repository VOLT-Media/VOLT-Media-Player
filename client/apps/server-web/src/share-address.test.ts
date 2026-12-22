import { beforeEach, describe, expect, it } from "vitest";
import { accountLinkUrl, rememberShareAddress, shareAddressProblem, startingShareAddress } from "./share-address";

describe("addresses for links other people open", () => {
  beforeEach(() => window.localStorage.clear());

  it("never starts from an address that only works on this computer", () => {
    // jsdom serves this page from localhost:3000.
    expect(startingShareAddress(null)).toBe("");
    expect(startingShareAddress("192.168.1.10")).toBe("http://192.168.1.10:3000");
    rememberShareAddress("https://volt.example.com");
    expect(startingShareAddress("192.168.1.10")).toBe("https://volt.example.com");
  });

  it.each(["", "   ", "localhost:7070", "http://127.0.0.1:7070", "http://[::1]:7070", "ftp://nas", "http://"])("refuses %j", address => {
    expect(shareAddressProblem(address)).toBeTruthy();
  });

  it("builds the link with its secret in the fragment", () => {
    expect(accountLinkUrl("192.168.1.10:7070", "abc_-1")).toBe("http://192.168.1.10:7070/player/join#abc_-1");
    expect(accountLinkUrl(" https://volt.example.com/admin/users?x=1 ", "t")).toBe("https://volt.example.com/player/join#t");
  });
});
