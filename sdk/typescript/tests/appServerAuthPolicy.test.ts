import { expect, it, jest } from "@jest/globals";
import { appServerApiKey } from "../src/appServerAuthPolicy";

it("prefers the constructor key and respects explicit environment isolation", () => {
  const inherited = jest.replaceProperty(process, "env", {
    ...process.env,
    CODEX_API_KEY: "inherited-key",
  });
  try {
    const env = { CODEX_API_KEY: "environment-key" };
    expect(appServerApiKey({ apiKey: "explicit-key", env })).toBe("explicit-key");
    expect(appServerApiKey({ env })).toBe("environment-key");
    expect(appServerApiKey({})).toBe("inherited-key");
    expect(appServerApiKey({ env: {} })).toBeUndefined();
    expect(appServerApiKey({ env: { CODEX_API_KEY: "  " } })).toBeUndefined();
  } finally {
    inherited.restore();
  }
});
