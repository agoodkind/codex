import type { JsonValue } from "../../../codex-rs/app-server-protocol/schema/typescript/serde_json/JsonValue";
import type { ConfigReadResponse } from "../../../codex-rs/app-server-protocol/schema/typescript/v2/ConfigReadResponse";
import type { CodexOptions } from "./codexOptions";
import { envKey } from "./env";

export function isApiKeyVariable(name: unknown) {
  return (
    typeof name === "string" &&
    (process.platform === "win32" ? name.toUpperCase() : name) === "CODEX_API_KEY"
  );
}

export function appServerApiKey({ apiKey, env }: CodexOptions): string | undefined {
  const source = env ?? process.env;
  return (apiKey || source[envKey(source, "CODEX_API_KEY")])?.trim() || undefined;
}

export function appServerAuthArgs(apiKey: string | undefined): string[] {
  return apiKey ? ["--config", 'cli_auth_credentials_store="ephemeral"'] : [];
}

export function providerUsesAccountAuth(provider: ReturnType<typeof configuredProvider>) {
  return (
    provider?.requires_openai_auth !== false &&
    typeof provider?.env_key !== "string" &&
    typeof provider?.experimental_bearer_token !== "string"
  );
}

// config/read returns layers from highest to lowest priority. A launch flag
// overrides project files, and a nearer project overrides its parent.
export function checkCredentialStore(
  { layers }: ConfigReadResponse,
  type: "sessionFlags" | "project",
) {
  if (!layers) throw workspaceLoginError();
  for (const { name, config, disabledReason } of layers) {
    if (name.type !== type || disabledReason) continue;
    if (!config || typeof config !== "object" || Array.isArray(config)) throw workspaceLoginError();
    const store = config.cli_auth_credentials_store;
    if (store === undefined) continue;
    if (type === "project" && store !== "file" && store !== "ephemeral")
      throw workspaceLoginError();
    return store;
  }
  return undefined;
}

export function workspaceLoginError() {
  return new Error(
    "CODEX_API_KEY could override a workspace login. Unset it to use the saved account or pass apiKey explicitly to use an API key.",
  );
}

export function isObject(
  value: JsonValue | undefined,
): value is Record<string, JsonValue | undefined> {
  return value != null && typeof value === "object" && !Array.isArray(value);
}

// OpenAI accepts a catalog override but keeps its built-in authentication.
export function providerOverrides(
  config: ConfigReadResponse["config"],
  provider = config.model_provider,
) {
  const providers = config.model_providers;
  const entry = provider && isObject(providers) ? providers[provider] : undefined;
  return isObject(entry) ? entry : undefined;
}

// getAuthStatus describes the server default, which can differ from the
// provider App Server restores on thread/resume.
export function configuredProvider(
  { config }: ConfigReadResponse,
  provider = config.model_provider,
): ReturnType<typeof providerOverrides> {
  if (!provider || provider === "openai") return;
  const settings = providerOverrides(config, provider);
  // config/read returns overrides, while Bedrock also uses AWS without an explicit aws table.
  if (
    provider === "amazon-bedrock" ||
    provider === "amazon-bedrock-runtime" ||
    settings?.name === "Amazon Bedrock" ||
    settings?.name === "Amazon Bedrock Runtime"
  ) {
    return { ...settings, aws: settings?.aws ?? {} };
  }
  // Only the Bedrock provider runs aws.auth_refresh, even with a custom ID.
  if (isObject(settings?.aws) && settings.aws.auth_refresh) {
    return { ...settings, aws: { ...settings.aws, auth_refresh: undefined } };
  }
  return settings;
}

// Send login-only keys over stdin. Putting the key in the CLI environment
// would also expose it to unrelated commands and their shell snapshots.
export function providerKeyConfig(
  settings: ConfigReadResponse,
  savedProvider: string | undefined,
  apiKey: string,
) {
  const name = savedProvider ?? settings.config.model_provider;
  const provider = configuredProvider(settings, name);
  if (!name || !isObject(provider?.env_http_headers)) return;
  const headers = isObject(provider.http_headers) ? { ...provider.http_headers } : {};
  let matched = false;
  for (const [header, variable] of Object.entries(provider.env_http_headers)) {
    if (!isApiKeyVariable(variable)) continue;
    const existing = Object.keys(headers).find((key) => key.toLowerCase() === header.toLowerCase());
    headers[existing ?? header] = apiKey;
    matched = true;
  }
  if (!matched) return;

  // A request override replaces the CLI flag at the same path. Preserve the
  // other flags and use a table so dots in a provider ID stay literal.
  const flags = settings.layers?.find(({ name }) => name.type === "sessionFlags")?.config;
  const providers = isObject(flags) && isObject(flags.model_providers) ? flags.model_providers : {};
  const selected = providers[name];
  return {
    ...providers,
    [name]: { ...(isObject(selected) ? selected : {}), http_headers: headers },
  };
}

export function hasCommand(value: JsonValue | undefined) {
  return isObject(value) && typeof value.command === "string";
}

export function usesKeyHeader(headers: JsonValue | undefined) {
  return isObject(headers) && Object.values(headers).some(isApiKeyVariable);
}

export function mcpNeedsEnvironmentKey(
  servers: JsonValue | undefined,
  layers?: ConfigReadResponse["layers"],
) {
  if (!isObject(servers)) return false;
  return Object.entries(servers).some(([name, server]) => {
    if (!isObject(server) || server.enabled === false) return false;
    if (isApiKeyVariable(server.bearer_token_env_var) || usesKeyHeader(server.env_http_headers))
      return true;
    if (typeof server.http_headers_helper === "string") {
      // config/read merges the grant even if a higher layer revoked it by changing the URL or helper.
      for (const { config, disabledReason } of layers ?? []) {
        if (disabledReason || !isObject(config) || !isObject(config.mcp_servers)) continue;
        const entry = config.mcp_servers[name];
        if (!isObject(entry)) continue;
        const vars = entry.http_headers_helper_env_vars;
        if (
          entry.url === undefined &&
          entry.http_headers_helper === undefined &&
          vars === undefined
        )
          continue;
        return (
          entry.url === server.url &&
          entry.http_headers_helper === server.http_headers_helper &&
          Array.isArray(vars) &&
          vars.some(isApiKeyVariable)
        );
      }
    }
    return (
      Array.isArray(server.env_vars) &&
      server.env_vars.some((entry) =>
        isObject(entry)
          ? isApiKeyVariable(entry.name) && entry.source !== "remote"
          : isApiKeyVariable(entry),
      )
    );
  });
}

// Match core-plugin-common's installed version order. Rust's semver::Version
// compares build identifiers too, and falls back to plain text for non-SemVer pairs.
function pluginVersion(name: string) {
  const match = /^(\d+\.\d+\.\d+)(?:-([a-z\d.-]+))?(?:\+([a-z\d.-]+))?$/i.exec(name);
  if (!match) return;
  const core = match[1]!.split(".");
  const pre = match[2]?.split(".") ?? [];
  const build = match[3]?.split(".") ?? [];
  if (
    core.some((part) => BigInt(part) > 0xffffffffffffffffn) ||
    [...core, ...pre].some((part) => /^0\d+$/.test(part)) ||
    pre.includes("") ||
    build.includes("")
  )
    return;
  return { core, pre, build };
}

function compareIdentifiers(left: string[], right: string[]) {
  for (const [i, a] of left.entries()) {
    const b = right[i];
    if (b === undefined) return 1;
    if (a === b) continue;
    const numeric = /^\d+$/.test(a);
    if (numeric !== /^\d+$/.test(b)) return numeric ? -1 : 1;
    if (numeric) return Number(BigInt(a) - BigInt(b)) || a.length - b.length;
    return a < b ? -1 : 1;
  }
  return left.length - right.length;
}

export function comparePluginVersions(left: string, right: string) {
  const a = pluginVersion(left);
  const b = pluginVersion(right);
  if (!a || !b) return left === right ? 0 : left < right ? -1 : 1;
  return (
    compareIdentifiers(a.core, b.core) ||
    Number(a.pre.length === 0) - Number(b.pre.length === 0) ||
    compareIdentifiers(a.pre, b.pre) ||
    compareIdentifiers(a.build, b.build)
  );
}
