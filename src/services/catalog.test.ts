import { describe, it, expect } from "vitest";
import { STT_MODELS, LLM_MODELS, retiredLlmModels, findSttModel, honorsLanguage, isSherpaEngine, localLanguages, retiredSttModels, sttLanguage } from "./catalog";

describe("voice models that left the store", () => {
  // A user who downloaded Whisper medium.en before the v0.2.0 catalog cut still dictates with it.
  const downloaded = new Set([STT_MODELS[0].id, "medium.en", "large-v3"]);

  it("stay listed, pickable and deletable when downloaded", () => {
    expect(retiredSttModels(downloaded).map((m) => m.id)).toEqual(["medium.en", "large-v3"]);
    expect(findSttModel("medium.en", downloaded)?.label).toBe("medium.en · no longer in the store");
    expect(findSttModel("medium.en", new Set())).toBeUndefined();
    expect(findSttModel(STT_MODELS[0].id, downloaded)).toBe(STT_MODELS[0]);
  });

  it("don't show a language picker the model would ignore, or a fake language group", () => {
    const [medium, large] = retiredSttModels(downloaded);
    expect(honorsLanguage(medium)).toBe(false);
    expect(honorsLanguage(large)).toBe(true);
    expect(sttLanguage(medium)).toBe("English");
    expect(sttLanguage(large)).toBe("Multilingual");
  });

  it("AI models too, but not the user's own Hugging Face picks", () => {
    const hf = { ...LLM_MODELS[0], id: "my-hf-pick" };
    const ids = retiredLlmModels(new Set([LLM_MODELS[0].id, "qwen2.5-3b-instruct-q4", "my-hf-pick"]), [hf]).map((m) => m.id);
    expect(ids).toEqual(["qwen2.5-3b-instruct-q4"]);
  });
});

describe("STT_MODELS", () => {
  // Every other test here loops over the catalogue, so they would all pass
  // trivially if it were ever exported empty. Guard that first.
  it("is not empty", () => {
    expect(STT_MODELS.length).toBeGreaterThan(0);
    expect(LLM_MODELS.length).toBeGreaterThan(0);
  });

  // The Rust downloader derives the saved filename from this convention, so a mismatch means the app downloads a file it then cannot find.
  // Only applies to Whisper models — sherpa models (Moonshine, SenseVoice)
  // ship as a .tar.bz2 archive extracted into a folder, not a ggml .bin file.
  it("follows the ggml-<id>.bin filename convention", () => {
    for (const model of STT_MODELS) {
      if (model.engine && model.engine !== "whisper") continue;
      expect(model.file, `Model ${model.id} filename convention`).toBe(`ggml-${model.id}.bin`);
    }
  });

  // Sherpa models must carry an archive URL (there's no base-URL fallback).
  it("sherpa models have an https archive url", () => {
    for (const model of STT_MODELS) {
      if (!isSherpaEngine(model.engine)) continue;
      expect(model.url, `Model ${model.id} archive url`).toBeTruthy();
      expect(model.url!.startsWith("https://")).toBe(true);
    }
  });

  it("has unique ids", () => {
    const ids = new Set(STT_MODELS.map((m) => m.id));
    expect(ids.size).toBe(STT_MODELS.length);
  });

  it("only uses https download urls", () => {
    for (const model of STT_MODELS) {
      if (model.url) {
        expect(model.url.startsWith("https://"), `Model ${model.id} URL`).toBe(true);
      }
    }
  });

  it("has sane numbers and non-empty labels", () => {
    for (const model of STT_MODELS) {
      expect(model.size_mb).toBeGreaterThan(0);
      expect(model.ram_mb).toBeGreaterThan(0);
      expect(model.id).not.toBe("");
      expect(model.file).not.toBe("");
      expect(model.label).not.toBe("");
      expect(model.speed_label).not.toBe("");
      expect(model.wer).not.toBe("");
    }
  });
});

describe("LLM_MODELS", () => {
  it("has unique ids", () => {
    const ids = new Set(LLM_MODELS.map((m) => m.id));
    expect(ids.size).toBe(LLM_MODELS.length);
  });

  it("only uses https download urls", () => {
    for (const model of LLM_MODELS) {
      expect(model.url.startsWith("https://"), `Model ${model.id} URL`).toBe(true);
    }
  });
});

describe("localLanguages", () => {
  it("finds the language from the locale or, on an English Windows, the time zone", () => {
    expect([...localLanguages(["bn-BD"], "UTC")]).toEqual(["Bengali"]);
    expect([...localLanguages(["en-US"], "Asia/Dhaka")]).toEqual(["Bengali"]);
    expect([...localLanguages(["en-US"], "America/New_York")]).toEqual([]);
  });
  it("names only languages that have their own models", () => {
    for (const l of new Set([...localLanguages(["bn", "ar", "zh", "ja", "ko", "vi", "he", "nb"])])) {
      expect(STT_MODELS.some((m) => sttLanguage(m) === l), l).toBe(true);
    }
  });
});

// Review #54: voices downloaded from the Hugging Face store were missing from Settings.
import { downloadedVoices, piperVoiceLabel, TTS_MODELS } from "./catalog";
describe("downloadedVoices", () => {
  it("lists a store voice that is not in the catalog, with a readable name", () => {
    const catalogId = TTS_MODELS[0].id;
    const list = downloadedVoices(new Set([catalogId, "xx_XX-testvoice-medium"]));
    expect(list.map((v) => v.id)).toEqual([catalogId, "xx_XX-testvoice-medium"]);
    expect(list[1].label).toBe("Testvoice (xx_XX, medium)");
  });
  it("names Piper ids and leaves other ids alone", () => {
    expect(piperVoiceLabel("en_GB-southern_english_female-low")).toBe("Southern English Female (en_GB, low)");
    expect(piperVoiceLabel("vits-custom")).toBe("vits-custom");
  });
});
