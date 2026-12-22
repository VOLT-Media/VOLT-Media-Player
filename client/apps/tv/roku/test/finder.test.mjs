// The search for servers. It has a file of its own because the simulator keeps the sign-in of an
// app that ran before in the same process.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { test } from "node:test";
import { Roku } from "./simulator.mjs";

test("servers in the home network are found", async () => {
    const volt = createServer((_, response) => response.setHeader("Content-Type", "application/json").end('{"product":"volt"}'));
    await new Promise((resolve, reject) => volt.on("error", reject).listen(7070, "127.0.0.1", resolve));
    const roku = new Roku({
        // The Roku asks every address beside its own, so it gets another one than the server.
        device: { localIps: ["eth1,127.0.0.9"] },
        // Test computers aren't always in a home network, so here the computer itself counts as one.
        change: folder => {
            const path = join(folder, "components/shared/addresses.brs"), before = readFileSync(path, "utf8");
            const after = before.replace("ip[0] = 10 or", "ip[0] = 127 or");
            assert.notEqual(after, before);
            writeFileSync(path, after);
        },
    });
    await roku.start();
    try {
        await roku.see(/^> (\* )?127\.0\.0\.1$/m, 30);
    } finally {
        await roku.stop();
        volt.close();
    }
});
