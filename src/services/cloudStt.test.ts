import { describe, expect, it } from "vitest";
import { activeCloudStt, cloudSttEnglishOnly } from "./cloudStt";
import type { ApiProvider } from "../types";

describe("cloudSttEnglishOnly", () => {
  it("treats the multilingual Whisper-family models as multilingual", () => {
    for (const m of ["whisper-1", "whisper-large-v3", "whisper-large-v3-turbo", "openai/whisper-large-v3-turbo", "gpt-4o-transcribe", "voxtral-mini-latest"])
      expect(cloudSttEnglishOnly(m), m).toBe(false);
  });

  it("spots the English-only builds", () => {
    for (const m of ["distil-whisper-large-v3-en", "whisper-small.en", "nvidia/parakeet-tdt-0.6b-v2"])
      expect(cloudSttEnglishOnly(m), m).toBe(true);
  });
});

describe("activeCloudStt", () => {
  const p = (id: string, uses: ApiProvider["uses"]): ApiProvider => ({ id, name: id, api_key: "k", base_url: "", model: "", stt_model: "whisper-1", uses });

  it("ignores a provider whose speech-to-text was switched off", () => {
    expect(activeCloudStt([p("a", ["llm"])], "a")).toBeUndefined();
    expect(activeCloudStt([p("a", ["llm", "stt"])], "a")?.id).toBe("a");
    expect(activeCloudStt([p("a", ["stt"])], null)).toBeUndefined();
  });
});
