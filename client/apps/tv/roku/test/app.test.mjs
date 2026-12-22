// The whole app against a real VOLT server, from finding it to signing out. The steps follow each
// other, as they do for a person.
//
//   VOLT_BINARY=<volt program> npm test     starts a server with a small library
//   VOLT_TEST_PORT=7199 npm test            uses a running client/apps/tv/appletv/tools/test_server.py
//
// Set PICTURES=<folder> to keep pictures of the screens, and VERBOSE=1 to see what the app prints.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test as step } from "node:test";
import { fileURLToPath } from "node:url";
import { Roku, sleep } from "./simulator.mjs";

const port = Number(process.env.VOLT_TEST_PORT ?? 7199);
const helper = `http://127.0.0.1:${port + 1}`;
const roku = new Roku();
let server, folder, stuck;

/** One step. After a failure the rest is skipped, as it starts from where the step before ended. */
const test = (name, body) => step(name, async context => {
    if (stuck) return context.skip("An earlier step failed.");
    stuck = true;
    await body(context);
    stuck = false;
});

const phone = async (path, method = "POST") => {
    const response = await fetch(helper + path, { method });
    const answer = await response.json();
    assert.ok(response.ok, JSON.stringify(answer));
    return answer;
};
const sessions = async () => (await phone("/sessions", "GET")).activePlaybackSessions.map(entry => entry.session);
const picture = async name => { if (process.env.PICTURES) await roku.picture(join(process.env.PICTURES, `${name}.png`)); };
const playing = after => screen => screen.video?.state === "playing" && screen.video.position >= after;
/** Opens a title in a grid of titles. */
const pick = async name => {
    while (roku.screen.focus !== "MarkupGrid") await roku.press("down");
    const cards = roku.screen.texts.filter(text => text.startsWith("- "));
    const wanted = cards.findIndex(text => text.startsWith(`- ${name}`));
    assert.notEqual(wanted, -1, `${name} is on screen`);
    for (let tries = 0; roku.screen.at[1] !== wanted; tries += 1) {
        assert.ok(tries < 40, `${name} can be reached`);
        const away = wanted - roku.screen.at[1];
        await roku.press(away >= 7 ? "down" : away <= -7 ? "up" : away > 0 ? "right" : "left");
    }
    await roku.press("ok");
};
const streaming = screen => roku.player?.clock && roku.player.segment && screen.video?.state === "playing" && !screen.texts.includes("Getting it ready…");
const lit = text => new RegExp(`^> (\\* )?${text}`, "m");
/** Goes to one of the names along the top, and into what it shows. */
const open = async (name, expected) => {
    while (roku.screen.focus !== "ButtonRow" || !/^> \* ?(Home|Films|Shows|My List|Search|Settings)$/m.test(roku.text)) await roku.press("up");
    for (let left = 0; left < 6; left += 1) await roku.press("left");
    await roku.reach(name);
    await roku.see(expected);
};
/** Types into Roku's keyboard, and presses the button below its four rows. */
const enter = async text => {
    await roku.see(/^StandardKeyboardDialog: $/m);
    await roku.type(text);
    await roku.see(`StandardKeyboardDialog: ${text}`);
    await roku.press("down", "down", "down", "down", "ok");
};
const signInWithCode = async () => {
    await roku.see("Waiting for approval…");
    const code = roku.screen.texts.filter(text => /^\d$/.test(text)).join("");
    assert.match(code, /^\d{6}$/);
    await picture("sign-in");
    await phone(`/approve?code=${code}`);
};

before(async () => {
    if (!process.env.VOLT_TEST_PORT) {
        folder = mkdtempSync(join(tmpdir(), "volt-roku-server-"));
        const script = fileURLToPath(new URL("../../appletv/tools/test_server.py", import.meta.url));
        server = spawn("python3", [script, process.env.VOLT_BINARY ?? "target/debug/volt", folder, "--port", String(port)], { stdio: ["ignore", "pipe", "inherit"] });
        await new Promise((resolve, reject) => {
            server.stdout.on("data", data => { if (String(data).includes("ready")) resolve(); });
            server.on("exit", code => reject(new Error(`The test server stopped (${code}).`)));
        });
    }
    // Files that play as they are have no length the simulator can read.
    roku.fileDuration = 120_000;
    await roku.start();
});

after(async () => {
    await roku.stop();
    if (server) {
        server.removeAllListeners("exit");
        const stopped = new Promise(resolve => server.on("exit", resolve));
        server.kill();
        await stopped;
        rmSync(folder, { recursive: true, force: true });
    }
});

test("a server is chosen by typing its address", async () => {
    await roku.see(lit("Type an address"));
    await picture("choose-server");
    await roku.press("ok");
    await enter("a b");
    await roku.see("Enter your server’s address");
    await roku.press("ok");
    await roku.see("StandardKeyboardDialog: a b");
    await roku.press("down", "down", "ok", "ok", "ok", "up", "up"); // The key that erases.
    await enter(`localhost:${port}`);
});

test("a phone signs the Roku in with a code", async () => {
    await signInWithCode();
    await roku.see("# New in Films");
    await roku.see("- Night Train");
    await picture("home");
});

test("a film plays as it is, and resumes where it was left", async () => {
    await open("Films", "11 titles");
    await picture("films");
    await roku.press("down", "ok");
    await roku.see(lit("Play"));
    assert.match(roku.text, /Direct Film\n2020 {2}· {2}2 min/);
    await roku.press("ok");
    await roku.see(playing(1));
    assert.equal(roku.player.content.format, "mp4");
    assert.match(roku.player.fetched[0], /^video\/mp4 .*\/file$/);
    await roku.press("play");
    await roku.see(screen => screen.video.state === "paused");
    await sleep(500);
    assert.equal((await sessions())[0].isPaused, true);
    roku.command("seek", 70_000);
    await roku.see(playing(71));
    await roku.press("back");
    await roku.see(lit("Resume"));
    await picture("title");
    await roku.press("ok");
    await roku.see(playing(70));
    assert.ok(roku.player.content.start >= 70, "starts where it was left");
    await roku.press("back");
    await roku.see(lit("Resume"));
    await roku.press("back");
    await open("Home", "# Continue watching");
    assert.match(roku.text, /# Continue watching\n- Direct Film \(\d+%\)/);
});

test("sound, subtitles and quality can be changed while a film plays", async () => {
    await open("Films", "11 titles");
    await pick("Streamed Film");
    await roku.see("Streamed Film");
    await roku.see(lit("Play"));
    await roku.press("ok");
    await roku.see(playing(1));
    assert.equal(roku.player.content.format, "mkv");
    await roku.press("down");
    await roku.see(lit("Sound: English"));
    await picture("options");
    await roku.reach("Subtitles", "down");
    await roku.press("ok");
    await roku.reach("English", "down");
    await roku.press("ok");
    await roku.see(/Line \d+ of the test/);
    await picture("subtitles");
    await roku.press("down", "ok");
    await roku.reach("French", "down");
    await roku.press("ok");
    await roku.see(streaming, 40);
    assert.ok(roku.player.content.start >= 1, "carries on from the same place");
    assert.match(roku.player.fetched.at(-1), /^video\/mp2t /, "Roku can't play sound and picture together in MP4 pieces");
    assert.equal(roku.player.segment[0], 0x47);
    assert.equal(Math.round(roku.player.duration / 1000), 60, "the stream covers the whole film");
    await roku.see(/Line \d+ of the test/);
    await roku.press("down");
    await roku.reach("Quality", "down");
    await roku.press("ok");
    await roku.reach("480p", "down");
    await roku.press("ok");
    await roku.see("Getting it ready…");
    await roku.see(streaming, 40);
    let active;
    for (let wait = 0; !active && wait < 20; wait += 1) {
        await sleep(250);
        active = (await sessions()).find(entry => entry.state === "ACTIVE");
    }
    assert.equal(active?.selectedMethod, "HLS_TRANSCODE");
    await roku.press("back");
    await roku.see("Add to My List");
    await roku.press("back");
});

test("a file the Roku can't play is converted instead", async () => {
    await open("Settings", "Highest picture quality");
    await picture("settings");
    await roku.press("down");
    await roku.reach("Automatic", "left");
    await roku.press("ok");
    await roku.see(lit("\\* Automatic"));
    await open("Films", "11 titles");
    await pick("Direct Film");
    await roku.see(lit("(Resume|Play)"));
    roku.breakFiles = true;
    await roku.press("ok");
    await roku.see(streaming, 40);
    roku.breakFiles = false;
});

test("the owner of the server can stop a film", async () => {
    await phone("/stop?message=Bedtime");
    await roku.press("play"); // A pause is reported at once.
    await roku.see("The person who runs this server stopped it and said: “Bedtime”");
    await picture("stopped");
    await roku.reach("Go back");
    await roku.press("ok");
    await roku.see("Mark as watched");
    await roku.press("back");
});

test("a show plays on from episode to episode", async () => {
    await open("Shows", "1 title");
    await roku.press("down", "ok");
    await roku.see("- 3.  Part 3");
    await roku.see(lit("Play"));
    await roku.press("down");
    await picture("show");
    await roku.press("ok");
    await roku.see(playing(1));
    assert.match(roku.screen.video.content.secondTitle, /^Episode 1 .* Part 1$/);
    await roku.see(lit("Skip intro"));
    await picture("skip-intro");
    await roku.press("ok");
    await roku.see(playing(20));
    assert.doesNotMatch(roku.text, /Skip intro/);
    roku.fileDuration = 40_000;
    roku.player.duration = 40_000;
    roku.command("seek", 38_000);
    await roku.see(/Up next in \d+ s/);
    await picture("up-next");
    await roku.press("ok");
    await roku.see(screen => playing(0)(screen) && screen.video.content.secondTitle.endsWith("Part 2"));
    await roku.press("back");
    await roku.see("- 1.  Part 1 (watched)");
    await roku.press("back");
});

test("My List keeps what people add, and search finds titles", async () => {
    await open("My List", "Save something for later");
    await open("Search", "DynamicMiniKeyboard: ");
    await roku.press("down");
    await roku.type("extra film 03");
    await roku.see(screen => screen.texts.filter(text => text.startsWith("- ")).length === 1);
    assert.match(roku.text, /- Extra Film 03/);
    await picture("search");
    while (roku.screen.focus !== "MarkupGrid") await roku.press("right");
    await roku.press("ok");
    await roku.see(lit("Play"));
    await roku.reach("Add to My List");
    await roku.press("ok");
    await roku.see(lit("Remove from My List"));
    await roku.press("back", "back");
    await open("My List", "- Extra Film 03");
});

test("the sign-in is kept, and people can sign out and in with a password", async () => {
    await roku.stop();
    await roku.start();
    await roku.see(/\* Home/);
    await open("Settings", "Signed in as Sofa");
    await roku.press("down", "down");
    await roku.reach("Sign out");
    await roku.press("ok");
    await roku.see(lit("Use username and password"));
    await roku.press("ok");
    await enter("sofa");
    await roku.see(/^Password$/m);
    await enter("wrong-password");
    await roku.see("That username and password don’t match.");
    await roku.press("ok");
    await roku.see("StandardKeyboardDialog: sofa");
    await roku.press("down", "down", "down", "down", "ok");
    await roku.see(/^Password$/m);
    await enter("apple-tv-test");
    await roku.see(/\* Home/);
    assert.equal(roku.screen.texts.filter(text => text.includes("password")).length, 0);
});

test("Back leaves the app from Home", async () => {
    await roku.press("back");
    await roku.see(lit("\\* Home"));
    await roku.press("back");
    for (let wait = 0; !roku.closed && wait < 50; wait += 1) await sleep(100);
    assert.ok(roku.closed);
});

test("servers in the home network are found", async () => {
    await roku.stop();
    // The Roku asks every address beside its own, so it gets another one than the server.
    const volt = createServer((_, response) => response.setHeader("Content-Type", "application/json").end('{"product":"volt"}'));
    await new Promise((resolve, reject) => volt.on("error", reject).listen(7070, "127.0.0.1", resolve));
    const newcomer = new Roku({
        device: { localIps: ["eth1,127.0.0.9"] },
        // Test computers aren't always in a home network, so here the computer itself counts as one.
        change: folder => {
            const path = join(folder, "components/shared/addresses.brs"), before = readFileSync(path, "utf8");
            const after = before.replace("ip[0] = 10 or", "ip[0] = 127 or");
            assert.notEqual(after, before);
            writeFileSync(path, after);
        },
    });
    try {
        await newcomer.start();
        await newcomer.see(lit("127\\.0\\.0\\.1"), 30);
        await newcomer.stop();
    } finally { volt.close(); }
});
