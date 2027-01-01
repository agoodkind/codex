import { statSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import type { CodexLauncher, CodexOptions } from "./codexOptions";

const CODEX_NPM_NAME = "@openai/codex";

const PLATFORM_PACKAGE_BY_TARGET: Record<string, string> = {
  "x86_64-unknown-linux-musl": "@openai/codex-linux-x64",
  "aarch64-unknown-linux-musl": "@openai/codex-linux-arm64",
  "x86_64-apple-darwin": "@openai/codex-darwin-x64",
  "aarch64-apple-darwin": "@openai/codex-darwin-arm64",
  "x86_64-pc-windows-msvc": "@openai/codex-win32-x64",
  "aarch64-pc-windows-msvc": "@openai/codex-win32-arm64",
};

const moduleRequire = createRequire(import.meta.url);

type CodexPathResolution = {
  executablePath: string;
  pathDirs: string[];
};

function findCodexPath(): CodexPathResolution {
  const { platform, arch } = process;

  let targetTriple = null;
  switch (platform) {
    case "linux":
    case "android":
      switch (arch) {
        case "x64":
          targetTriple = "x86_64-unknown-linux-musl";
          break;
        case "arm64":
          targetTriple = "aarch64-unknown-linux-musl";
          break;
        default:
          break;
      }
      break;
    case "darwin":
      switch (arch) {
        case "x64":
          targetTriple = "x86_64-apple-darwin";
          break;
        case "arm64":
          targetTriple = "aarch64-apple-darwin";
          break;
        default:
          break;
      }
      break;
    case "win32":
      switch (arch) {
        case "x64":
          targetTriple = "x86_64-pc-windows-msvc";
          break;
        case "arm64":
          targetTriple = "aarch64-pc-windows-msvc";
          break;
        default:
          break;
      }
      break;
    default:
      break;
  }

  if (!targetTriple) {
    throw new Error(`Unsupported platform: ${platform} (${arch})`);
  }

  const platformPackage = PLATFORM_PACKAGE_BY_TARGET[targetTriple];
  if (!platformPackage) {
    throw new Error(`Unsupported target triple: ${targetTriple}`);
  }

  let vendorRoot: string;
  try {
    const codexPackageJsonPath = moduleRequire.resolve(`${CODEX_NPM_NAME}/package.json`);
    const codexRequire = createRequire(codexPackageJsonPath);
    const platformPackageJsonPath = codexRequire.resolve(`${platformPackage}/package.json`);
    vendorRoot = path.join(path.dirname(platformPackageJsonPath), "vendor");
  } catch {
    throw new Error(
      `Unable to locate Codex CLI binaries. Ensure ${CODEX_NPM_NAME} is installed with optional dependencies.`,
    );
  }

  const codexBinaryName = process.platform === "win32" ? "codex.exe" : "codex";
  const nativePackage = resolveNativePackage(vendorRoot, targetTriple, codexBinaryName);
  if (!nativePackage) {
    throw new Error(
      `Unable to locate Codex CLI binaries for ${targetTriple}. Ensure ${CODEX_NPM_NAME} is installed with optional dependencies.`,
    );
  }

  return nativePackage;
}

export function resolveNativePackage(
  vendorRoot: string,
  targetTriple: string,
  codexBinaryName: string,
): CodexPathResolution | null {
  const packageRoot = path.join(vendorRoot, targetTriple);
  const packageBinaryPath = path.join(packageRoot, "bin", codexBinaryName);
  if (isFile(packageBinaryPath) && isFile(path.join(packageRoot, "codex-package.json"))) {
    return {
      executablePath: packageBinaryPath,
      pathDirs: existingDirs(path.join(packageRoot, "codex-path")),
    };
  }

  const legacyBinaryPath = path.join(packageRoot, "codex", codexBinaryName);
  if (isFile(legacyBinaryPath)) {
    return {
      executablePath: legacyBinaryPath,
      pathDirs: existingDirs(path.join(packageRoot, "path")),
    };
  }

  return null;
}

function existingDirs(...dirs: string[]): string[] {
  return dirs.filter(isDirectory);
}

export function resolveCallerPath(dir: string, cwd = process.cwd()): string {
  // Windows considers \home absolute, but its drive changes with the working directory.
  if (process.platform === "win32") return path.resolve(cwd, dir);
  if (path.isAbsolute(dir)) return dir;
  // POSIX follows symlinks before evaluating .., whereas path.resolve collapses them.
  if (dir.split("/").includes("..")) return `${cwd}/${dir}`;
  return path.resolve(cwd, dir);
}

export function resolveSearchPath(searchPath: string, callerCwd: string): string[] {
  if (process.platform !== "win32") {
    return searchPath.split(path.delimiter).map((dir) => resolveCallerPath(dir, callerCwd));
  }

  // Like libuv, skip separators inside quoted Windows paths. Strip the quotes
  // before resolving a relative entry against the caller's directory.
  const dirs: string[] = [];
  let start = 0;
  while (start < searchPath.length) {
    const quote = searchPath[start];
    const quoted = quote === '"' || quote === "'";
    let end = start;
    if (quoted) {
      end = searchPath.indexOf(quote, start + 1);
      if (end < 0) throw new Error("Unterminated quote in Windows PATH");
    }
    end = searchPath.indexOf(path.delimiter, end);
    if (end < 0) end = searchPath.length;
    const entry = searchPath.slice(start, end);
    const dir = quoted && entry.endsWith(quote) ? entry.slice(1, -1) : entry;
    if (dir) dirs.push(resolveCallerPath(dir, callerCwd));
    start = end + 1;
  }
  return dirs;
}

export function resolveWindowsOverride(name: string, dirs: string[]): string {
  const names = [`${name}.com`, `${name}.exe`];
  if (path.extname(name)) names.unshift(name);
  for (const dir of dirs) {
    for (const file of names) {
      const candidate = path.resolve(dir, file);
      if (isFile(candidate)) return candidate;
    }
  }
  // Never let spawn repeat the search inside the project.
  throw new Error(`Unable to locate ${name} on PATH. Set codexPathOverride to an absolute path.`);
}

// Match the error emitted by spawn when a turn is cancelled after launch.
export function isFile(filePath: string): boolean {
  try {
    return statSync(filePath).isFile();
  } catch {
    return false;
  }
}

function isDirectory(filePath: string): boolean {
  try {
    return statSync(filePath).isDirectory();
  } catch {
    return false;
  }
}

export function selectExecutable(options: CodexOptions): {
  command: string | CodexLauncher;
  pathDirs: string[];
} {
  const executable = options.codexPathOverride;
  if (options.launcher !== undefined) {
    if (executable !== undefined) {
      throw new Error("Cannot combine launcher with codexPathOverride");
    }
    if (typeof options.launcher !== "function") throw new TypeError("launcher must be a function");
    return { command: options.launcher, pathDirs: [] };
  }
  if (executable) {
    const command =
      executable.includes("/") || executable.includes(path.sep)
        ? resolveCallerPath(executable)
        : executable;
    return { command, pathDirs: [] };
  }
  const { executablePath: command, pathDirs } = findCodexPath();
  return { command, pathDirs };
}
