import base from "/home/user/VOLT-Media-Player/client/apps/web/playwright.config";
const c: any = { ...base, testDir: "/home/user/VOLT-Media-Player/client/apps/web/e2e", outputDir: "/tmp/pw-out", retries: 0 };
c.webServer = { ...(base as any).webServer, cwd: "/home/user/VOLT-Media-Player/client/apps/web" };
c.projects = base.projects!.map((p: any) => ({ ...p, use: { ...p.use, launchOptions: { ...p.use.launchOptions, executablePath: "/opt/pw-browsers/chromium" } } }));
export default c;
