import { describe, expect, it } from "vitest";
import { hfModelId } from "./ids";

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
    expect(id).toBe("org--whisper-small--foo-q5_0");
    expect(id).not.toMatch(/[/\ ]/);
  });
});
