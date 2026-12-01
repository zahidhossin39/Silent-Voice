import { describe, expect, it } from "vitest";
import { resolveSummaryChoice, type Choice } from "./MeetingOverview";

const cloud = { key: "api:gemini", source: "api", model: "gemini-2.5-flash" } as Choice;
const local = { key: "local:qwen3-4b", source: "local", model: "qwen3-4b" } as Choice;

// Review #38: a deleted local summary model silently fell back to the first
// choice, which can be a cloud provider.
describe("resolveSummaryChoice", () => {
  it("uses the saved pick", () => {
    expect(resolveSummaryChoice([cloud, local], "local:qwen3-4b", true)).toEqual({ chosen: local, missing: false });
  });

  it("reports a removed pick as missing instead of using another model", () => {
    expect(resolveSummaryChoice([cloud], "local:qwen3-4b", true)).toEqual({ chosen: undefined, missing: true });
    expect(resolveSummaryChoice([local], "api:gone", true)).toEqual({ chosen: undefined, missing: true });
  });

  it("waits for the local list before calling a local pick missing", () => {
    expect(resolveSummaryChoice([cloud], "local:qwen3-4b", false)).toEqual({ chosen: undefined, missing: false });
  });

  it("starts on the first choice when nothing was ever picked", () => {
    expect(resolveSummaryChoice([cloud, local], "", true)).toEqual({ chosen: cloud, missing: false });
  });
});
