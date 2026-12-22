// Packages the app for a Roku in developer mode: node build.mjs --output <new folder>
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { zipSync } from "fflate";

const here = dirname(fileURLToPath(import.meta.url)), repository = resolve(here, "../../../..");

const [flag, output, ...rest] = process.argv.slice(2);
if (flag !== "--output" || !output || rest.length) throw new Error("Usage: node build.mjs --output <new folder>");
if (existsSync(output)) throw new Error("Choose a new output folder. Existing files are not overwritten.");

const version = /\[workspace\.package\][^[]*?\bversion\s*=\s*"(\d+\.\d+\.\d+)/.exec(readFileSync(join(repository, "Cargo.toml"), "utf8"))?.[1];
if (!version) throw new Error("Cargo.toml has no workspace version.");

const files = {};
for (const name of readdirSync(join(here, "app"), { recursive: true })) {
    const path = join(here, "app", name);
    // Pictures are packed already.
    if (statSync(path).isFile()) files[relative(join(here, "app"), path).split(sep).join("/")] = [readFileSync(path), { level: name.endsWith(".png") ? 0 : 9 }];
}
for (const licence of readdirSync(repository).filter(name => name.startsWith("LICENSE"))) files[licence] = readFileSync(join(repository, licence));

const [major, minor, build] = version.split(".");
const manifest = readFileSync(join(here, "app/manifest"), "utf8");
const versioned = manifest.replace(/^major_version=0$/m, `major_version=${major}`).replace(/^minor_version=0$/m, `minor_version=${minor}`).replace(/^build_version=0+$/m, `build_version=${build}`);
files.manifest = Buffer.from(versioned);

mkdirSync(output, { recursive: true });
const path = join(resolve(output), `VOLT-Roku-${version}.zip`);
writeFileSync(path, zipSync(files));
console.log(`Built ${path}`);
