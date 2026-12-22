// Writes an LG app package: an "ar" archive with two gzipped tar archives inside, laid out
// the way LG's own ares-package does it. LG packages are not signed.
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, sep } from "node:path";
import { gzipSync } from "node:zlib";

const DIRECTORY = "5", FILE = "0";

function tar(entries, time) {
  const blocks = entries.flatMap(({ name, data }) => {
    // LG's installer reads only the oldest kind of tar, without room for long or accented names.
    if (!/^[\x20-\x7e]{1,100}$/.test(name)) throw new Error(`An LG package cannot hold a file with this name: ${name}`);
    const header = Buffer.alloc(512), octal = (value, length) => value.toString(8).padStart(length - 2, "0") + " \0";
    header.write(name, 0);
    header.write(octal(data ? 0o644 : 0o777, 8) + octal(0, 8) + octal(0, 8) + octal(data?.length ?? 0, 12) + octal(time, 12), 100);
    header.write(" ".repeat(8) + (data ? FILE : DIRECTORY), 148);
    header.write("ustar\0" + "00", 257);
    header.write(octal(header.reduce((sum, byte) => sum + byte, 0), 8), 148);
    return data ? [header, data, Buffer.alloc(-data.length & 511)] : [header];
  });
  return gzipSync(Buffer.concat([...blocks, Buffer.alloc(1024)]));
}

function ar(files, time) {
  return Buffer.concat([Buffer.from("!<arch>\n"), ...files.flatMap(([name, data]) => [
    Buffer.from(name.padEnd(16) + String(time).padEnd(12) + "0     0     100644  " + String(data.length).padEnd(10) + "`\n"),
    data, Buffer.from(data.length % 2 ? "\n" : ""),
  ])]);
}

/** Packs the app in `folder` into `output` and returns the name of the new package. */
export function writeIpk(folder, output) {
  const { id, version } = JSON.parse(readFileSync(join(folder, "appinfo.json"), "utf8"));
  if (!/^[a-z0-9.+-]+$/.test(id) || !/^\d+\.\d+\.\d+$/.test(version)) throw new Error("appinfo.json needs an id and a version that LG accepts.");
  const app = `usr/palm/applications/${id}/`, about = `usr/palm/packages/${id}/`;
  const entries = ["usr/", "usr/palm/", "usr/palm/applications/", app, "usr/palm/packages/", about].map(name => ({ name }));
  entries.push({ name: `${about}packageinfo.json`, data: Buffer.from(JSON.stringify({ id, version, app: id }, null, 2) + "\n") });
  // Sorted, so that every folder comes before what is in it.
  for (const name of readdirSync(folder, { recursive: true }).sort()) {
    const path = join(folder, name), inside = app + name.split(sep).join("/");
    entries.push(statSync(path).isDirectory() ? { name: `${inside}/` } : { name: inside, data: readFileSync(path) });
  }
  // LG counts 4096 bytes for every folder, the one around them all included.
  const control = [
    `Package: ${id}`, `Version: ${version}`, "Section: misc", "Priority: optional", "Architecture: all",
    `Installed-Size: ${entries.reduce((sum, { data }) => sum + (data?.length ?? 4096), 4096)}`,
    "Maintainer: N/A <nobody@example.com>", "Description: This is a webOS application.",
    "webOS-Package-Format-Version: 2", "webOS-Packager-Version: x.y.x", "",
  ].join("\n");
  const time = Math.floor(Date.now() / 1000), name = `${id}_${version}_all.ipk`;
  writeFileSync(join(output, name), ar([
    ["debian-binary", Buffer.from("2.0\n")],
    ["control.tar.gz", tar([{ name: "control", data: Buffer.from(control) }], time)],
    ["data.tar.gz", tar(entries, time)],
  ], time));
  return name;
}
