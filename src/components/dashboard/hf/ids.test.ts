import { describe, expect, it } from "vitest";
import { hfDownloadedId, hfModelId, hfRepoPrefix } from "./ids";

describe("hfModelId", () => {
  // Review #40: the id was the bare file stem, so repo B's same-named file
  // showed as downloaded, ran repo A's model, and Remove deleted A.
  it("gives the same file name in two repos two ids", () => {
    const a = hfModelId("alice/Llama-GGUF", "ggml-model-Q4_K_M.gguf", "llm");
    const b = hfModelId("bob/Mistral-GGUF", "ggml-model-Q4_K_M.gguf", "llm");
    expect(a).not.toBe(b);
  });
  it("is lowercase and path-safe", () => {
    const id = hfModelId("Org/Whisper Small", "sub/ggml-Foo-Q5_0.bin", "stt");
    expect(id).toBe("hf--org--whisper-small--foo-q5_0");
    expect(id.startsWith(hfRepoPrefix("Org/Whisper Small"))).toBe(true);
  });
  // The backend picks an engine by id prefix (moonshine*, parakeet*, ...).
  it("never starts with an owner name", () => {
    expect(hfModelId("moonshine-ai/whisper-x", "ggml-tiny.bin", "stt").startsWith("moonshine")).toBe(false);
  });
});

describe("hfDownloadedId", () => {
  it("finds a copy downloaded under the old bare-stem id", () => {
    expect(hfDownloadedId("a/b", "Foo-Q4.gguf", "llm", new Set(["foo-q4"]))).toBe("foo-q4");
    expect(hfDownloadedId("a/b", "ggml-Foo-Q5_0.bin", "stt", new Set(["Foo-Q5_0"]))).toBe("Foo-Q5_0");
  });
  it("uses the new id otherwise", () => {
    expect(hfDownloadedId("a/b", "Foo-Q4.gguf", "llm", new Set())).toBe("hf--a--b--foo-q4");
    expect(hfDownloadedId("a/b", "Foo-Q4.gguf", "llm", new Set(["hf--a--b--foo-q4", "foo-q4"]))).toBe("hf--a--b--foo-q4");
  });
});
