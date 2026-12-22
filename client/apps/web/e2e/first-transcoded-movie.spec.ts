import { expect, request, test } from "@playwright/test";
import { copyFile, mkdir } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const specDir = dirname(fileURLToPath(import.meta.url));
const workspaceRoot = resolve(specDir, "../../../..");
const runtimeRoot = resolve(workspaceRoot, ".tmp/e2e/first-transcoded-movie");
const libraryRoot = resolve(runtimeRoot, "library");
const fixturePath = resolve(libraryRoot, "one/two/three/four/five/Arrival (2016).mkv");
// The server asks for at least 8 characters.
const ownerPassword = "e2e-owner-password";

test.beforeAll(async () => {
  await mkdir(dirname(fixturePath), { recursive: true });
  ensureForcedTranscodeFixture(fixturePath);
});

test("boots a fresh server to the first browser-played transcoded movie", async ({ page }) => {
  test.setTimeout(300_000);
  // Exercise Safari-style autoplay denial with a real pointer click on our recovery UI.
  await page.addInitScript(() => {
    const originalPlay = HTMLMediaElement.prototype.play;
    let playbackUnlocked = false;
    document.addEventListener("click", event => {
      if (event.target instanceof Element && event.target.closest(".watch-start-prompt")) playbackUnlocked = true;
    }, true);
    HTMLMediaElement.prototype.play = function () {
      if (this.matches(".watch-video") && !playbackUnlocked) {
        return Promise.reject(new DOMException("User gesture required", "NotAllowedError"));
      }
      return originalPlay.call(this);
    };
  });
  const pageErrors: string[] = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  const graphqlBodies: string[] = [];
  let graphqlAuthHeader: string | null = null;
  page.on("response", (response) => {
    if (response.url().includes("/graphql")) {
      void response
        .text()
        .then((body) => {
          graphqlBodies.push(body);
        })
        .catch(() => {});
    }
  });
  page.on("request", (request) => {
    if (!request.url().includes("/graphql")) {
      return;
    }
    const authHeader = request.headers()["authorization"];
    if (authHeader) {
      graphqlAuthHeader = authHeader;
    }
  });

  await page.goto("/admin/sign-in");

  await expect(
    page.getByRole("heading", { name: "Create the first owner" }),
  ).toBeVisible();
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Display name").fill("Admin");
  await page.getByLabel(/^Password$/).fill(ownerPassword);
  await page.getByLabel("Confirm password").fill(ownerPassword);
  await page.getByRole("button", { name: "Create owner" }).click();

  // A new owner is taken through setup, and can leave it for later.
  await expect(page).toHaveURL(/\/admin\/setup$/);
  await expect(page.getByRole("heading", { name: "Name your server" })).toBeVisible();
  await page.getByRole("button", { name: "Finish later" }).click();
  await expect(page).toHaveURL(/\/admin\/operations$/);
  await expect(page.getByRole("link", { name: "Continue setup" })).toBeVisible();

  await page.goto("/admin/library");
  await expect(page.getByRole("heading", { name: "Libraries", level: 1 })).toBeVisible();
  await expect.poll(() => (graphqlAuthHeader ? 1 : 0)).toBeGreaterThan(0);

  await page.getByRole("button", { name: "+ Add library" }).click();
  await expect(page.getByRole("dialog", { name: "Add a library" })).toBeVisible();
  await expect(page.getByRole("dialog").getByRole("radio", { checked: true })).toBeFocused();
  await page.getByLabel("Library name").fill("Fixtures");
  await page.getByLabel("Folder on the server").fill(libraryRoot);
  await page.getByRole("button", { name: "Add library", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);

  await expect(page.getByRole("button", { name: "Show Fixtures", exact: true, pressed: true })).toBeVisible();
  // No manual job triggers: discovery, ffprobe, metadata and seek artifacts must progress automatically.
  await expect.poll(async () => {
    const summary = await loadRootSummary(page, graphqlAuthHeader!, "Fixtures");
    return `${summary?.ingestCounts.resolved ?? -1}:${summary?.metadataCounts.complete ?? -1}:${summary?.seekArtifactCounts.ready ?? -1}`;
  }, { timeout: 90_000 }).toBe("1:1:1");

  await page.getByRole("link", { name: /Back to Volt$/ }).click();
  await ensurePlayerSignedIn(page);
  await expect(page.getByRole("region", { name: "Featured title" })).toBeVisible();
  await expect(page.getByRole("heading", {name:"Next Up", exact:true})).toHaveCount(0);
  // Movies, Shows and Music cover every library here, so the menu has no separate Library link.
  // The counts behind it come from a job that runs every 15 seconds.
  await expect(page.getByRole("navigation", { name: "Main navigation" }).getByRole("link", { name: "Library", exact: true })).toHaveCount(0, { timeout: 40_000 });
  await page.goto("/player/discover?view=libraries");
  await expect(page.getByRole("link", { name: "Fixtures", exact: true })).toBeVisible();
  await page.getByRole("link", { name: "Fixtures", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Fixtures", exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "Arrival" })).toBeVisible();

  await page.getByRole("link", { name: "Arrival" }).click();
  const titlePanel = page.getByRole("region", { name: "Arrival details" });
  await expect(titlePanel).toBeVisible();
  await expect(page).toHaveURL(/\/player\/fixtures$/);
  // Titles without a trailer show no trailer button.
  await expect(titlePanel.getByRole("button", { name: /trailer/i })).toHaveCount(0);
  await titlePanel.getByRole("button", { name: "My List" }).click();
  await expect(titlePanel.getByRole("button", { name: "My List" })).toHaveAttribute("aria-pressed", "true");
  await page.reload();
  await page.getByRole("link", { name: "Arrival" }).click();
  await expect(titlePanel.getByRole("button", { name: "My List" })).toHaveAttribute("aria-pressed", "true");
  await titlePanel.getByRole("button", { name: "Play", exact: true }).click();
  await expect(page).toHaveURL(/\/player\/watch\//);
  const watchUrl = page.url();
  const video = page.locator("video");
  await expect(video).toBeVisible();
  await expect(page.getByRole("button", { name: "Tap to play", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Tap to play", exact: true }).click();
  await expect.poll(() => video.evaluate((element: HTMLVideoElement) =>
    element.videoWidth > 0 && element.currentTime > 1 && !element.paused,
  ), { timeout: 60_000, message: "transcoded video must decode and advance" }).toBe(true);
  await expect
    .poll(() =>
      graphqlBodies.some(
        (body) =>
          body.includes('"startPlayback"') && body.includes('"selectedMethod":"HLS_TRANSCODE"'),
      )
        ? 1
        : 0,
    )
    .toBeGreaterThan(0);

  await page.mouse.move(300, 220);
  await page.mouse.move(330, 240);
  await page.getByLabel("Playback settings", { exact: true }).click();
  await expect(page.getByLabel("Playback speed", { exact: true })).toHaveValue("1");
  const quality = page.getByLabel("Playback quality", { exact: true });
  await expect(quality).toBeVisible();
  await quality.selectOption("direct");
  await expect(page.getByRole("alert")).toContainText("Direct play is unavailable");
  await expect(quality).toHaveValue("auto");
  await expect.poll(() => video.evaluate((element: HTMLVideoElement) => !element.paused && element.readyState >= 2)).toBe(true);
  await page.getByLabel("Playback settings", { exact: true }).click();
  await page.getByRole("button", { name: "Pause playback" }).click();
  const positionBeforeQuality = await video.evaluate((element: HTMLVideoElement) => element.currentTime);
  await page.getByLabel("Playback settings", { exact: true }).click();
  await quality.selectOption("480");
  await expect(quality).toHaveValue("480");
  const qualitySession = graphqlBodies.map(body => { try { return JSON.parse(body)?.data?.startPlayback?.lease; } catch { return null; } }).filter(Boolean).at(-1);
  expect(Math.abs(Number(qualitySession.requestedPositionMs) / 1000 - positionBeforeQuality)).toBeLessThan(1.5);
  await expect.poll(() => video.evaluate((element: HTMLVideoElement) => element.videoHeight > 0 && element.videoHeight <= 480 && element.paused)).toBe(true);
  await page.getByText("Debug options", { exact: true }).click();
  await page.getByLabel("Show playback statistics").check();
  await expect(page.getByLabel("Playback statistics", { exact: true })).toContainText("HLS_TRANSCODE");
  await page.getByLabel("TV controls", { exact: true }).check();
  await expect(page.locator(".watch-stage")).toHaveClass(/\bwatch-tv\b/);
  await expect(page.locator(".watch-tv-transport")).toBeVisible();
  await expect(page.locator(".watch-lower-transport")).toHaveCount(0);
  await page.getByLabel("TV controls", { exact: true }).uncheck();
  await expect(page.locator(".watch-stage")).not.toHaveClass(/\bwatch-tv\b/);
  await expect(page.locator(".watch-center-transport")).toBeVisible();
  await page.getByLabel("Playback settings", { exact: true }).click();
  await page.getByRole("button", { name: "Resume playback" }).click();
  await expect.poll(() => video.evaluate((element: HTMLVideoElement) => !element.paused && element.currentTime > 1)).toBe(true);
  await page.getByRole("button", { name: "Mute", exact: true }).hover();
  const volume = page.getByRole("slider", { name: "Volume", exact: true });
  await expect(volume).toBeVisible();
  await volume.hover();
  // Longer than the chrome timer: the slider must stay reachable while hovered.
  await page.waitForTimeout(2800);
  await expect(volume).toBeVisible();
  await volume.fill("0.5");
  await expect.poll(() => video.evaluate((element: HTMLVideoElement) => element.volume)).toBe(.5);
  await page.getByRole("button", { name: "Mute", exact: true }).click();
  await expect.poll(() => video.evaluate((element: HTMLVideoElement) => element.muted)).toBe(true);
  await page.getByRole("button", { name: "Unmute", exact: true }).click();
  await page.getByRole("button", { name: "Fullscreen", exact: true }).click();
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true);
  await page.getByRole("button", { name: "Exit fullscreen", exact: true }).click();
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(false);
  await page.mouse.move(330, 240);
  await expect(page.getByRole("button", { name: "Pause playback", exact: true })).toBeHidden();
  await page.mouse.move(360, 260);
  await expect(page.getByRole("button", { name: "Pause playback", exact: true })).toBeVisible();
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/player-cinema-desktop.png") });

  const timeline = page.getByLabel("Playback timeline");
  await expect(timeline).toBeVisible();
  expect(await timeline.evaluate(node => node.getBoundingClientRect().width / window.innerWidth)).toBeGreaterThan(.88);
  const rail = await timeline.boundingBox();
  const duration = await timeline.evaluate(node => Number((node as HTMLInputElement).max));
  if (!rail) throw new Error("Timeline has no measurable bounds");
  const y=rail.y+rail.height/2;
  await page.mouse.move(rail.x+rail.width*.1,y);
  await page.mouse.down();
  for (const fraction of [.2,.5,.8,65000/duration]) {
    const x=rail.x+rail.width*fraction;
    await page.mouse.move(x,y);
    await expect.poll(async()=>{
      const thumb=await page.locator(".watch-rail-thumb").boundingBox();
      return thumb ? Math.abs(thumb.x+thumb.width/2-x) : 999;
    }).toBeLessThan(2);
  }
  await page.mouse.up();
  // A buffered seek can complete without a new server lease.
  await expect.poll(async () => {
    const leases = graphqlBodies.flatMap(body => {
      try {
        const data = JSON.parse(body).data;
        const lease = data?.seekPlaybackSession?.lease ?? data?.startPlayback?.lease;
        return lease ? [lease] : [];
      } catch {
        return [];
      }
    });
    const originMs = Number(leases.at(-1)?.mediaTimeOriginMs ?? 0);
    const currentTime = await video.evaluate((element: HTMLVideoElement) => element.currentTime);
    return Math.abs(currentTime * 1000 + originMs - 65_000);
  }).toBeLessThan(1_500);

  await page.mouse.move(360, 260);
  await page.getByRole("link", { name: "Back to browse" }).click();
  await expect(page).toHaveURL(/\/player\/fixtures\/arrival$/);
  await expect(page.locator("h1").filter({ hasText: "Arrival" })).toBeVisible();
  await expect(page.getByRole("link", { name: /Resume at/ })).toBeVisible();

  await page.goto("/player");
  await ensurePlayerSignedIn(page);
  await expect(page.getByRole("region", { name: "Featured title" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Continue Watching" })).toBeVisible();
  await page.screenshot({ path: "test-results/browse-desktop.png", fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await page.screenshot({ path: "test-results/browse-phone.png", fullPage: true });
  await page.getByRole("link", { name: "Resume" }).first().click();
  await expect(page.getByRole("link", { name: "Back to browse" })).toBeVisible();
  // The page.goto above creates a new document, so autoplay is denied again on mobile.
  await page.getByRole("button", { name: "Tap to play", exact: true }).click();
  await expect.poll(() => page.locator("video").evaluate((element: HTMLVideoElement) =>
    element.videoWidth > 0 && element.currentTime > 1 && !element.paused,
  ), { timeout: 60_000, message: "resumed video must decode and advance" }).toBe(true);
  await page.mouse.move(220, 300);
  await page.mouse.move(240, 310);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  expect(await page.getByLabel("Playback timeline").evaluate(node => node.getBoundingClientRect().width / window.innerWidth)).toBeGreaterThan(.88);
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/player-cinema-phone.png") });
  await page.setViewportSize({ width: 1366, height: 900 });
  await page.goto("/admin/operations");
  await expect(page.getByRole("heading", { name: "Dashboard", level: 1 })).toBeVisible();
  // Samples are a minute apart. A quick run has only one, which is drawn as a dot without a line.
  await expect(page.locator(".upload-chart .chart-dot-system").first()).toBeVisible();
  await expect(page.locator(".upload-chart .chart-dot-volt").first()).toBeVisible();
  await expect(page.getByRole("img", { name: /Server upload/ })).toBeVisible();
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/admin-overview-e2e.png"), fullPage: true });
  await page.getByRole("navigation", { name: "Server navigation" })
    .getByRole("link", { name: "Watch history", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Users overview" })).toBeVisible();
  await page.getByRole("button", { name: "View Admin watch history" }).click();
  await expect(page.getByRole("region", { name: "Admin", exact: true })).toContainText("Arrival");
  await page.goto("/admin/library");
  await page.getByRole("button", { name: "+ Add library" }).click();
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/admin-library-modal-e2e.png") });
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  // A file added after the initial scan must be picked up without a manual refresh.
  const later = resolve(libraryRoot, "new/nested/collection/films/New Movie (2026).mkv");
  await mkdir(dirname(later), { recursive: true }); await copyFile(fixturePath, later);
  await expect.poll(async () => {
    const summary = await loadRootSummary(page, graphqlAuthHeader!, "Fixtures");
    return `${summary?.ingestCounts.resolved ?? -1}:${summary?.metadataCounts.complete ?? -1}`;
  }, { timeout: 60_000 }).toBe("2:2");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/admin/operations");
  await expect(page.getByRole("heading", { name: "Dashboard", level: 1 })).toBeVisible();
  const adminHeader = page.getByRole("complementary").filter({
    has: page.getByRole("link", { name: "Volt player" }),
  });
  await expect(adminHeader.getByRole("button", { name: "Menu", exact: true })).toBeVisible();
  expect(await adminHeader.evaluate(node => node.getBoundingClientRect().height)).toBeLessThan(85);
  await expect.poll(() => page.getByRole("img", { name: /Server upload/ }).evaluate(node => node.getBoundingClientRect().height)).toBeGreaterThan(80);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/admin-mobile-e2e.png"), fullPage: true });
  await adminHeader.getByRole("button", { name: "Menu", exact: true }).click();
  await expect(adminHeader.getByRole("button", { name: "Sign out", exact: true })).toBeVisible();
  await page.getByRole("navigation", { name: "Server navigation" })
    .getByRole("link", { name: "Users", exact: true }).click();
  await expect(page.getByRole("switch", { name: "Disable admin" })).toBeDisabled();
  await expect(page.getByRole("combobox", { name: "Role for admin" })).toHaveCount(0);
  await expect(page.getByRole("main")).not.toContainText("Invalid Date");
  await adminHeader.getByRole("button", { name: "Menu", exact: true }).click();
  await page.getByRole("link", { name: /Back to Volt$/ }).click();
  await expect(page.getByRole("region", { name: "Featured title" })).toBeVisible();
  await verifyMobileBrowse(page);
  await verifyDesktopAndTelevisionDesign(page);
  expect(pageErrors).toEqual([]);
  await verifyNativeVod(page, watchUrl, graphqlBodies);
  await verifySocketRevocation(page, graphqlAuthHeader!);
});

async function verifySocketRevocation(page: import("@playwright/test").Page, adminAuth: string) {
  const clientApi = await request.newContext({ baseURL: "http://127.0.0.1:19180" });
  const deviceId = `socket-revocation-${Date.now()}`;
  const device = { clientDeviceId: deviceId, name: "Socket test", platform: "test" };
  let socket: WebSocket | undefined;
  try {
    const registration = await clientApi.post("/graphql", { data: {
      query: "mutation($input: ClientAuthorizationInput!) { requestClientAuthorization(input:$input) { state clientToken } }", variables: { input: device },
    } });
    const registrationBody = await registration.json();
    expect(registrationBody.errors).toBeUndefined();
    const clientToken = registrationBody.data.requestClientAuthorization.clientToken;
    const signIn = await clientApi.post("/graphql", { data: {
      query: "mutation($input: SignInInput!) { signIn(input:$input) { accessToken } }",
      variables: { input: { username: "admin", password: ownerPassword, device } },
    } });
    const signInBody = await signIn.json();
    expect(signInBody.errors).toBeUndefined();
    const messages: { type: string; payload?: unknown }[] = [];
    let closed = false;
    socket = new WebSocket("ws://127.0.0.1:19180/graphql", "graphql-transport-ws");
    socket.addEventListener("message", event => messages.push(JSON.parse(String(event.data))));
    socket.addEventListener("close", () => { closed = true; });
    socket.addEventListener("error", () => { /* close state is asserted below */ });
    await expect.poll(() => socket!.readyState).toBe(WebSocket.OPEN);
    socket.send(JSON.stringify({type:"connection_init", payload: {clientToken, accessToken:signInBody.data.signIn.accessToken}}));
    await expect.poll(() => messages.some(message => message.type === "connection_ack")).toBe(true);
    socket.send(JSON.stringify({id:"before",type:"subscribe",payload:{query:"query { serverIdentity { name } }"}}));
    await expect.poll(() => messages.some(message => message.type === "next")).toBe(true);
    const clients = await graphqlWithAuth(page, adminAuth, { query: "query { clients { id clientDeviceId } }" }) as {data:{clients:{id:string;clientDeviceId:string}[]}};
    const id = clients.data.clients.find(client => client.clientDeviceId === deviceId)!.id;
    const revoked = await graphqlWithAuth(page, adminAuth, { query:"mutation($id:ID!){revokeClient(id:$id){state}}",variables:{id} }) as {data:{revokeClient:{state:string}}};
    expect(revoked.data.revokeClient.state).toBe("REVOKED");
    const delivered = messages.filter(message => message.type === "next").length;
    socket.send(JSON.stringify({id:"after",type:"subscribe",payload:{query:"query { serverIdentity { name } }"}}));
    await expect.poll(() => closed).toBe(true);
    expect(messages.filter(message => message.type === "next")).toHaveLength(delivered);
  } finally { socket?.close(); await clientApi.dispose(); }
}

async function verifyDesktopAndTelevisionDesign(page: import("@playwright/test").Page) {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/player/");
  await expect(page.getByRole("region", { name: "Featured title" })).toBeVisible();
  await expect(page.locator(".volt-presentation")).toHaveAttribute("data-device", "standard");
  const header = page.locator(".browse-shell .sidebar");
  const desktopNav = header.getByRole("navigation", { name: "Main navigation" });
  await expect(header).toHaveCSS("height", "76px");
  await expect(desktopNav.getByRole("link", { name: "Movies", exact: true })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/web-desktop-design.png"), animations: "disabled" });
  await page.setViewportSize({ width: 3840, height: 2160 });
  await expect(page.locator(".volt-presentation")).toHaveAttribute("data-device", "standard");
  await expect(header).toHaveCSS("height", "76px");
  await expect(desktopNav.getByRole("link", { name: "Movies", exact: true })).toBeVisible();
  const television = await page.context().newPage();
  try {
    await television.addInitScript(() => Object.defineProperty(navigator, "userAgent", {
      configurable: true, get: () => "Mozilla/5.0 (SMART-TV; LINUX; Tizen 6.5) TV Safari/537.36",
    }));
    await television.setViewportSize({ width: 1920, height: 1080 });
    await television.goto("/player/");
    await expect(television.getByRole("region", { name: "Featured title" })).toBeVisible();
    await expect(television.locator(".volt-presentation")).toHaveAttribute("data-device", "television");
    // TV text scales with the screen: 1.4% of its width for headings, 0.98% for captions.
    await expect(television.getByRole("heading", { name: "Up next for you", exact: true })).toHaveCSS("font-size", "26.88px");
    await expect(television.locator(".continue-card .browse-caption strong").first()).toHaveCSS("font-size", "18.816px");
    expect(await television.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    const heroPlay = television.getByRole("region", { name: "Featured title" }).getByRole("button", { name: /^(▶ )?(Resume|Play)$/ });
    await heroPlay.focus();
    expect(await heroPlay.evaluate(node => parseFloat(getComputedStyle(node).outlineWidth))).toBeGreaterThanOrEqual(3);
    await television.screenshot({ path: resolve(workspaceRoot, "_ci/web-tv-design.png"), animations: "disabled" });
  } finally { await television.close(); }
  await page.setViewportSize({ width: 1280, height: 900 });
}

async function verifyMobileBrowse(page: import("@playwright/test").Page) {
  const nav = page.getByRole("navigation", { name: "Browse shortcuts" });
  // Live TV joins these once a channel source is set up.
  await expect(nav.getByRole("link")).toHaveCount(4);
  await nav.getByRole("link", { name: "Search titles" }).click();
  await page.getByRole("searchbox", { name: "Search your library" }).fill("Arrival");
  await expect(page).toHaveURL(/\/player\/discover\?q=Arrival$/);
  await page.getByRole("link", { name: /Arrival/ }).click();
  await expect(page).toHaveURL(/\/player\/fixtures\/arrival$/);
  const title = page.getByRole("region", { name: "Arrival details" });
  await expect(title.getByRole("heading", { name: "Arrival", exact: true })).toBeVisible();
  await expect(title.getByRole("link", { name: /Resume at/ })).toBeEnabled();
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    const backLink = await page.getByRole("link", { name: "Back to library" }).boundingBox();
    expect(backLink?.width).toBeGreaterThanOrEqual(44);
    await page.screenshot({ path: resolve(workspaceRoot, `_ci/mobile-inline-title-${width}.png`), animations: "disabled", fullPage: true });
  }
  await page.goBack();
  await expect(title).toHaveCount(0);
  await expect(page.getByRole("searchbox", { name: "Search your library" })).toHaveValue("Arrival");
  await expect(page.getByRole("link", { name: /Arrival/ })).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await nav.getByRole("link", { name: "Saved titles" }).click();
  await expect(page.getByRole("heading", { name: "My List", exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: /Arrival/ })).toBeVisible();
  await page.getByLabel("Account menu", { exact: true }).click();
  await page.getByRole("link", { name: "Account & playback settings" }).click();
  await expect(page.getByRole("heading", { name: "Settings", exact: true })).toBeVisible();
  await expect(page.getByText("Connected", { exact: true })).toBeVisible();
  await page.screenshot({ path: resolve(workspaceRoot, "_ci/mobile-web-settings.png"), fullPage: true });
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await nav.getByRole("link", { name: "Browse libraries" }).click();
  await expect(page.getByRole("group", { name: "Choose library" })
    .getByRole("button", { name: "Fixtures", exact: true, pressed: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "Browse all Fixtures", exact: true })).toBeVisible();
}

async function verifyNativeVod(page: import("@playwright/test").Page, watchUrl: string, bodies: string[]) {
  // Exercise the exact server delivery selected for Safari. Chromium/hls.js can
  // validate the real HLS fragments and seek behavior, but is not an iOS emulator.
  const routeSafariPlayback = async (route: import("@playwright/test").Route) => {
    const request = route.request();
    const payload = request.postDataJSON();
    const profile = payload?.variables?.input?.playbackProfile;
    if (profile) {
      profile.browserFamily = "safari";
      profile.supportsNativeHls = true;
      profile.supportsManagedHls = false;
      await route.continue({ postData: JSON.stringify(payload) });
    } else { await route.continue(); }
  };
  await page.route("**/graphql", routeSafariPlayback);
  await page.goto(`${watchUrl.split("?")[0]}?from=beginning`);
  await page.getByRole("button", {name:"Tap to play", exact:true}).click();
  const video = page.locator("video");
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.videoWidth > 0 && v.currentTime > 1 && !v.paused), {timeout:60000}).toBe(true);
  const payload = bodies.map(body => { try { return JSON.parse(body)?.data?.startPlayback; } catch { return null; } })
    .filter(value => value?.delivery?.variantManifestUrl?.endsWith("/native-vod.m3u8")).at(-1);
  expect(payload, "Safari must receive a full-timeline VOD lease").toBeTruthy();
  expect(Number(payload.lease.mediaTimeOriginMs)).toBe(0);
  const manifestResponse = await page.request.get(payload.delivery.variantManifestUrl);
  expect(manifestResponse.ok()).toBe(true);
  const manifest = await manifestResponse.text();
  expect(manifest).toContain("#EXT-X-PLAYLIST-TYPE:VOD");
  expect(manifest).toContain("#EXT-X-ENDLIST");
  const durations = [...manifest.matchAll(/#EXTINF:([\d.]+)/g)].map(match => Number(match[1]));
  expect(Math.abs(durations.reduce((a,b) => a+b, 0) - Number(payload.session.runtimeMs) / 1000)).toBeLessThan(.01);
  expect(await video.evaluate((v: HTMLVideoElement) => v.duration)).toBeGreaterThan(89);
  // A native fullscreen scrub sets currentTime directly, without a GraphQL seek.
  expect(await video.evaluate((v: HTMLVideoElement) => v.buffered.end(v.buffered.length-1))).toBeLessThan(70);
  const seekCount = bodies.filter(body => body.includes('"seekPlaybackSession"')).length;
  for (const seconds of [70, 5, 45]) {
    await video.evaluate((v: HTMLVideoElement, target) => { v.currentTime = target; }, seconds);
    await expect.poll(() => video.evaluate((v: HTMLVideoElement) => ({time:v.currentTime, playing:!v.paused && !v.seeking && v.readyState>=2})),
      {timeout:60000}).toMatchObject({playing:true});
    await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.currentTime), {timeout:30000}).toBeGreaterThan(seconds+.3);
    expect(await video.evaluate((v: HTMLVideoElement) => v.currentTime)).toBeLessThan(seconds+8);
  }
  expect(bodies.filter(body => body.includes('"seekPlaybackSession"')).length).toBe(seekCount);
  // Concurrent cache hits and byte ranges are required by native media loaders.
  const base = payload.delivery.variantManifestUrl.replace(/native-vod.m3u8$/, "segments/");
  const [init, media, duplicate, partial, invalid] = await Promise.all([
    page.request.get(`${base}vod_00012_init.mp4`), page.request.get(`${base}vod_00012.m4s`),
    page.request.get(`${base}vod_00012.m4s`), page.request.get(`${base}vod_00012.m4s`, {headers:{Range:"bytes=0-31"}}),
    page.request.get(`${base}vod_999999.m4s`),
  ]);
  expect(init.status()).toBe(200); expect(media.status()).toBe(200); expect(duplicate.status()).toBe(200);
  expect(await duplicate.body()).toEqual(await media.body());
  expect(partial.status()).toBe(206); expect((await partial.body()).length).toBe(32); expect(invalid.status()).toBe(404);
  await page.mouse.move(200, 300); await page.mouse.move(240, 310);
  await page.getByRole("button", {name:"Pause playback", exact:true}).click();
  await page.getByLabel("Playback settings", {exact:true}).click();
  await page.getByLabel("Playback quality", {exact:true}).selectOption("480");
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.videoHeight > 0 && v.videoHeight <= 480 && v.currentTime >= 45 && v.paused), {timeout:60000}).toBe(true);
  expect(await video.evaluate((v: HTMLVideoElement) => v.duration)).toBeGreaterThan(89);
  await page.goto("/player/");
  await expect.poll(async () => (await page.request.get(`${base}vod_00012.m4s`)).status()).not.toBe(200);
  await page.unroute("**/graphql", routeSafariPlayback);
}

async function ensurePlayerSignedIn(page: import("@playwright/test").Page) {
  const homeHeading = page.getByRole("region", { name: "Featured title" });
  const playerSignInHeading = page.getByRole("heading", { name: "Sign in", exact: true });
  if (await homeHeading.isVisible().catch(() => false)) {
    return;
  }
  await Promise.race([
    expect(homeHeading).toBeVisible({ timeout: 20_000 }).then(() => "home"),
    expect(playerSignInHeading).toBeVisible({ timeout: 20_000 }).then(() => "sign-in"),
  ]).catch(() => undefined);
  if (await homeHeading.isVisible().catch(() => false)) {
    return;
  }
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel(/^Password$/).fill(ownerPassword);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(homeHeading).toBeVisible();
}

async function runJob(
  page: import("@playwright/test").Page,
  authHeader: string,
  displayName: string,
) {
  const card = page.locator(".pipeline-job-card").filter({
    has: page.getByText(displayName),
  });
  await expect(card).toBeVisible();
  const job = await loadJobDefinition(page, authHeader, displayName);
  if (!job) {
    throw new Error(`Pipeline job "${displayName}" is not available.`);
  }
  const payload = (await graphqlWithAuth(page, authHeader, {
    query: `
      mutation RunLibrarySmokeJob($id: String!) {
        runJobNow(id: $id) {
          run {
            id
            jobId
          }
        }
      }
    `,
    variables: {
      id: job.id,
    },
  })) as {
    data?: {
      runJobNow?: {
        run?: {
          id: string;
          jobId: string;
        };
      };
    };
  };
  const launchedRun = payload.data?.runJobNow?.run;
  if (!launchedRun) {
    throw new Error(`Pipeline job "${displayName}" did not return a run payload.`);
  }
  await expect
    .poll(
      async () => {
        const run = await loadJobRun(page, authHeader, launchedRun.jobId, launchedRun.id);
        if (!run) {
          return "waiting";
        }
        const state = run.state.toLowerCase();
        if (state === "failed") {
          throw new Error(
            `Pipeline job "${displayName}" failed${
              run.errorCode ? ` (${run.errorCode})` : ""
            }.`,
          );
        }
        if (state === "cancelled") {
          throw new Error(`Pipeline job "${displayName}" was cancelled.`);
        }
        if (state === "succeeded") {
          return "succeeded";
        }
        return state;
      },
      {
        message: `wait for ${displayName} to finish successfully`,
        timeout: 60_000,
      },
    )
    .toBe("succeeded");
}

async function graphqlWithAuth(
  page: import("@playwright/test").Page,
  authHeader: string,
  payload: {
    query: string;
    variables?: Record<string, unknown>;
  },
) {
  return page.evaluate(
    async ({ authHeader: bearer, payload: graphqlPayload }) => {
      const response = await fetch("/graphql", {
        method: "POST",
        credentials: "include",
        headers: {
          authorization: bearer,
          "content-type": "application/json",
        },
        body: JSON.stringify(graphqlPayload),
      });
      return response.json();
    },
    { authHeader, payload },
  );
}

async function loadJobDefinition(
  page: import("@playwright/test").Page,
  authHeader: string,
  displayName: string,
): Promise<{
  id: string;
  displayName: string;
} | null> {
  const payload = await graphqlWithAuth(page, authHeader, {
    query: `
      query LibrarySmokeJobs {
        jobs(filter: { ownerKind: FIRST_PARTY }, page: { limit: 64, offset: 0 }) {
          nodes {
            id
            displayName
          }
        }
      }
    `,
  });
  const nodes = (payload as {
    data?: {
      jobs?: {
        nodes?: Array<{
          id: string;
          displayName: string;
        }>;
      };
    };
  }).data?.jobs?.nodes;
  return nodes?.find((job) => job.displayName === displayName) ?? null;
}

async function loadJobRun(
  page: import("@playwright/test").Page,
  authHeader: string,
  jobId: string,
  runId: string,
): Promise<{
  id: string;
  state: string;
  errorCode: string | null;
} | null> {
  const payload = await graphqlWithAuth(page, authHeader, {
    query: `
      query LibrarySmokeJobRuns($jobId: String!) {
        jobRuns(filter: { jobId: $jobId }, page: { limit: 8, offset: 0 }) {
          nodes {
            id
            state
            errorCode
          }
        }
      }
    `,
    variables: { jobId },
  });
  const nodes = (payload as {
    data?: {
      jobRuns?: {
        nodes?: Array<{
          id: string;
          state: string;
          errorCode: string | null;
        }>;
      };
    };
  }).data?.jobRuns?.nodes;
  return nodes?.find((run) => run.id === runId) ?? null;
}

async function loadRootSummary(
  page: import("@playwright/test").Page,
  authHeader: string,
  rootName: string,
): Promise<{
  root: { id: string; name: string };
  ingestCounts: { total: number; discovered: number; resolved: number; unavailable: number };
  metadataCounts: { pending: number; complete: number; failed: number };
  probeCounts: { pending: number; ready: number; failed: number };
  seekArtifactCounts: { ready: number; pending: number; failed: number };
} | null> {
  const payload = await graphqlWithAuth(page, authHeader, {
    query: `
      query LibrarySmokeRootSummaries {
        libraryRootPipelineSummaries {
          root {
            id
            name
          }
          ingestCounts {
            total
            discovered
            resolved
            unavailable
          }
          metadataCounts {
            pending
            complete
            failed
          }
          probeCounts {
            pending
            ready
            failed
          }
          seekArtifactCounts {
            ready
            pending
            failed
          }
        }
      }
    `,
  });
  const summaries = (payload as {
    data?: {
      libraryRootPipelineSummaries?: Array<{
        root: { id: string; name: string };
        ingestCounts: {
          total: number;
          discovered: number;
          resolved: number;
          unavailable: number;
        };
        metadataCounts: {
          pending: number;
          complete: number;
          failed: number;
        };
        probeCounts: {
          pending: number;
          ready: number;
          failed: number;
        };
        seekArtifactCounts: {
          ready: number;
          pending: number;
          failed: number;
        };
      }>;
    };
  }).data?.libraryRootPipelineSummaries;
  return summaries?.find((summary) => summary.root.name === rootName) ?? null;
}

function ensureForcedTranscodeFixture(outputPath: string) {
  const ffmpegBinary = process.env.VOLT_MEDIA_FFMPEG_PATH || "ffmpeg";
  const result = spawnSync(
    ffmpegBinary,
    [
      "-y",
      "-f",
      "lavfi",
      "-i",
      "testsrc=size=1280x720:rate=24",
      "-f",
      "lavfi",
      "-i",
      "sine=frequency=880:sample_rate=48000",
      "-t",
      "90",
      "-c:v",
      "libx264",
      "-pix_fmt",
      // A 10-bit source must be normalized before H.264 High/NVENC encoding.
      "yuv420p10le",
      "-preset",
      "veryfast",
      "-c:a",
      "ac3",
      "-b:a",
      "192k",
      outputPath,
    ],
    {
      stdio: "inherit",
    },
  );
  if (result.status !== 0) {
    throw new Error(
      `failed to generate the forced-transcode fixture at ${outputPath} with ${ffmpegBinary}`,
    );
  }
}
