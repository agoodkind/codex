// [ag] Compare clean Cargo builds while retaining only compiler and linker caches.
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { freemem, totalmem } from "node:os";
import { join, resolve } from "node:path";
import { performance } from "node:perf_hooks";
import { readTrace } from "./windows-trace.mjs";

const phase = process.argv[2];
const { TARGET, UNITS, WORKERS, RUNNER_ARCH } = process.env;
const revision = { seed: 101, version: 102, tui: 103 }[phase];
if (!revision || TARGET !== "aarch64-pc-windows-msvc" ||
    !["4", "8", "16"].includes(UNITS) || !["2", "3"].includes(WORKERS) ||
    !["ARM64", "X64"].includes(RUNNER_ARCH)) {
  throw new Error("Check the benchmark phase and Windows matrix inputs.");
}
const stamp = "0.180.0+ag." + revision;
process.env.CODEX_RELEASE_VERSION = stamp;
process.env.STABLE_GIT_COMMIT = revision.toString(16).padStart(40, "0");
const results = resolve("results");
const cache = resolve("thinlto");
const output = join(results, phase);
mkdirSync(results, { recursive: true });
mkdirSync(cache, { recursive: true });
process.chdir("codex-rs");
const execute = (command, ...args) => execFileSync(command, args, { stdio: "inherit" });
const keys = () => new Set(readdirSync(cache).filter(name => name.startsWith("llvmcache-")));
const before = keys();
if (phase === "seed") {
  if (before.size || existsSync("target/" + TARGET + "/release/codex.exe")) {
    throw new Error("Start the benchmark on a clean runner.");
  }
} else {
  if (!before.size) throw new Error("The previous link did not populate the local ThinLTO cache.");
  execute("cargo", "clean");
}
if (phase === "tui") {
  const file = "tui/src/update_prompt.rs";
  const source = readFileSync(file, "utf8");
  const needle = '"Update available".bold()';
  if (!source.includes(needle)) throw new Error("Cannot locate the release update prompt.");
  writeFileSync(file, source.replace(needle, '"Update is ready!".bold()'));
}
const args = ["rustc"];
for (const name of ["codex-cli", "codex-tui"]) {
  if (UNITS !== "4") args.push("--config", "profile.release.package." + name + ".codegen-units=" + UNITS);
}
args.push("--locked", "--target", TARGET, "--release", "--timings",
          "--package", "codex-cli", "--bin", "codex", "--jobs", "4", "--",
          "-Clinker-plugin-lto", "-Clink-arg=/opt:lldlto=3",
          "-Clink-arg=/opt:lldltojobs=" + WORKERS, "-Clink-arg=/lldltocache:" + cache,
          "-Clink-arg=/lldltocachepolicy:prune_interval=0s:cache_size_bytes=2000m",
          "-Clink-arg=--time-trace=" + output + ".json",
          "-Clink-arg=--time-trace-granularity=1000");
console.log("cargo", ...args);
execute("rustc", "-vV");
const start = performance.now();
let peak = 0;
const samples = [];
function sample() {
  const used = totalmem() - freemem();
  peak = Math.max(peak, used);
  samples.push([Math.round(performance.now() - start), used]);
}
sample();
const timer = setInterval(sample, 1000);
let exit;
try {
  const build = spawn("cargo", args, { stdio: "inherit" });
  [exit] = await once(build, "exit");
} finally {
  clearInterval(timer);
  sample();
  writeFileSync(output + "-ram.json", JSON.stringify(samples));
  console.log("Runner peak physical memory in bytes", peak, "of", totalmem());
  execute("sccache", "--stop-server");
}
if (exit !== 0) throw new Error("Cargo failed during " + phase);
const after = keys();
const added = Array.from(after).filter(name => !before.has(name));
const seconds = samples.at(-1)[0] / 1000;
const binary = join("target", TARGET, "release", "codex.exe");
const image = readFileSync(binary);
if (image.readUInt16LE(image.readUInt32LE(60) + 4) !== 0xaa64) {
  throw new Error("Expected a Windows ARM64 executable.");
}
if (RUNNER_ARCH === "ARM64") {
  const version = execFileSync(binary, ["--version"], { encoding: "utf8" }).trim();
  console.log(version);
  if (version !== "codex-cli " + stamp) throw new Error("Unexpected CLI version.");
}
const timings = "target/cargo-timings/cargo-timing.html";
copyFileSync(timings, output + ".html");
const html = readFileSync(timings, "utf8");
const units = JSON.parse(html.split("const UNIT_DATA = ")[1].split("];")[0] + "]");
const tui = units.find(unit => unit.name === "codex-tui" && unit.target === "");
const bin = units.find(unit => unit.name === "codex-cli" && unit.target.includes('"bin"'));
const trace = await readTrace(output + ".json");
const backend = trace.filter(event => event.name === "Thin backend");
const linker = trace.find(event => event.name === "Total COFF link");
const cacheBytes = Array.from(after).reduce((sum, key) => sum + statSync(join(cache, key)).size, 0);
const summary = { phase, host: RUNNER_ARCH, units: UNITS, workers: WORKERS,
  seconds, peak, total: totalmem(), tui: tui.duration, bin: bin.duration,
  link: linker.dur / 1e6, backend: backend.length,
  before: before.size, after: after.size, added: added.length,
  removed: before.size + added.length - after.size, cacheBytes, binaryBytes: image.length };
console.log("RESULT " + JSON.stringify(summary));
writeFileSync(output + "-summary.json", JSON.stringify(summary));
if (phase !== "seed") {
  for (const event of backend) console.log("REDONE", event.dur / 1e6, event.args?.detail);
}
