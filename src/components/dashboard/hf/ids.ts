const safe = (s: string) => s.toLowerCase().replace(/[^a-z0-9._-]+/g, "-");

function stem(filename: string, track: "stt" | "llm"): string {
  const base = filename.split("/").pop() || filename;
  return track === "stt" ? base.replace(/^ggml-/i, "").replace(/\.bin$/i, "") : base.replace(/\.gguf$/i, "");
}

/** Every id downloaded from this repo starts with this. */
export function hfRepoPrefix(repoId: string): string {
  return `hf--${safe(repoId.replace("/", "--"))}--`;
}

/**
 * Id (and file stem) for a model downloaded from a Hugging Face repo.
 * Built from the repo and the file, so the same file name in two repos
 * gets two ids and two files (review #40). Lowercase and path-safe, so it
 * matches what the backend lists back after a restart. The "hf--" start keeps
 * an owner like "moonshine-ai" from looking like a built-in engine id, which
 * the backend picks by prefix.
 */
export function hfModelId(repoId: string, filename: string, track: "stt" | "llm"): string {
  return hfRepoPrefix(repoId) + safe(stem(filename, track));
}

/**
 * The id this file is downloaded under: the new id, or the bare file stem
 * older versions used (matched ignoring case, since old Whisper files kept
 * their case on disk). Falls back to the new id when it isn't downloaded.
 * `builtIn` are the catalog's own ids: "ggml-small.bin" in a fine-tune repo
 * is not the catalog's Whisper Small, so those never count as an old download.
 */
export function hfDownloadedId(
  repoId: string,
  filename: string,
  track: "stt" | "llm",
  downloaded: Set<string>,
  builtIn: Set<string>,
): string {
  const id = hfModelId(repoId, filename, track);
  if (downloaded.has(id)) return id;
  const legacy = stem(filename, track).toLowerCase();
  for (const d of downloaded) if (d.toLowerCase() === legacy && !builtIn.has(d)) return d;
  return id;
}
