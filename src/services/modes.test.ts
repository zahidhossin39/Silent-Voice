import { describe, expect, it } from "vitest";
import { apiModel } from "./modes";
import type { ApiProvider, Mode } from "../types";

const provider = { id: "p", model: "provider-default" } as ApiProvider;
const mode = (api_model?: string) => ({ id: "m", model_source: "api", api_model }) as Mode;

// Review #37: the editor's Test ran the provider default, not the style's model.
describe("apiModel", () => {
  it("uses the style's own cloud model", () => {
    expect(apiModel(mode("gpt-style"), provider)).toBe("gpt-style");
  });
  it("falls back to the provider's default", () => {
    expect(apiModel(mode(""), provider)).toBe("provider-default");
    expect(apiModel(mode(undefined), provider)).toBe("provider-default");
  });
  it("is empty with no provider", () => {
    expect(apiModel(mode(undefined), undefined)).toBe("");
  });
});
