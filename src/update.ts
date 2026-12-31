// Pure: decide whether to tell the user a newer release exists. The app only ever reads the
// public "latest release" record; it sends nothing about the user or their documents.

export const RELEASES_API = "https://api.github.com/repos/KajiMaster/markdown-reader/releases/latest";
export const RELEASES_PAGE = "https://github.com/KajiMaster/markdown-reader/releases/latest";

const CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000;
const LAST_CHECK_KEY = "md-read:update-checked";
const SKIPPED_KEY = "md-read:update-skipped";

/** "v0.8.1" or "0.8.1" → [0, 8, 1]; null for anything else (pre-releases included). */
export function parseVersion(text: string): number[] | null {
  const match = /^v?(\d+)\.(\d+)\.(\d+)$/.exec(text.trim());
  return match ? match.slice(1).map(Number) : null;
}

export function isNewer(candidate: string, current: string): boolean {
  const a = parseVersion(candidate);
  const b = parseVersion(current);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] > b[i];
  }
  return false;
}

export interface UpdateCheck {
  current: string;
  now: number;
  storage: Pick<Storage, "getItem" | "setItem">;
  /** Resolves to the latest release's tag, e.g. "v0.8.1". */
  fetchLatestTag: () => Promise<string>;
}

/**
 * Returns the newer version to announce (without the "v"), or null. Asks the network at most
 * once a day, stays quiet about a version the user skipped, and treats any failure (offline,
 * rate limit, odd answer) as "nothing to say".
 */
export async function findUpdate({ current, now, storage, fetchLatestTag }: UpdateCheck): Promise<string | null> {
  const last = Number(storage.getItem(LAST_CHECK_KEY));
  if (last > 0 && now - last < CHECK_INTERVAL_MS) return null;
  let tag: string;
  try {
    tag = await fetchLatestTag();
  } catch {
    return null;
  }
  storage.setItem(LAST_CHECK_KEY, String(now));
  if (!isNewer(tag, current)) return null;
  const version = tag.trim().replace(/^v/, "");
  return storage.getItem(SKIPPED_KEY) === version ? null : version;
}

export function skipVersion(storage: Pick<Storage, "setItem">, version: string): void {
  storage.setItem(SKIPPED_KEY, version);
}
