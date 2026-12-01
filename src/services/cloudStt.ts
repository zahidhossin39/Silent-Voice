import type { ApiProvider } from "../types";

// Cloud speech-to-text: which providers can transcribe, and what their model
// understands. Rust sends the Language setting with each request and leaves it
// out for "auto", so a multilingual cloud model detects the language itself,
// even when you switch languages within one dictation.

/** Providers switched on for speech-to-text on the Cloud providers page. */
export const sttProviders = (providers: ApiProvider[]) => providers.filter((p) => p.uses.includes("stt"));

/** The provider dictation transcribes with, or undefined when it runs on this PC. */
export function activeCloudStt(providers: ApiProvider[], id: string | null | undefined): ApiProvider | undefined {
  return id ? sttProviders(providers).find((p) => p.id === id) : undefined;
}

/**
 * Whether a cloud speech model only understands English: Whisper's ".en"/"-en"
 * builds, distil-whisper and Parakeet v2. Every other Whisper-family model
 * (whisper-1, whisper-large-v3, -turbo, gpt-4o-transcribe…) is multilingual.
 */
export function cloudSttEnglishOnly(model: string): boolean {
  const m = model.toLowerCase().replace(/^models\//, "");
  return /[.-]en$/.test(m) || m.includes("distil-whisper") || /parakeet.*v2/.test(m);
}

/** Value of a cloud provider in a model dropdown that also lists local models. */
export const CLOUD_PREFIX = "cloud:";
