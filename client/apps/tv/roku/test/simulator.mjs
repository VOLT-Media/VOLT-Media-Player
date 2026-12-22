// Runs the app in brs-node, a simulator of Roku's language and screens, and works it like a person
// with a remote. It has no video player, so this file stands in for one: it fetches what the app
// asks to play with the headers the app gives, as a Roku would, and moves the position along.
import { cpSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const brs = require("brs-node");
export const app = fileURLToPath(new URL("../app", import.meta.url));
const { DataType, MediaEvent } = brs;
const keys = { back: 0, up: 2, down: 3, left: 4, right: 5, ok: 6, replay: 7, rewind: 8, forward: 9, options: 10, play: 13 };
export const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

export const device = {
    ...brs.DefaultDeviceInfo, friendlyName: "Living room", deviceModel: "4850X", firmwareVersion: "5F1.04E03321A", displayMode: "1080p",
    localIps: ["eth1,127.0.0.1"], audioCodecs: ["mp3", "aac", "ac3", "wav"],
    videoFormats: new Map([["codecs", ["mpeg4 avc", "hevc"]], ["containers", ["mp4", "mkv", "hls"]]]),
};

export class Roku {
    screen = { texts: [], focus: "" };
    frame = undefined;
    player = undefined;
    log = [];
    registry = new Map();
    speed = 1;

    constructor(options = {}) { Object.assign(this, options); }

    async start() {
        this.closed = false;
        this.folder = mkdtempSync(join(tmpdir(), "volt-roku-"));
        cpSync(app, this.folder, { recursive: true });
        copyFileSync(new URL("spy.brs", import.meta.url), join(this.folder, "source/main.brs"));
        this.change?.(this.folder);
        this.memory = new Int32Array(new SharedArrayBuffer(4 * (brs.DataBufferIndex + brs.DataBufferSize)));
        this.memory.fill(-1);
        brs.subscribeHost("tests", (event, data) => this.hear(event, data));
        const payload = await brs.createPayloadFromFiles([], { ...device, registry: this.registry, ...this.device }, undefined, this.folder);
        payload.extensions = [brs.SupportedExtension.SceneGraph];
        payload.device.extensions = new Map([[brs.SupportedExtension.SceneGraph, "brs-sg.node.js"]]);
        this.running = brs.executeApp(payload, { sharedBuffer: this.memory.buffer }).then(result => { this.closed = true; this.result = result; });
    }

    async stop() {
        this.stopPlayer();
        if (!this.closed) await brs.terminateApp();
        await this.running;
        brs.unsubscribeHost("tests");
        rmSync(this.folder, { recursive: true, force: true });
    }

    hear(event, data) {
        if (event === "frame") this.frame = data;
        else if (event === "registry") this.registry = new Map(data.current);
        else if (event === "message" && typeof data === "string") {
            if (data.startsWith("print,SPY {")) this.screen = JSON.parse(data.slice(10));
            else if (data.startsWith("video,")) this.command(...data.slice(6).split(","));
            else if (/^(print|error|warning|stderr)/.test(data) && !data.startsWith("print,SPY")) this.note(data);
        } else if (["error", "warning", "stderr", "stdout"].includes(event)) this.note(`${event}: ${data}`);
    }

    note(text) {
        this.log.push(text.trimEnd());
        if (process.env.VERBOSE) console.log(text.trimEnd());
    }

    // The remote ------------------------------------------------------------------------------

    async press(...names) {
        for (const name of names) {
            // "type:a" is an "a" typed on Roku's phone app.
            const code = name.startsWith("type:") ? name.codePointAt(5) : keys[name];
            await this.send(code, 0);
            await sleep(40);
            await this.send(code, 100);
            await sleep(name.startsWith("type:") ? 60 : 260);
        }
    }

    async type(text) { await this.press(...[...text].map(letter => `type:${letter}`)); }

    async send(code, released) {
        // The app takes keys out one at a time.
        for (let wait = 0; Atomics.load(this.memory, DataType.KEY) >= 0; wait += 1) {
            if (wait > 1000 || this.closed) throw new Error(`The app takes no keys any more. On screen:\n${this.text}`);
            await sleep(10);
        }
        Atomics.store(this.memory, DataType.RID, brs.RemoteType.SIM);
        Atomics.store(this.memory, DataType.MOD, released);
        Atomics.store(this.memory, DataType.KEY, code + released);
    }

    get text() { return this.screen.texts.join("\n"); }

    /** Waits until a text is on screen, or a function of the screen is true. */
    async see(wanted, seconds = 15) {
        const until = Date.now() + seconds * 1000;
        const matches = () => typeof wanted === "function" ? wanted(this.screen) : wanted instanceof RegExp ? wanted.test(this.text) : this.text.includes(wanted);
        while (!matches()) {
            if (Date.now() > until || this.closed) {
                throw new Error(`Never saw ${wanted}. On screen (focus on ${this.screen.focus}):\n${this.text}\n${JSON.stringify(this.screen.video ?? "")}\n--- log\n${this.log.slice(-15).join("\n")}`);
            }
            await sleep(50);
        }
        await sleep(200);
    }

    /** Goes through a row of buttons until the wanted one has the remote. */
    async reach(text, key = "right", most = 12) {
        for (let tries = 0; !new RegExp(`^> (\\* )?${text}`, "m").test(this.text); tries += 1) {
            if (tries === most) throw new Error(`Never reached ${text}. On screen:\n${this.text}`);
            await this.press(key);
        }
    }

    async picture(path) {
        await sleep(500);
        const { createCanvas } = createRequire(require.resolve("brs-node"))("canvas");
        const canvas = createCanvas(this.frame.width, this.frame.height);
        canvas.getContext("2d").putImageData(this.frame, 0, 0);
        mkdirSync(join(path, ".."), { recursive: true });
        writeFileSync(path, canvas.toBuffer("image/png"));
    }

    // The player ------------------------------------------------------------------------------

    async command(name, value) {
        if (name === "play") {
            this.stopPlayer();
            const player = this.player = { position: 0, paused: false, fetched: [] };
            // Every stream has an address of its own, so a new address means the new video is there.
            while (!this.screen.video?.content || this.screen.video.content.url === this.played) await sleep(20);
            player.content = this.screen.video.content;
            this.played = player.content.url;
            player.position = player.content.start * 1000;
            try {
                await this.open(player);
            } catch (error) {
                this.note(`player: ${error.message}`);
                player.failed = error.message;
            }
            if (this.player !== player) return;
            if (player.failed) return this.tell(MediaEvent.Failed);
            player.position = player.pendingSeek ?? player.position;
            Atomics.store(this.memory, DataType.VSE, 0);
            Atomics.store(this.memory, DataType.VDR, Math.round(player.duration / 1000));
            Atomics.store(this.memory, DataType.VPS, Math.round(player.position / 1000));
            this.tell(MediaEvent.StartStream);
            player.clock = setInterval(() => {
                if (player.paused) return;
                player.position = Math.min(player.duration, player.position + 250 * this.speed);
                Atomics.store(this.memory, DataType.VPS, Math.round(player.position / 1000));
                if (player.position >= player.duration || player.breakAt < player.position) {
                    clearInterval(player.clock);
                    this.tell(player.breakAt < player.position ? MediaEvent.Failed : MediaEvent.Finished);
                }
            }, 250);
        } else if (name === "stop") {
            this.stopPlayer();
            this.tell(MediaEvent.Partial);
        }
        else if (name === "pause" && this.player) { this.player.paused = true; this.tell(MediaEvent.Paused); }
        else if (name === "resume" && this.player) { this.player.paused = false; this.tell(MediaEvent.Resumed); }
        else if (name === "seek" && this.player) {
            const position = Number(value);
            if (this.player.paused) this.command("resume"); // As on a Roku, where a jump also ends a pause.
            if (this.player.clock) { this.player.position = position; Atomics.store(this.memory, DataType.VPS, Math.round(position / 1000)); } else this.player.pendingSeek = position;
        }
    }

    tell(event) { Atomics.store(this.memory, DataType.VDX, 0); Atomics.store(this.memory, DataType.VDO, event); }

    stopPlayer() {
        if (this.player) clearInterval(this.player.clock);
        this.player = undefined;
    }

    async open(player) {
        const { content } = player;
        const headers = Object.fromEntries((content.headers ?? []).map(line => { const at = line.indexOf(":"); return [line.slice(0, at), line.slice(at + 1)]; }));
        const get = async (url, extra) => {
            const response = await fetch(url, { headers: { ...headers, ...extra } });
            if (!response.ok) throw new Error(`${response.status} for ${url}`);
            player.fetched.push(`${response.headers.get("content-type")} ${url}`);
            return response;
        };
        const { url } = content;
        if (content.format !== "hls") {
            if (this.breakFiles) throw new Error("this file won't play");
            await (await get(url, { Range: "bytes=0-1023" })).arrayBuffer();
            player.duration = this.fileDuration ?? 60000;
            return;
        }
        const master = await (await get(url)).text();
        const variant = new URL(master.split("\n").find(line => line && !line.startsWith("#")), url);
        const list = await (await get(variant)).text();
        player.duration = Math.round([...list.matchAll(/#EXTINF:([\d.]+)/g)].reduce((sum, match) => sum + Number(match[1]), 0) * 1000);
        const segment = new URL(list.split("\n").find(line => line && !line.startsWith("#")), variant);
        player.segment = Buffer.from(await (await get(segment)).arrayBuffer());
    }
}
