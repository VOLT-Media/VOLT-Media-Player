// Makes a second copy of the shared Rust client that only uses the first version
// of WebAssembly, which is all that Chromium 68 to 95 can be relied on to run.
//
// Rust's own standard library is compiled for newer browsers, so compiler flags
// alone cannot do this. wasm-bindgen is told the module has no reference types,
// and binaryen then replaces the remaining newer instructions.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { transform } from "esbuild";

const name = "volt_client_wasm";

function run(command, args) {
  const result = spawnSync(command, args, { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" });
  if (result.status !== 0) throw new Error(`${command} failed${result.error ? `: ${result.error.message}` : ""}`);
  return result.stdout.trim();
}

/** Removes a module's note of which features it uses; the code is unchanged. */
export function withoutFeatureNote(bytes) {
  const parts = [bytes.subarray(0, 8)];
  const unsigned = at => {
    for (let value = 0, shift = 0; ; shift += 7) {
      const byte = bytes[at++];
      value += (byte & 127) * 2 ** shift;
      if (byte < 128) return [value, at];
    }
  };
  for (let offset = 8; offset < bytes.length;) {
    const start = offset, [length, content] = unsigned(offset + 1), end = content + length;
    if (end > bytes.length) throw new Error("A WebAssembly section extends beyond the module");
    let note = false;
    if (bytes[start] === 0) {
      const [size, label] = unsigned(content);
      note = Buffer.from(bytes.subarray(label, label + size)).toString() === "target_features";
    }
    if (!note) parts.push(bytes.subarray(start, end));
    offset = end;
  }
  return Buffer.concat(parts);
}

/** wasm-pack has already installed the right version; the version must match the crate exactly. */
function findWasmBindgen(version) {
  const program = process.platform === "win32" ? "wasm-bindgen.exe" : "wasm-bindgen";
  const cache = process.env.WASM_PACK_CACHE ?? join(process.platform === "win32" ? process.env.LOCALAPPDATA ?? "" :
    process.platform === "darwin" ? join(homedir(), "Library/Caches") : process.env.XDG_CACHE_HOME ?? join(homedir(), ".cache"), ".wasm-pack");
  const candidates = existsSync(cache) ? readdirSync(cache).filter(entry => entry.startsWith("wasm-bindgen")).map(entry => join(cache, entry, program)).filter(existsSync) : [];
  const found = [program, ...candidates].find(candidate => {
    const result = spawnSync(candidate, ["--version"], { encoding: "utf8" });
    return result.status === 0 && result.stdout.trim().split(" ")[1] === version;
  });
  if (!found) throw new Error(`wasm-bindgen ${version} was not found. Run "npm run build:wasm" first.`);
  return found;
}

export async function lowerWasm({ repository, output }) {
  const lock = readFileSync(join(repository, "Cargo.lock"), "utf8");
  const version = /name = "wasm-bindgen"\r?\nversion = "([^"]+)"/.exec(lock)?.[1];
  const target = process.env.CARGO_TARGET_DIR ??
    JSON.parse(run("cargo", ["metadata", "--no-deps", "--format-version", "1", "--manifest-path", join(repository, "Cargo.toml")])).target_directory;
  const compiled = join(target, "wasm32-unknown-unknown/release", `${name}.wasm`);
  if (!existsSync(compiled)) throw new Error(`Build the shared client first with "npm run build:wasm": ${compiled} is missing.`);

  rmSync(output, { recursive: true, force: true });
  mkdirSync(output, { recursive: true });
  const module = join(output, `${name}.wasm`), bound = join(output, `${name}_bg.wasm`), script = join(output, `${name}.js`);
  writeFileSync(module, withoutFeatureNote(readFileSync(compiled)));
  run(findWasmBindgen(version), [module, "--out-dir", output, "--target", "web"]);
  rmSync(module);

  const optimizer = join(repository, "client/apps/web/node_modules/binaryen/bin/wasm-opt");
  const lowered = `${bound}.lowered`;
  run(process.execPath, [optimizer, bound, "-o", lowered,
    "--mvp-features", "--enable-mutable-globals", "--enable-sign-ext", "--enable-nontrapping-float-to-int",
    "--enable-bulk-memory", "--enable-bulk-memory-opt", "--enable-multivalue", "--enable-reference-types",
    "--signext-lowering", "--llvm-nontrapping-fptoint-lowering", "--llvm-memory-copy-fill-lowering", "--remove-unused-module-elements"]);
  // Reading it back with nothing newer allowed fails the build if anything was missed.
  run(process.execPath, [optimizer, lowered, "-o", bound, "--mvp-features", "--strip-debug"]);
  rmSync(lowered);

  const { code } = await transform(readFileSync(script, "utf8"), { target: "chrome68", format: "esm" });
  writeFileSync(script, code);
}
