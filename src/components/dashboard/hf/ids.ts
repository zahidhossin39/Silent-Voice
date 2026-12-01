/**
 * Id (and file stem) for a model downloaded from a Hugging Face repo.
 * Built from the repo and the file, so the same file name in two repos
 * gets two ids and two files (review #40). Lowercase and path-safe, so it
 * matches what the backend lists back after a restart.
 */
export function hfModelId(repoId: string, filename: string, track: "stt" | "llm"): string {
  let stem = filename.split("/").pop() || filename;
  stem = track === "stt" ? stem.replace(/^ggml-/i, "").replace(/\.bin$/i, "") : stem.replace(/\.gguf$/i, "");
  return `${repoId.replace("/", "--")}--${stem}`.toLowerCase().replace(/[^a-z0-9._-]+/g, "-");
}
