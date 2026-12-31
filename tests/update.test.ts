import { describe, expect, it } from "vitest";
import { findUpdate, isNewer, parseVersion, skipVersion } from "../src/update";

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  };
}

const DAY = 24 * 60 * 60 * 1000;

describe("version comparison", () => {
  it("parses release tags", () => {
    expect(parseVersion("v0.8.1")).toEqual([0, 8, 1]);
    expect(parseVersion("0.8.1")).toEqual([0, 8, 1]);
    expect(parseVersion("v0.9.0-beta.1")).toBeNull();
    expect(parseVersion("latest")).toBeNull();
  });

  it("compares numerically, not as text", () => {
    expect(isNewer("v0.10.0", "0.9.9")).toBe(true);
    expect(isNewer("v0.8.1", "0.8.0")).toBe(true);
    expect(isNewer("v1.0.0", "0.99.99")).toBe(true);
    expect(isNewer("v0.8.0", "0.8.0")).toBe(false);
    expect(isNewer("v0.7.9", "0.8.0")).toBe(false);
    expect(isNewer("garbage", "0.8.0")).toBe(false);
  });
});

describe("findUpdate", () => {
  it("announces a newer release", async () => {
    const storage = memoryStorage();
    const found = await findUpdate({ current: "0.8.0", now: 5 * DAY, storage, fetchLatestTag: async () => "v0.8.1" });
    expect(found).toBe("0.8.1");
  });

  it("says nothing when up to date", async () => {
    const storage = memoryStorage();
    expect(await findUpdate({ current: "0.8.1", now: 5 * DAY, storage, fetchLatestTag: async () => "v0.8.1" })).toBeNull();
  });

  it("asks the network at most once a day", async () => {
    const storage = memoryStorage();
    let calls = 0;
    const fetchLatestTag = async () => {
      calls++;
      return "v0.8.1";
    };
    await findUpdate({ current: "0.8.0", now: 5 * DAY, storage, fetchLatestTag });
    expect(await findUpdate({ current: "0.8.0", now: 5 * DAY + 1000, storage, fetchLatestTag })).toBeNull();
    expect(calls).toBe(1);
    expect(await findUpdate({ current: "0.8.0", now: 6 * DAY + 1000, storage, fetchLatestTag })).toBe("0.8.1");
    expect(calls).toBe(2);
  });

  it("stays quiet about a skipped version but announces the next one", async () => {
    const storage = memoryStorage();
    skipVersion(storage, "0.8.1");
    expect(await findUpdate({ current: "0.8.0", now: 5 * DAY, storage, fetchLatestTag: async () => "v0.8.1" })).toBeNull();
    expect(await findUpdate({ current: "0.8.0", now: 7 * DAY, storage, fetchLatestTag: async () => "v0.8.2" })).toBe("0.8.2");
  });

  it("treats a failed check as nothing to say, and retries next time", async () => {
    const storage = memoryStorage();
    const offline = async () => {
      throw new Error("offline");
    };
    expect(await findUpdate({ current: "0.8.0", now: 5 * DAY, storage, fetchLatestTag: offline })).toBeNull();
    expect(await findUpdate({ current: "0.8.0", now: 5 * DAY + 1000, storage, fetchLatestTag: async () => "v0.8.1" })).toBe("0.8.1");
  });
});
