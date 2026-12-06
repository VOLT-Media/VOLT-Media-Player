import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  browserClientDevice,
  errorMessage,
  initials,
  isClientNotAuthorized,
  lastUsedLabel,
  parseAuthorizationRequest,
  parseHandshake,
  passwordStrength,
  pollDelayMs,
  readActiveAccount,
  validateNewAccount,
  writeActiveAccount,
} from "./session";

describe("browser auth session helpers", () => {
  afterEach(() => vi.restoreAllMocks());
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("polls from 3 s backing off to 15 s, honouring slower server hints", () => {
    expect([0, 1, 2, 3, 4, 5].map((attempt) => pollDelayMs(attempt))).toEqual([
      3000, 4500, 6750, 10125, 15000, 15000,
    ]);
    expect(pollDelayMs(0, 10)).toBe(10_000);
    expect(pollDelayMs(0, 90)).toBe(15_000);
  });

  it("keeps one stable device id per browser", () => {
    const first = browserClientDevice();
    const second = browserClientDevice();
    expect(first.clientDeviceId).toMatch(/^volt-web-[0-9a-f]+$/);
    expect(second.clientDeviceId).toBe(first.clientDeviceId);
    expect(first.platform).toBe("web");
  });

  it.each([["VIDAA/7.0", "vidaa"], ["SMART-TV Tizen 6.5", "television"], ["Android 16 Pixel 8", "web"], ["Hisense E50 Android 12", "web"]])("registers %s as %s", (agent, platform) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(agent);
    expect(browserClientDevice().platform).toBe(platform);
  });

  it("remembers the active account", () => {
    expect(readActiveAccount()).toBeNull();
    writeActiveAccount({ serverId: "srv", userId: "u1" });
    expect(readActiveAccount()).toEqual({ serverId: "srv", userId: "u1" });
    writeActiveAccount(null);
    expect(readActiveAccount()).toBeNull();
    window.localStorage.setItem("volt.browser.active_account", "{broken");
    expect(readActiveAccount()).toBeNull();
  });

  it("parses handshakes and authorisation payloads", () => {
    expect(parseHandshake({ status: "ok" })).toBeNull();
    expect(
      parseHandshake(new Map<string, unknown>([
        ["product", "volt"],
        ["protocol", 1],
        ["clientAuthorization", "pending"],
        ["ownerSetupRequired", null],
      ])),
    ).toMatchObject({ clientAuthorization: "pending", ownerSetupRequired: null });
    expect(
      parseAuthorizationRequest({ requestClientAuthorization: { state: "PENDING", pairingCode: "K7P-4QX" } }),
    ).toMatchObject({ state: "PENDING", pairingCode: "K7P-4QX" });
    expect(parseAuthorizationRequest({ state: "APPROVED" })).toMatchObject({ state: "APPROVED" });
    expect(parseAuthorizationRequest(null)).toBeNull();
  });

  it("maps server error codes to friendly messages", () => {
    const taken = Object.assign(new Error("username exists"), { code: "USERNAME_TAKEN" });
    expect(errorMessage(taken)).toBe("That username is already taken.");
    expect(errorMessage(new Error("plain"))).toBe("plain");
  });

  it("recognises client-authorisation failures", () => {
    const coded = Object.assign(new Error("client is not authorized"), { code: "CLIENT_NOT_AUTHORIZED" });
    expect(isClientNotAuthorized(coded)).toBe(true);
    expect(isClientNotAuthorized("CLIENT_NOT_AUTHORIZED: nope")).toBe(true);
    expect(isClientNotAuthorized(new Error("expired"))).toBe(false);
  });

  it("formats tiles", () => {
    expect(initials("Alex Doe")).toBe("AD");
    expect(initials("blair")).toBe("BL");
    expect(initials("  ")).toBe("?");
    const now = 1_000_000_000_000;
    expect(lastUsedLabel(0, now)).toBe("Not used yet");
    expect(lastUsedLabel(now - 30_000, now)).toBe("Used just now");
    expect(lastUsedLabel(now - 5 * 60_000, now)).toBe("Used 5 min ago");
    expect(lastUsedLabel(now - 3 * 3_600_000, now)).toBe("Used 3 h ago");
    expect(lastUsedLabel(now - 86_400_000, now)).toBe("Used yesterday");
  });

  it("validates new accounts and rates passwords", () => {
    const valid = { displayName: "Alex", username: "alex", password: "long-enough", confirmPassword: "long-enough" };
    expect(validateNewAccount(valid)).toBeNull();
    expect(validateNewAccount({ ...valid, displayName: " " })).toMatch(/Display name/);
    expect(validateNewAccount({ ...valid, username: "al ex" })).toMatch(/spaces/);
    expect(validateNewAccount({ ...valid, password: "short", confirmPassword: "short" })).toMatch(/8 characters/);
    expect(validateNewAccount({ ...valid, confirmPassword: "different!" })).toMatch(/do not match/);
    expect(passwordStrength("short").score).toBe(0);
    expect(passwordStrength("abcdefgh").score).toBe(1);
    expect(passwordStrength("abcdefghij").score).toBe(2);
    expect(passwordStrength("Abcdefgh1!xy").score).toBe(3);
  });
});
