import { useState, useEffect, useMemo, useRef } from "react";
import { Link } from "react-router-dom";
import ProviderLogo from "../../shared/ProviderLogo";
import ConfirmDialog from "../../shared/ConfirmDialog";
import { hfDownloadedId, hfRepoPrefix } from "./ids";
import Select from "../../shared/Select";
import { useHardwareInfo } from "../../../hooks/useHardwareInfo";
import { LLM_MODELS, retiredLlmModels } from "../../../services/catalog";
import { fastGpu, llmCompatibility } from "../../../services/recommend";
import { FIT_ORDER, FitCheckDialog, FitGroupHeading, fitForRamGb, formatGb, memoryWhy, usableRamGb, type Fit, type FitCheck } from "./fit";
import { hfSearchModels, hfModelDetails } from "../../../services/tauriBridge";
import { useModelStore } from "../../../stores/modelStore";
import { useSettingsStore } from "../../../stores/settingsStore";
import type { HfSearchItem, HfModelDetails, LlmModel, HardwareInfo, HfFile, SttModel, SttPreset } from "../../../types";
import { formatMB, formatGB } from "../../../services/format";
import SimpleMarkdown from "./SimpleMarkdown";
import { STT_MODELS, localLanguages, retiredSttModels, sttLanguage } from "../../../services/catalog";
import { accuracyScore, speedScore, llmQualityScore, llmSpeedScore, llmSpeedLabel, accuracyCaption, speedCaption } from "../../../services/modelMetrics";

const CATEGORIES: { id: SttPreset | "all"; label: string }[] = [
  { id: "all", label: "All categories" },
  { id: "speed", label: "Speed" },
  { id: "balanced", label: "Balanced" },
  { id: "accuracy", label: "Accuracy" },
  { id: "multilingual", label: "Multilingual" },
];

// Fixed-width action buttons so Select / Remove / Download stay the same size
// and line up in a column across rows regardless of which state each row is in.
export const ROW_ACTION = "w-[84px] shrink-0 rounded-lg border px-3 py-1.5 text-center text-xs font-medium transition-colors duration-75";
export const ROW_ACTION_PRIMARY = `${ROW_ACTION} border-sv-border bg-sv-surface-2 text-sv-text hover:border-sv-accent hover:text-sv-accent`;
export const ROW_ACTION_DANGER = `${ROW_ACTION} border-sv-border text-sv-muted hover:border-sv-bad/40 hover:bg-sv-bad/10 hover:text-sv-bad`;

// --- Helpers ---
function formatNdaysAgo(isoDate: string) {
  const d = new Date(isoDate);
  const now = new Date();
  const diffTime = Math.abs(now.getTime() - d.getTime());
  const diffDays = Math.ceil(diffTime / (1000 * 60 * 60 * 24));
  if (diffDays === 0) return "Today";
  if (diffDays === 1) return "1 day ago";
  return `${diffDays} days ago`;
}

function parseQuant(filename: string): string {
  const match = filename.match(/(I?Q\d[_A-Z0-9]*|F16|BF16|F32)(?=\.gguf$)/i);
  return match ? match[1].toUpperCase() : "GGUF";
}

function getFit(sizeBytes: number, hw: HardwareInfo | null) {
  if (!hw) return null;
  const estRamGb = (sizeBytes / (1024 * 1024 * 1024)) * 1.2;
  if (estRamGb < usableRamGb(hw) * 0.8) return "good";
  if (estRamGb < usableRamGb(hw)) return "warn";
  return "bad";
}

function estimateFitFromParams(params_b: number | null, hw: HardwareInfo | null, repoName?: string) {
  if (!hw) return null;
  let p = params_b;
  if (p === null && repoName) {
    const m = repoName.match(/(\d+(?:\.\d+)?)\s*[bB]\b/);
    if (m) p = parseFloat(m[1]);
  }
  if (p === null) return null;
  const estRamGb = p * 0.6 * 1.2;
  if (estRamGb < usableRamGb(hw) * 0.8) return "good";
  if (estRamGb < usableRamGb(hw)) return "warn";
  return "bad";
}

// Recommend Q4_K_M > Q5_K_M > Q4 variants > smallest that fits "good"
function getRecommendedIndex(files: HfFile[], hw: HardwareInfo | null): number {
  if (files.length === 0) return -1;
  const getScore = (f: HfFile) => {
    let score = 0;
    const quant = parseQuant(f.name);
    if (quant === "Q4_K_M") score += 1000;
    else if (quant === "Q5_K_M") score += 900;
    else if (quant.startsWith("Q4")) score += 800;
    
    const fit = getFit(f.size_bytes, hw);
    if (fit === "good") score += 100;
    else if (fit === "warn") score += 50;
    
    score -= (f.size_bytes / (1024 * 1024 * 1024)); // prefer smaller if tied
    return score;
  };
  
  let bestIdx = 0;
  let bestScore = getScore(files[0]);
  for (let i = 1; i < files.length; i++) {
    const s = getScore(files[i]);
    if (s > bestScore) {
      bestScore = s;
      bestIdx = i;
    }
  }
  return bestIdx;
}

function parseParams(params_b: number | null): string {
  if (!params_b) return "?B";
  return params_b % 1 === 0 ? `${params_b}B` : `${params_b.toFixed(1)}B`;
}

// --- Components ---

// A labeled 0..1 meter. Minimal on purpose: a single monochrome fill (no
// decorative color-coding between bars), a thin track, and the numeric
// caption doing the real talking. The label already tells the two apart.
export function MetricBar({
  label,
  value,
  caption,
}: {
  label: string;
  value: number;
  caption?: string;
}) {
  const pct = Math.round(Math.max(0, Math.min(1, value)) * 100);
  return (
    <div className="flex items-center gap-2">
      <div className="w-12 shrink-0 text-right text-[11px] lowercase text-sv-muted">{label}</div>
      <div className="h-1.5 w-[84px] shrink-0 overflow-hidden rounded-full bg-sv-surface-2">
        <div
          className="h-full rounded-full transition-all"
          style={{ width: `${pct}%`, backgroundColor: "color-mix(in srgb, var(--color-sv-text) 62%, transparent)" }}
        />
      </div>
      {caption && (
        <div className="min-w-[38px] text-right text-[13px] font-semibold tabular-nums text-sv-text">{caption}</div>
      )}
    </div>
  );
}

/** A collapsed section: a full-width row with a count and a turning chevron. */
function Fold({ title, note, count, children }: { title: string; note?: string; count?: number; children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <section className="mt-3 rounded-xl border border-sv-border bg-sv-surface">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center gap-3 rounded-xl px-4 py-3 text-left transition hover:bg-sv-surface-2/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sv-accent"
      >
        <span className="min-w-0 flex-1">
          <span className="text-sm font-medium text-sv-text">{title}</span>
          {count !== undefined && <span className="ml-2 rounded-full bg-sv-surface-2 px-2 py-0.5 text-[11px] text-sv-muted">{count}</span>}
          {note && <span className="mt-0.5 block truncate text-xs text-sv-muted">{note}</span>}
        </span>
        <span className="flex shrink-0 items-center gap-1.5 rounded-lg border border-sv-border px-2.5 py-1 text-xs text-sv-muted">
          {open ? "Hide" : "Show"}
          <svg viewBox="0 0 24 24" className={`h-4 w-4 transition-transform ${open ? "rotate-180" : ""}`} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="m6 9 6 6 6-6" />
          </svg>
        </span>
      </button>
      {open && <div className="flex flex-col gap-2 border-t border-sv-border p-3">{children}</div>}
    </section>
  );
}

/** How many catalog voice models always lead the list (Parakeet v2, v3, …). */
const TOP_PICKS = 3;

export default function HfBrowser({ track }: { track: "llm" | "stt" }) {
  const { hardware } = useHardwareInfo();
  
  // Filters state
  const [category, setCategory] = useState<SttPreset | "all">("all");
  const [language, setLanguage] = useState<string>("all");
  const [filtersOpen, setFiltersOpen] = useState(false);

  // English, Bangla, Arabic lead the list — the app's biggest audiences —
  // then everything else alphabetically.
  const PRIORITY_LANGUAGES = ["English", "Bengali", "Arabic"];
  const languages = useMemo(() => {
    const set = new Set(STT_MODELS.map(sttLanguage));
    const rest = Array.from(set)
      .filter((l) => !PRIORITY_LANGUAGES.includes(l))
      .sort();
    const priority = PRIORITY_LANGUAGES.filter((l) => set.has(l));
    return ["all", ...priority, ...rest];
  }, []);

  // Search state
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [sort, setSort] = useState("downloads");
  
  const [loadingSearch, setLoadingSearch] = useState(false);
  const [searchResults, setSearchResults] = useState<HfSearchItem[]>([]);
  const [searchError, setSearchError] = useState<string | null>(null);

  // Detail state
    const [selectedHfId, setSelectedHfId] = useState<string | null>(null);

  const [loadingDetails, setLoadingDetails] = useState(false);
  const [hfDetails, setHfDetails] = useState<HfModelDetails | null>(null);
  const [hfDetailsError, setHfDetailsError] = useState<string | null>(null);

  const pinnedArr = useSettingsStore((s) => track === "stt" ? s.settings.pinned_stt : s.settings.pinned_llm);
  const togglePinned = useSettingsStore((s) => track === "stt" ? s.togglePinnedStt : s.togglePinnedLlm);
  const pinnedSet = useMemo(() => new Set(pinnedArr || []), [pinnedArr]);

  const hfShowIncompatible = useSettingsStore((s) => s.settings.hf_show_incompatible);
  const setSettings = useSettingsStore((s) => s.setSettings);

  const downloadedLlm = useModelStore((s) => s.downloadedLlm);
  const downloadedStt = useModelStore((s) => s.downloaded);
  const customLlm = useModelStore((s) => s.customLlm);
  const modes = useSettingsStore((s) => s.modes);
  const activeStt = useSettingsStore((s) => s.settings.active_stt_model);
  const usingCloudStt = useSettingsStore((s) => s.settings.stt_cloud_provider_id);

  const isModelInUse = (id: string, isHf: boolean = false) => {
    if (!isHf) {
      if (track === "llm") {
        return modes.some((m) => m.model_source === "local" && m.model_id === id);
      }
      return !usingCloudStt && Boolean(activeStt) && activeStt === id && downloadedStt.has(id);
    }
    // HF rows only know the repo id, not the downloaded file stem — loose match.
    const searchId = (id.split("/").pop() || id).toLowerCase();
    if (track === "llm") {
      return modes.some((m) => m.model_source === "local" && m.model_id.toLowerCase().includes(searchId)) && isModelDownloaded(id, true);
    }
    return !usingCloudStt && Boolean(activeStt) && activeStt.toLowerCase().includes(searchId) && isModelDownloaded(id, true);
  };

  const isModelDownloaded = (id: string, isHf: boolean = false) => {
    const searchId = isHf ? (id.split("/").pop() || id).toLowerCase() : id;
    const set = track === "llm" ? downloadedLlm : downloadedStt;
    if (!isHf) return set.has(id);
    for (const downloadedId of set) {
      if (downloadedId.toLowerCase().includes(searchId)) return true;
    }
    return false;
  };

  // Debounce query
  useEffect(() => {
    const timer = setTimeout(() => {
      setDebouncedQuery(query.trim());
    }, 400);
    return () => clearTimeout(timer);
  }, [query]);

  // Fetch search results
  useEffect(() => {
    let active = true;
    setLoadingSearch(true);
    setSearchError(null);
    
    hfSearchModels(debouncedQuery, sort, 20, track)
      .then((res) => {
        if (!active) return;
        setSearchResults(res);
      })
      .catch(() => {
        if (!active) return;
        setSearchError("Hugging Face is unreachable.");
      })
      .finally(() => {
        if (active) setLoadingSearch(false);
      });
      
    return () => { active = false; };
  }, [debouncedQuery, sort, track]);

  // Fetch details
  useEffect(() => {
    if (selectedHfId) {
      let active = true;
      setLoadingDetails(true);
      setHfDetailsError(null);
      setHfDetails(null);
      
      hfModelDetails(selectedHfId, track)
        .then((res) => {
          if (!active) return;
          setHfDetails(res);
        })
        .catch(() => {
          if (!active) return;
          setHfDetailsError("Failed to load model details.");
        })
        .finally(() => {
          if (active) setLoadingDetails(false);
        });
        
      return () => { active = false; };
    }
  }, [selectedHfId]);

  // Voice models: the catalog's top picks first, then the user's own
  // language, then the rest in catalog (best-first) order.
  const mine = useMemo(() => localLanguages(), []);
  const sortStaffPicks = (a: any, b: any) => {
    const getScore = (m: any) => {
      let score = 0;
      if (track === "stt") {
        if (STT_MODELS.indexOf(m) < TOP_PICKS) score += 60;
        else if (mine.has(sttLanguage(m))) score += 50;
      }
      if (isModelInUse(m.id, false)) score += 10000;
      if (pinnedSet.has(m.id)) score += 1000;
      if (isModelDownloaded(m.id, false)) score += 100;
      return score;
    };
    return getScore(b) - getScore(a);
  };

  const sortHfResults = (a: HfSearchItem, b: HfSearchItem) => {
    const getScore = (m: HfSearchItem) => {
      let score = 0;
      if (isModelInUse(m.id, true)) score += 10000;
      if (pinnedSet.has(m.id)) score += 1000;
      if (isModelDownloaded(m.id, true)) score += 100;
      return score;
    };
    return getScore(b) - getScore(a);
  };

  const staffPicksRaw = track === "stt" ? [...STT_MODELS, ...retiredSttModels(downloadedStt)].filter(m => {
    if (category && category !== "all" && m.preset !== category) return false;
    if (language && language !== "all" && sttLanguage(m) !== language) return false;
    return true;
  }) : [
    // Downloaded HF models live only in customLlm, not in the staff-pick
    // catalog or the live trending feed — without this they'd vanish from the
    // list after downloading. Fold them in so they render and (being
    // downloaded) sort to the top.
    ...LLM_MODELS,
    ...customLlm.filter((c) => !LLM_MODELS.some((m) => m.id === c.id)),
    ...retiredLlmModels(downloadedLlm, customLlm),
  ];
  
  // Other languages' own models wait in "More languages" unless a language is picked in the filter.
  const isMoreLanguage = (m: any) =>
    track === "stt" && language === "all" && !["English", "Multilingual"].includes(sttLanguage(m)) && !mine.has(sttLanguage(m));
  const staffPicksSorted = [...staffPicksRaw].filter((m) => !isMoreLanguage(m)).sort(sortStaffPicks);
  const moreLanguages = staffPicksRaw.filter(isMoreLanguage) as SttModel[];
  
  let recommendedSttId: string | null = null;
  if (track === "stt" && hardware) {
    const fits = (m: any) => m.ram_mb / 1024 <= hardware.available_ram_gb * 0.8;
    const roomy = (m: any) => m.ram_mb / 1024 <= hardware.available_ram_gb;
    const cands = staffPicksSorted.filter(fits).length ? staffPicksSorted.filter(fits) : staffPicksSorted.filter(roomy);
    if (cands.length) {
      recommendedSttId = cands.reduce((best: any, m: any) => (accuracyScore(m.wer) > accuracyScore(best.wer) ? m : best)).id;
    }
  }
  
  // What a "too heavy / may be slow" download check offers instead: the best
  // voice model that runs well here, or the largest AI model that does.
  const sttAlternative = track === "stt" ? STT_MODELS.find((m) => m.id === recommendedSttId) : undefined;
  const llmAlternative =
    track === "llm" && hardware
      ? LLM_MODELS.filter((m) => llmCompatibility(m, hardware).level === "good").sort((a, b) => b.ram_gb - a.ram_gb)[0]
      : undefined;
  const staffFit = (m: any): Fit =>
    !hardware ? "good" : track === "stt" ? fitForRamGb(m.ram_mb / 1024, hardware) : llmCompatibility(m, hardware).level;

  // Models too heavy for this PC, or only worth it on a strong graphics card:
  // still downloadable, just out of the main list.
  const isStronger = (m: any) => staffFit(m) === "bad" || (m.needs_fast_gpu && !fastGpu(hardware));
  const mainPicks = staffPicksSorted.filter((m: any) => !isStronger(m));
  const strongerPicks = staffPicksSorted.filter(isStronger);


  const hfResultsVisible = searchResults.filter(item => {
    if (hfShowIncompatible) return true;
    const fit = estimateFitFromParams(item.params_b, hardware, item.id.split("/")[1]);
    return fit !== "bad";
  }).sort(sortHfResults);

  const hfList = (
    <>
      {loadingSearch ? (
            [1, 2, 3, 4].map((i) => (
              <div key={i} className="flex animate-pulse items-start gap-3 rounded-xl border border-sv-border bg-sv-surface px-4 py-3">
                <div className="h-9 w-9 shrink-0 rounded-full bg-sv-border"></div>
                <div className="flex-1 flex flex-col gap-2 pt-1">
                  <div className="h-3.5 w-1/4 rounded bg-sv-border"></div>
                  <div className="h-2.5 w-1/3 rounded bg-sv-border"></div>
                </div>
              </div>
            ))
          ) : searchError ? (
            <div className="p-4 text-center text-sm text-sv-bad">{!debouncedQuery ? "Hugging Face unreachable" : searchError}</div>
          ) : hfResultsVisible.length === 0 ? (
            <div className="p-4 text-center text-sm text-sv-muted">No models found.</div>
          ) : (
            hfResultsVisible.map((item) => {
              const isExpanded = selectedHfId === item.id;
              return (
                <HfRow
                  key={item.id}
                  item={item}
                  hardware={hardware}
                  pinned={pinnedSet.has(item.id)}
                  onTogglePin={() => togglePinned(item.id)}
                  isExpanded={isExpanded}
                  onToggleExpand={() => setSelectedHfId(isExpanded ? null : item.id)}
                  track={track}
                >
                  {isExpanded && (
                    <div className="mt-3 border-t border-sv-border pt-3">
                      {loadingDetails ? (
                        <div className="flex justify-center p-4">
                          <div className="h-6 w-6 animate-spin rounded-full border-2 border-sv-accent border-t-transparent"></div>
                        </div>
                      ) : hfDetailsError ? (
                        <div className="p-4 text-center text-sm text-sv-bad">{hfDetailsError}</div>
                      ) : hfDetails ? (
                        <HfDetail details={hfDetails} hardware={hardware} track={track} />
                      ) : null}
                    </div>
                  )}
                </HfRow>
              );
            })
          )}
    </>
  );


  const activeFilters = (track === "stt" ? ((category !== "all" ? 1 : 0) + (language !== "all" ? 1 : 0)) : 0) + (hfShowIncompatible ? 1 : 0);

  return (
    <div className="flex min-h-0 w-full flex-1 flex-col gap-4">
      <div className="flex w-full max-w-[1180px] flex-col gap-2">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          <input
            type="text"
            placeholder="Search models on Hugging Face..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className="min-w-[220px] flex-1 rounded-lg border border-sv-border bg-sv-bg px-3 py-1.5 text-sm placeholder:text-sv-muted focus:border-sv-accent focus:outline-none"
          />
          <button
            type="button"
            onClick={() => setFiltersOpen((o) => !o)}
            className={`flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-sm transition-colors ${filtersOpen ? "border-sv-accent text-sv-accent" : "border-sv-border text-sv-text hover:border-sv-accent"}`}
          >
            <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round"><path d="M4 5h16M7 12h10M10 19h4"/></svg>
            Filters
            {activeFilters > 0 && <span className="rounded-full bg-sv-accent px-1.5 text-[10px] font-semibold text-sv-on-accent">{activeFilters}</span>}
          </button>
        </div>
        {filtersOpen && (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg border border-sv-border bg-sv-surface p-3">
            {track === "stt" && (
              <Select value={category} onChange={(v) => setCategory(v as SttPreset | "all")}>
                {CATEGORIES.map((c) => (<option key={c.id} value={c.id}>{c.label}</option>))}
              </Select>
            )}
            {track === "stt" && (
              <Select value={language} onChange={setLanguage}>
                {languages.map((l) => (<option key={l} value={l}>{l === "all" ? "All languages" : l}</option>))}
              </Select>
            )}
            <Select value={sort} onChange={setSort}>
              <option value="downloads">Best Match / Downloads</option>
              <option value="likes">Most Likes</option>
              <option value="trending">Trending</option>
              <option value="lastModified">Recently Updated</option>
            </Select>
            <label className="flex items-center gap-2 text-sm text-sv-text cursor-pointer whitespace-nowrap">
              <input 
                type="checkbox" 
                checked={hfShowIncompatible}
                onChange={(e) => setSettings({ hf_show_incompatible: e.target.checked })}
                className="rounded border-sv-border bg-sv-surface-2 text-sv-accent focus:ring-sv-accent"
              />
              Show incompatible
            </label>
          </div>
        )}
      </div>

      <div className="flex-1 overflow-y-auto pr-2 flex flex-col gap-2 max-w-[1180px]">
        {!debouncedQuery && (
          <div className="flex flex-col gap-2">
            <h3 className="mb-2 text-[10px] font-medium uppercase tracking-wider text-sv-muted">Staff Picks</h3>
            {FIT_ORDER.map((fit) => {
              const group = mainPicks.filter((m: any) => staffFit(m) === fit);
              if (group.length === 0) return null;
              return (
                <div key={fit} className="flex flex-col gap-2">
                  <FitGroupHeading
                    fit={fit}
                    count={group.length}
                    why={track === "stt" ? memoryWhy(fit, hardware) : hardware ? LLM_WHY[fit] : undefined}
                  />
                  {group.map((m: any) =>
                    track === "stt" ? (
                      <SttRow
                        key={m.id}
                        model={m}
                        hardware={hardware}
                        pinned={pinnedSet.has(m.id)}
                        onTogglePin={() => togglePinned(m.id)}
                        recommended={m.id === recommendedSttId}
                        alternative={sttAlternative}
                      />
                    ) : (
                      <LlmRow
                        key={m.id}
                        model={m}
                        hardware={hardware}
                        pinned={pinnedSet.has(m.id)}
                        onTogglePin={() => togglePinned(m.id)}
                        alternative={llmAlternative}
                      />
                    )
                  )}
                </div>
              );
            })}
          </div>
        )}

        {!debouncedQuery && strongerPicks.length > 0 && (
          <Fold
            title="For stronger PCs"
            count={strongerPicks.length}
            note="Too heavy for this PC, or made for a strong graphics card. You can still download them; they will run slowly here."
          >
            {strongerPicks.map((m: any) =>
              track === "stt" ? (
                <SttRow key={m.id} model={m} hardware={hardware} pinned={pinnedSet.has(m.id)} onTogglePin={() => togglePinned(m.id)} recommended={false} alternative={sttAlternative} />
              ) : (
                <LlmRow key={m.id} model={m} hardware={hardware} pinned={pinnedSet.has(m.id)} onTogglePin={() => togglePinned(m.id)} alternative={llmAlternative} />
              )
            )}
          </Fold>
        )}

        {!debouncedQuery && moreLanguages.length > 0 && (
          <Fold title="More languages" count={moreLanguages.length} note={[...new Set(moreLanguages.map(sttLanguage))].join(", ")}>
            {moreLanguages.map((m) => (
              <SttRow key={m.id} model={m} hardware={hardware} pinned={pinnedSet.has(m.id)} onTogglePin={() => togglePinned(m.id)} recommended={false} alternative={sttAlternative} />
            ))}
          </Fold>
        )}

        {debouncedQuery ? (
          <div className="flex flex-col gap-2">{hfList}</div>
        ) : (
          <Fold title="Trending on Hugging Face" note="Popular models from the community. Unchecked by us, so results vary.">
            {hfList}
          </Fold>
        )}
      </div>
    </div>
  );
}

const LLM_WHY: Record<Fit, string> = {
  good: "Quick enough for everyday rewrites here",
  warn: "Runs on the CPU here, so replies take longer",
  bad: "Needs more memory or a stronger graphics card than this PC has",
};

const LLM_SLOW = "It will still work, but rewrites take longer and other apps may slow down while it runs.";

// --- Detail Views ---



function SttRow({ 
  model, 
  hardware, 
  pinned,
  onTogglePin,
  recommended,
  alternative,
}: { 
  model: SttModel; 
  hardware: HardwareInfo | null;
  pinned: boolean;
  onTogglePin: () => void;
  recommended?: boolean;
  alternative?: SttModel;
}) {
  const [starting, setStarting] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [fitCheck, setFitCheck] = useState<FitCheck | null>(null);
  const downloaded = useModelStore((s) => s.downloaded.has(model.id));
  const progress = useModelStore((s) => s.progress[model.id]);
  const download = useModelStore((s) => s.download);
  const pauseStore = useModelStore((s) => s.pause);
  const cancelStore = useModelStore((s) => s.cancel);
  const remove = useModelStore((s) => s.remove);

  const activeStt = useSettingsStore((s) => s.settings.active_stt_model);
  const usingCloudStt = useSettingsStore((s) => s.settings.stt_cloud_provider_id);
  const setSettings = useSettingsStore((s) => s.setSettings);
  const isActive = !usingCloudStt && Boolean(activeStt) && activeStt === model.id && downloaded;

  const selectStt = (id: string) =>
    setSettings({ active_stt_model: id, stt_cloud_provider_id: null });
  // No voice model: dictation then says to pick one instead of recording.
  const unselectStt = () => setSettings({ active_stt_model: "" });

  const level = fitForRamGb(model.ram_mb / 1024, hardware);
  const downloadedSet = useModelStore((s) => s.downloaded);

  const isDownloading = progress?.status === "downloading";
  const isPaused = progress?.status === "paused";
  const isBusy = starting || isDownloading;
  const pct =
    progress && progress.total_bytes > 0
      ? Math.round((progress.downloaded_bytes / progress.total_bytes) * 100)
      : 0;

  const handleDownload = async () => {
    setStarting(true);
    try {
      await download(model.id);
    } finally {
      setStarting(false);
    }
  };

  // Anything that won't run well gets a short check before a big download.
  const requestDownload = () => {
    if (level === "good" || !hardware) return void handleDownload();
    const alt = alternative && alternative.id !== model.id ? alternative : undefined;
    setFitCheck({
      fit: level,
      modelName: model.label,
      needGb: model.ram_mb / 1024,
      spareGb: usableRamGb(hardware),
      alternative: alt && {
        name: alt.label,
        detail: `${formatMB(alt.size_mb)} download · uses ${formatGb(alt.ram_mb / 1024)}`,
        actionLabel: downloadedSet.has(alt.id) ? "Use it" : "Download it",
        onChoose: () => {
          setFitCheck(null);
          if (downloadedSet.has(alt.id)) selectStt(alt.id);
          else void download(alt.id);
        },
      },
    });
  };

  return (
    <div
      className={`rounded-xl border ${isActive ? "border-sv-accent/40" : "border-sv-border"} bg-sv-surface transition-colors duration-75 hover:bg-sv-surface-2/40 px-4 py-3`}
    >
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <ProviderLogo provider={model.provider} size={30} />
        <div className="flex min-w-[150px] max-w-[380px] flex-1 flex-col gap-0.5">
          <div className="flex items-center gap-2">
            <span className="line-clamp-2 text-[13px] font-semibold leading-snug text-sv-text" title={model.label}>
              {model.label}
            </span>
            {isActive ? (
              <span className="shrink-0 rounded bg-sv-accent/15 px-1.5 py-0.5 text-[10px] font-medium text-sv-accent">In use</span>
            ) : recommended ? (
              <span className="shrink-0 rounded bg-sv-accent/15 px-1.5 py-0.5 text-[10px] font-medium text-sv-accent">Recommended</span>
            ) : null}
          </div>
          <div className="truncate text-[11px] text-sv-muted">
            {model.provider}
            {model.size_mb > 0 && !isActive && !recommended && " · Staff pick"}
          </div>
          {progress?.status === "error" && <div className="truncate text-[11px] text-sv-bad">{progress.error}</div>}
        </div>

        {/* Accuracy + speed — clean neutral bars by default */}
        <div className="hidden md:flex w-[192px] shrink-0 flex-col gap-1">
          <MetricBar label="accuracy" value={accuracyScore(model.wer)} caption={accuracyCaption(model.wer)} />
          <MetricBar label="speed" value={speedScore(model.speed_label, hardware)} caption={speedCaption(model.speed_label, hardware)} />
        </div>

        {/* Size / RAM — its own right-aligned column so it lines up down the list. */}
        <div className="hidden sm:block w-[86px] shrink-0 text-right tabular-nums">
          <div className="text-[12.5px] font-semibold text-sv-text">{formatMB(model.size_mb)}</div>
          {model.ram_mb > 0 && <div className="text-[10.5px] text-sv-muted">{model.ram_mb} MB RAM</div>}
        </div>

        <div className="ml-auto flex w-[190px] shrink-0 items-center justify-end gap-2">
          <div className="flex shrink-0 items-center">
            {isBusy || isPaused ? (
              <div className="flex items-center gap-1.5">
                <div className="flex w-28 items-center gap-2">
                  {!progress || progress.total_bytes === 0 ? (
                    <>
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full border border-sv-border bg-sv-surface-2">
                        <div className="h-full w-1/3 rounded-full bg-sv-accent animate-[sv-indeterminate_1.1s_ease-in-out_infinite]" />
                      </div>
                      <span className="w-8 text-right tabular-nums text-[11px] text-sv-muted">
                        {isPaused ? "Paused" : "Starting…"}
                      </span>
                    </>
                  ) : (
                    <>
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full border border-sv-border bg-sv-surface-2">
                        <div className={`h-full ${isPaused ? "bg-sv-muted" : "bg-sv-accent"} transition-all duration-75`} style={{ width: `${pct}%` }} />
                      </div>
                      <span className="w-8 text-right tabular-nums text-[11px] text-sv-muted">{pct}%</span>
                    </>
                  )}
                </div>
                {isDownloading ? (
                  <button
                    onClick={() => pauseStore(model.id)}
                    title="Pause download" aria-label="Pause download"
                    className="p-1 text-sv-muted transition-colors duration-75 hover:text-sv-text"
                  >
                    <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
                  </button>
                ) : (
                  <button
                    onClick={handleDownload}
                    title="Resume download" aria-label="Resume download"
                    className="p-1 text-sv-accent transition-colors duration-75 hover:text-sv-accent/80"
                  >
                    <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><polygon points="5,3 19,12 5,21" /></svg>
                  </button>
                )}
                <button
                  onClick={() => cancelStore(model.id)}
                  title="Cancel download" aria-label="Cancel download"
                  className="p-1 text-sv-muted transition-colors duration-75 hover:text-sv-bad"
                >
                  <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" /></svg>
                </button>
              </div>
            ) : downloaded ? (
              <div className="flex items-center gap-2">
                {isActive ? (
                  <button onClick={unselectStt} title="Stop using this model for dictation" className={ROW_ACTION_PRIMARY}>
                    Unselect
                  </button>
                ) : (
                  <button onClick={() => selectStt(model.id)} className={ROW_ACTION_PRIMARY}>
                    Select
                  </button>
                )}
                <button onClick={() => setConfirmRemove(true)} className={ROW_ACTION_DANGER}>
                  Remove
                </button>
              </div>
            ) : (
              <button disabled={isBusy} onClick={requestDownload} className={ROW_ACTION_PRIMARY}>
                Download
              </button>
            )}
          </div>

          <button onClick={onTogglePin} title={pinned ? "Unpin" : "Pin to top"} className={`transition-colors duration-75 ${pinned ? "text-sv-accent" : "text-sv-muted/70 hover:text-sv-accent"}`}>
            <svg viewBox="0 0 24 24" width="16" height="16" fill={pinned ? "currentColor" : "none"} stroke={pinned ? "none" : "currentColor"} strokeWidth={pinned ? undefined : "1.75"} strokeLinecap="round" strokeLinejoin="round"><path d="M12 2.5l2.9 6.2 6.6.6-5 4.6 1.4 6.6L12 17l-5.9 3.5L7.5 14l-5-4.6 6.6-.6L12 2.5z" /></svg>
          </button>
        </div>
      </div>

      <FitCheckDialog
        check={fitCheck}
        onDownloadAnyway={() => {
          setFitCheck(null);
          void handleDownload();
        }}
        onCancel={() => setFitCheck(null)}
      />
      <RemoveModelDialog
        open={confirmRemove}
        name={model.label}
        size={formatMB(model.size_mb)}
        inUse={isActive ? STT_IN_USE : null}
        onRemove={async () => {
          await remove(model.id);
          if (isActive) unselectStt();
        }}
        onClose={() => setConfirmRemove(false)}
      />
    </div>
  );
}

// The catalog's own models: a Hugging Face file with the same stem is not one of them.
const CATALOG_STT_IDS = new Set(STT_MODELS.map((m) => m.id));
const CATALOG_LLM_IDS = new Set(LLM_MODELS.map((m) => m.id));

const STT_IN_USE = "This is your voice model. Dictation stops until you pick another one.";

function llmInUseNote(modes: { model_source: string; model_id: string }[], id: string): string | null {
  const n = modes.filter((m) => m.model_source === "local" && m.model_id === id).length;
  if (n === 0) return null;
  return `${n} ${n === 1 ? "style uses" : "styles use"} it. They'll paste your words without AI until you pick another model.`;
}

/** Confirm, then delete. Warns when the model is in use, and stays open with
 *  the reason if the delete fails, instead of closing as if it worked
 *  (review #39). */
function RemoveModelDialog({
  open,
  name,
  size,
  inUse,
  onRemove,
  onClose,
}: {
  open: boolean;
  name: string;
  size?: string;
  inUse: string | null;
  onRemove: () => Promise<void>;
  onClose: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (open) setError(null);
  }, [open]);
  return (
    <ConfirmDialog
      open={open}
      title="Remove this model?"
      message={
        <>
          This deletes <span className="text-sv-text">{name}</span>
          {size ? ` (${size})` : ""} from disk. You can download it again later.
          {inUse && <span className="mt-2 block text-sv-warn">{inUse}</span>}
          {error && <span className="mt-2 block text-sv-bad">Couldn't remove it: {error}</span>}
        </>
      }
      confirmLabel={busy ? "Removing…" : "Remove"}
      onConfirm={async () => {
        if (busy) return;
        setBusy(true);
        try {
          await onRemove();
          onClose();
        } catch (e) {
          setError(String(e));
        } finally {
          setBusy(false);
        }
      }}
      onCancel={onClose}
    />
  );
}

function LlmRow({ 
  model, 
  hardware, 
  pinned,
  onTogglePin,
  alternative,
}: { 
  model: LlmModel; 
  hardware: HardwareInfo | null;
  pinned: boolean;
  onTogglePin: () => void;
  alternative?: LlmModel;
}) {
  const [expanded, setExpanded] = useState(false);
  const [starting, setStarting] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [fitCheck, setFitCheck] = useState<FitCheck | null>(null);
  const downloaded = useModelStore((s) => s.downloadedLlm.has(model.id));
  const progress = useModelStore((s) => s.progress[model.id]);
  const download = useModelStore((s) => s.downloadLlm);
  const pauseStore = useModelStore((s) => s.pause);
  const cancelStore = useModelStore((s) => s.cancel);
  const remove = useModelStore((s) => s.removeLlm);

  const modes = useSettingsStore((s) => s.modes);
  const inUse = modes.some(m => m.model_source === "local" && m.model_id === model.id);

  const compat = llmCompatibility(model, hardware);
  const level = compat.level;
  const downloadedLlmSet = useModelStore((s) => s.downloadedLlm);
  const isDownloading = progress?.status === "downloading";
  const isPaused = progress?.status === "paused";
  const isBusy = starting || isDownloading;
  const pct =
    progress && progress.total_bytes > 0
      ? Math.round((progress.downloaded_bytes / progress.total_bytes) * 100)
      : 0;

  const handleDownload = async () => {
    setStarting(true);
    try {
      await download(model.id);
    } finally {
      setStarting(false);
    }
  };

  const requestDownload = () => {
    if (level === "good" || !hardware) return void handleDownload();
    const alt = alternative && alternative.id !== model.id && !downloadedLlmSet.has(alternative.id) ? alternative : undefined;
    setFitCheck({
      fit: level,
      modelName: model.name,
      reason: compat.reason,
      consequence: level === "warn" ? LLM_SLOW : undefined,
      alternative: alt && {
        name: alt.name,
        detail: `${formatMB(alt.size_mb)} download`,
        actionLabel: "Download it",
        onChoose: () => {
          setFitCheck(null);
          void download(alt.id);
        },
      },
    });
  };

  return (
    <div
      onMouseEnter={() => setExpanded(true)}
      onMouseLeave={() => setExpanded(false)}
      className={`rounded-xl border ${inUse ? "border-sv-accent/40" : "border-sv-border"} bg-sv-surface transition-colors duration-75 hover:bg-sv-surface-2/40 px-4 py-3`}
    >
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <ProviderLogo provider={model.provider} size={30} />
        <div className="flex min-w-[150px] max-w-[380px] flex-1 flex-col gap-0.5">
          <div className="flex items-center gap-2">
            <span className="line-clamp-2 text-[13px] font-semibold leading-snug text-sv-text" title={model.name}>
              {model.name}
            </span>
            {inUse && <span className="shrink-0 rounded bg-sv-accent/15 px-1.5 py-0.5 text-[10px] font-medium text-sv-accent">In use</span>}
          </div>
          <div className="truncate text-[11px] text-sv-muted">
            {model.provider}
            {model.size_mb > 0 && !inUse && " · Staff pick"}
          </div>
          {progress?.status === "error" && <div className="truncate text-[11px] text-sv-bad">{progress.error}</div>}
        </div>

        <div className="hidden md:flex w-[172px] shrink-0 flex-col gap-1">
          <MetricBar label="quality" value={llmQualityScore(model.params)} />
          <MetricBar label="speed" value={llmSpeedScore(level)} />
        </div>

        <div className="hidden sm:block w-[86px] shrink-0 text-right tabular-nums">
          <div className="text-[12.5px] font-semibold text-sv-text">{model.params}</div>
          {model.ram_gb > 0 && <div className="text-[10.5px] text-sv-muted">{formatGB(model.ram_gb)} RAM</div>}
        </div>

        <div className="ml-auto flex w-[190px] shrink-0 items-center justify-end gap-2">
          <div className="flex shrink-0 items-center">
            {isBusy || isPaused ? (
              <div className="flex items-center gap-1.5">
                <div className="flex w-28 items-center gap-2">
                  {!progress || progress.total_bytes === 0 ? (
                    <>
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full border border-sv-border bg-sv-surface-2">
                        <div className="h-full w-1/3 rounded-full bg-sv-accent animate-[sv-indeterminate_1.1s_ease-in-out_infinite]" />
                      </div>
                      <span className="w-8 text-right tabular-nums text-[11px] text-sv-muted">
                        {isPaused ? "Paused" : "Starting…"}
                      </span>
                    </>
                  ) : (
                    <>
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full border border-sv-border bg-sv-surface-2">
                        <div className={`h-full ${isPaused ? "bg-sv-muted" : "bg-sv-accent"} transition-all duration-75`} style={{ width: `${pct}%` }} />
                      </div>
                      <span className="w-8 text-right tabular-nums text-[11px] text-sv-muted">{pct}%</span>
                    </>
                  )}
                </div>
                {isDownloading ? (
                  <button
                    onClick={() => pauseStore(model.id)}
                    title="Pause download" aria-label="Pause download"
                    className="p-1 text-sv-muted transition-colors duration-75 hover:text-sv-text"
                  >
                    <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
                  </button>
                ) : (
                  <button
                    onClick={handleDownload}
                    title="Resume download" aria-label="Resume download"
                    className="p-1 text-sv-accent transition-colors duration-75 hover:text-sv-accent/80"
                  >
                    <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><polygon points="5,3 19,12 5,21" /></svg>
                  </button>
                )}
                <button
                  onClick={() => cancelStore(model.id)}
                  title="Cancel download" aria-label="Cancel download"
                  className="p-1 text-sv-muted transition-colors duration-75 hover:text-sv-bad"
                >
                  <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" /></svg>
                </button>
              </div>
            ) : downloaded ? (
              <div className="flex items-center gap-2">
                {inUse ? (
                  <span className="text-[11px] font-medium text-sv-good">In use</span>
                ) : (
                  <Link to="/modes" className="whitespace-nowrap rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-1.5 text-xs font-medium text-sv-text transition-colors duration-75 hover:border-sv-accent hover:text-sv-accent">
                    Assign to a mode
                  </Link>
                )}
                <button onClick={() => setConfirmRemove(true)} className={ROW_ACTION_DANGER}>
                  Remove
                </button>
              </div>
            ) : (
              <button disabled={isBusy} onClick={requestDownload} className={ROW_ACTION_PRIMARY}>
                Download
              </button>
            )}
          </div>

          <button onClick={onTogglePin} title={pinned ? "Unpin" : "Pin to top"} className={`transition-colors duration-75 ${pinned ? "text-sv-accent" : "text-sv-muted/70 hover:text-sv-accent"}`}>
            <svg viewBox="0 0 24 24" width="16" height="16" fill={pinned ? "currentColor" : "none"} stroke={pinned ? "none" : "currentColor"} strokeWidth={pinned ? undefined : "1.75"} strokeLinecap="round" strokeLinejoin="round"><path d="M12 2.5l2.9 6.2 6.6.6-5 4.6 1.4 6.6L12 17l-5.9 3.5L7.5 14l-5-4.6 6.6-.6L12 2.5z" /></svg>
          </button>
        </div>
      </div>

      <div
        className="grid transition-[grid-template-rows] duration-200 ease-out"
        style={{ gridTemplateRows: expanded ? "1fr" : "0fr" }}
      >
        <div className="overflow-hidden">
          <div className="flex items-center gap-6 border-t border-sv-border pt-2 mt-2 text-[11px] text-sv-muted tabular-nums">
            <div><span className="mr-1.5 text-sv-muted">quality</span>{model.params} parameters</div>
            <div><span className="mr-1.5 text-sv-muted">speed</span>{llmSpeedLabel(level)}</div>
          </div>
        </div>
      </div>

      <FitCheckDialog
        check={fitCheck}
        onDownloadAnyway={() => {
          setFitCheck(null);
          void handleDownload();
        }}
        onCancel={() => setFitCheck(null)}
      />
      <RemoveModelDialog
        open={confirmRemove}
        name={model.name}
        inUse={llmInUseNote(modes, model.id)}
        onRemove={() => remove(model.id)}
        onClose={() => setConfirmRemove(false)}
      />
    </div>
  );
}

function HfRow({
  item,
  hardware,
  pinned,
  onTogglePin,
  isExpanded,
  onToggleExpand,
  track,
  children,
}: {
  item: HfSearchItem;
  hardware: HardwareInfo | null;
  pinned: boolean;
  onTogglePin: () => void;
  isExpanded: boolean;
  onToggleExpand: () => void;
  track: "llm" | "stt";
  children?: React.ReactNode;
}) {
  const [owner, name] = item.id.split("/");
  const isVision = item.tags?.includes("vision") || item.tags?.includes("multimodal") || item.pipeline_tag === "image-text-to-text";
  const isToolUse = item.tags?.includes("tool-use") || item.tags?.includes("function-calling");
  const isReasoning = item.tags?.includes("reasoning") || item.tags?.includes("thinking");

  const downloadedLlm = useModelStore((s) => s.downloadedLlm);
  const downloadedStt = useModelStore((s) => s.downloaded);
  const modes = useSettingsStore((s) => s.modes);
  const activeStt = useSettingsStore((s) => s.settings.active_stt_model);
  const usingCloudStt = useSettingsStore((s) => s.settings.stt_cloud_provider_id);
  
  const searchId = (item.id.split("/").pop() || item.id).toLowerCase();
  const downloadedSet = track === "llm" ? downloadedLlm : downloadedStt;
  // Downloads from this repo carry its prefix; older ones were a bare file stem.
  const fromRepo = (id: string) => id.startsWith(hfRepoPrefix(item.id)) || id.toLowerCase().includes(searchId);
  const isDownloaded = Array.from(downloadedSet).some(fromRepo);

  let inUse = false;
  if (track === "llm") {
    inUse = modes.some((m) => m.model_source === "local" && fromRepo(m.model_id)) && isDownloaded;
  } else {
    inUse = !usingCloudStt && Boolean(activeStt) && fromRepo(activeStt) && isDownloaded;
  }

  const fit = estimateFitFromParams(item.params_b, hardware, name);
  
  return (
    <div className="group relative rounded-xl border border-sv-border bg-sv-surface transition-colors duration-75 hover:bg-sv-surface-2/40 flex flex-col">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2 px-4 py-3">
        <div className="flex min-w-[230px] max-w-[420px] flex-1 items-center gap-3">
          <ProviderLogo provider={owner} size={32} />
          <div className="min-w-0 flex-1 flex flex-col gap-1.5">
            <div className="flex items-center gap-2">
              <span className="truncate text-[13px] font-semibold text-sv-text">{name}</span>
              {inUse && <span className="shrink-0 rounded bg-sv-accent/15 px-1.5 py-0.5 text-[10px] font-medium text-sv-accent">In use</span>}
              {pinned && <span className="shrink-0 rounded bg-sv-surface-2 px-1.5 py-0.5 text-[10px] text-sv-muted">Pinned</span>}
              {fit && fit !== "good" && <span className="shrink-0 rounded bg-sv-surface-2 px-1.5 py-0.5 text-[10px] text-sv-text">{fit === "warn" ? "May be slow" : "Too heavy"}</span>}
            </div>
            <div className="truncate tabular-nums text-[11px] text-sv-muted">
               {owner} · ↓{item.downloads.toLocaleString()} · {formatNdaysAgo(item.last_modified)} · {parseParams(item.params_b)}
               {(isVision || isToolUse || isReasoning) && " · "}
               {isVision && <span className="ml-1 rounded bg-sv-surface-2 px-1.5 py-0.5 text-[10px]">Vision</span>}
               {isToolUse && <span className="ml-1 rounded bg-sv-surface-2 px-1.5 py-0.5 text-[10px]">Tools</span>}
               {isReasoning && <span className="ml-1 rounded bg-sv-surface-2 px-1.5 py-0.5 text-[10px]">Think</span>}
            </div>
          </div>
        </div>



        <div className="ml-auto flex shrink-0 items-center gap-2">
          <div className="flex shrink-0 items-center">
            <button 
              onClick={onToggleExpand}
              className="rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-1.5 text-xs font-medium text-sv-text transition-colors duration-75 hover:border-sv-accent hover:text-sv-accent"
            >
              {isExpanded ? "Close" : "Choose version"}
            </button>
          </div>

          <button onClick={onTogglePin} title={pinned ? "Unpin" : "Pin to top"} className={`transition-colors duration-75 ${pinned ? "text-sv-accent" : "text-sv-muted/70 hover:text-sv-accent"}`}>
            <svg viewBox="0 0 24 24" width="16" height="16" fill={pinned ? "currentColor" : "none"} stroke={pinned ? "none" : "currentColor"} strokeWidth={pinned ? undefined : "1.75"} strokeLinecap="round" strokeLinejoin="round"><path d="M12 2.5l2.9 6.2 6.6.6-5 4.6 1.4 6.6L12 17l-5.9 3.5L7.5 14l-5-4.6 6.6-.6L12 2.5z" /></svg>
          </button>
        </div>
      </div>
      {children}
    </div>
  );
}

function HfDetail({ details, hardware, track }: { details: HfModelDetails; hardware: HardwareInfo | null; track: "llm" | "stt" }) {
  const [owner, name] = details.id.split("/");

  // Filter and group files
  const ggufs = details.files.filter(f => track === "stt" ? (f.name.includes("ggml-") && f.name.endsWith(".bin")) : (f.name.toLowerCase().endsWith(".gguf") && !f.name.includes("mmproj")));
  const multiPartRegex = /-(000\d{2})-of-(000\d{2})\.gguf$/i;
  
  const fileGroups = new Map<string, { name: string, size: number, isMultiPart: boolean, originalFiles: HfFile[] }>();
  ggufs.forEach(f => {
    const match = f.name.match(multiPartRegex);
    if (match) {
      const baseName = f.name.replace(multiPartRegex, "");
      if (!fileGroups.has(baseName)) {
        fileGroups.set(baseName, { name: baseName + " (Multi-part)", size: 0, isMultiPart: true, originalFiles: [] });
      }
      const g = fileGroups.get(baseName)!;
      g.size += f.size_bytes;
      g.originalFiles.push(f);
    } else {
      fileGroups.set(f.name, { name: f.name, size: f.size_bytes, isMultiPart: false, originalFiles: [f] });
    }
  });

  const availableFiles = Array.from(fileGroups.values()).map(g => ({
    name: g.name,
    size_bytes: g.size,
    isMultiPart: g.isMultiPart,
    originalFile: g.originalFiles[0],
  }));

  const recommendedIndex = getRecommendedIndex(availableFiles, hardware);
  const [selectedIndex, setSelectedIndex] = useState(recommendedIndex >= 0 ? recommendedIndex : 0);
  const [fitCheck, setFitCheck] = useState<FitCheck | null>(null);
  const pendingDownload = useRef<(() => void) | null>(null);
  const [removeTarget, setRemoveTarget] = useState<{ id: string; name: string; activeStt: boolean } | null>(null);

  const selectedFile = availableFiles[selectedIndex];
  
  // Custom download logic
  const downloadedLlm = useModelStore(s => s.downloadedLlm);
  const downloadedStt = useModelStore(s => s.downloaded);
  const progress = useModelStore(s => s.progress);
  const pauseStore = useModelStore(s => s.pause);
  const cancelStore = useModelStore(s => s.cancel);
  const downloadCustomLlm = useModelStore(s => s.downloadCustomLlm);
  const removeLlm = useModelStore(s => s.removeLlm);
  const downloadCustomStt = useModelStore(s => s.downloadCustomStt);
  const removeStt = useModelStore(s => s.remove);

  const activeStt = useSettingsStore((s) => s.settings.active_stt_model);
  const usingCloudStt = useSettingsStore((s) => s.settings.stt_cloud_provider_id);
  const setSettings = useSettingsStore((s) => s.setSettings);
  const modes = useSettingsStore((s) => s.modes);
  const selectStt = (id: string) =>
    setSettings({ active_stt_model: id, stt_cloud_provider_id: null });

  const getModelId = (filename: string) =>
    track === "stt"
      ? hfDownloadedId(details.id, filename, track, downloadedStt, CATALOG_STT_IDS)
      : hfDownloadedId(details.id, filename, track, downloadedLlm, CATALOG_LLM_IDS);

  const [readmeExpanded, setReadmeExpanded] = useState(false);

  return (
    <div className="flex flex-col gap-4">
      {details.gated ? (
        <div className="rounded-xl border border-sv-warn/30 bg-sv-warn/10 p-4 text-sm text-sv-warn">
          <p className="font-medium">This model is gated.</p>
          <p className="mt-1">You need to accept the license agreement on the Hugging Face website before downloading. Downloading via this app is not supported yet for gated repos.</p>
        </div>
      ) : (
        <div className="flex flex-col gap-2">
          {availableFiles.map((f, i) => {
            const fit = getFit(f.size_bytes, hardware);
            const mId = getModelId(f.name);
            const isDownloaded = track === "stt" ? downloadedStt.has(mId) : downloadedLlm.has(mId);
            const isPaused = !isDownloaded && progress[mId]?.status === "paused";
            const parsedLabel = track === "stt" ? f.name.split('/').pop()?.replace(/^ggml-/i, "").replace(/\.bin$/i, "") : parseQuant(f.name);
            const extraTag = track === "stt" ? (f.name.includes(".en") ? "English-only" : "Multilingual") : "";
            const isSelected = selectedIndex === i;
            
            return (
              <button
                key={f.name}
                disabled={f.isMultiPart}
                onClick={() => setSelectedIndex(i)}
                className={`flex items-center justify-between rounded-lg border p-3 text-left transition ${
                  f.isMultiPart ? "opacity-50 cursor-not-allowed border-sv-border bg-sv-bg" :
                  isSelected ? "border-sv-accent bg-sv-accent/5 ring-1 ring-sv-accent/20" : "border-sv-border bg-sv-bg hover:bg-sv-surface-2"
                }`}
              >
                <div className="flex items-center gap-3">
                  <div>
                    <div className="flex items-center gap-2">
                      <span className="font-medium text-sm">{parsedLabel}</span>
                      {isDownloaded && <span className="text-[10px] font-medium text-sv-good">Downloaded</span>}
                      {isPaused && <span className="text-[10px] font-medium text-sv-warn">Paused</span>}
                    </div>
                    <div className="mt-0.5 text-xs text-sv-muted">
                      {formatMB(f.size_bytes / (1024 * 1024))}
                      {extraTag ? ` · ${extraTag}` : ""}
                      {fit === "good" ? " · Runs well here" : fit === "warn" ? " · May be slow here" : fit === "bad" ? " · Too heavy for this PC" : ""}
                      {f.isMultiPart ? " · (Multi-part, not supported)" : ""}
                    </div>
                  </div>
                </div>
                {isSelected && !f.isMultiPart && (
                  <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className="text-sv-accent">
                    <polyline points="20 6 9 17 4 12"></polyline>
                  </svg>
                )}
              </button>
            );
          })}

          {selectedFile && !selectedFile.isMultiPart && (() => {
            const fit = getFit(selectedFile.size_bytes, hardware);
            const estSpeed = details.params_b ? (details.params_b <= 4 ? "Fast on this device" : details.params_b <= 9 ? "Usable" : "May be slow") : null;
            const mId = getModelId(selectedFile.name);
            const isDl = track === "stt" ? downloadedStt.has(mId) : downloadedLlm.has(mId);
            const isActiveStt = track === "stt" && !usingCloudStt && Boolean(activeStt) && activeStt === mId && downloadedStt.has(mId);
            const isActiveLlm = track === "llm" && modes.some(m => m.model_source === "local" && m.model_id === mId);
            const isActive = track === "stt" ? isActiveStt : isActiveLlm;
            const prog = progress[mId];
            const isDownloading = prog?.status === "downloading";
            const isPaused = prog?.status === "paused";
            const pct = prog && prog.total_bytes > 0 ? Math.round((prog.downloaded_bytes / prog.total_bytes) * 100) : 0;

            const doDownload = () => {
              const modelUrl = `https://huggingface.co/${details.id}/resolve/main/${selectedFile.originalFile.name}?download=true`;
              if (track === "stt") {
                // Saved as ggml-<id>.bin, the name the backend lists back as this id.
                downloadCustomStt(mId, modelUrl, `ggml-${mId}.bin`, selectedFile.size_bytes / (1024*1024));
              } else {
                const customLlm: LlmModel = {
                  id: mId,
                  name: name + " (" + parseQuant(selectedFile.name) + ")",
                  provider: owner,
                  url: modelUrl,
                  params: details.params_b ? parseParams(details.params_b) : "?B",
                  size_mb: selectedFile.size_bytes / (1024*1024),
                  ram_gb: (selectedFile.size_bytes / (1024*1024*1024)) * 1.2,
                  tier: details.params_b ? (details.params_b <= 4 ? "tiny" : details.params_b <= 9 ? "small" : details.params_b <= 14 ? "medium" : "large") : "medium",
                  speed_label: estSpeed || "Unknown",
                  languages: "Multi",
                  license: "HF",
                  best_for: "General",
                };
                downloadCustomLlm(customLlm);
              }
            };

            const versionLabel = (f: typeof selectedFile) =>
              track === "stt"
                ? (f.name.split("/").pop() ?? f.name).replace(/^ggml-/i, "").replace(/\.bin$/i, "")
                : `${name} ${parseQuant(f.name)}`;
            const requestDownload = () => {
              if (!fit || fit === "good" || !hardware) return doDownload();
              const rec = availableFiles[recommendedIndex];
              const recRunsWell =
                !!rec && recommendedIndex !== selectedIndex && !rec.isMultiPart && getFit(rec.size_bytes, hardware) === "good";
              pendingDownload.current = doDownload;
              setFitCheck({
                fit,
                modelName: versionLabel(selectedFile),
                needGb: (selectedFile.size_bytes / (1024 * 1024 * 1024)) * 1.2,
                spareGb: usableRamGb(hardware),
                consequence: track === "llm" && fit === "warn" ? LLM_SLOW : undefined,
                alternative: recRunsWell
                  ? {
                      name: versionLabel(rec),
                      detail: `${formatMB(rec.size_bytes / (1024 * 1024))} download`,
                      actionLabel: "Pick this version",
                      onChoose: () => {
                        setFitCheck(null);
                        setSelectedIndex(recommendedIndex);
                      },
                    }
                  : undefined,
              });
            };

            return (
              <div className="mt-2 flex items-center justify-between">
                <div className="flex flex-col gap-1 text-[11px]">
                  {fit && (
                    <span className="text-sv-text">
                      {fit === "good" ? "Runs well on this PC" : fit === "warn" ? "Runs, but may be slow" : "Too heavy for this PC"}
                    </span>
                  )}
                  {estSpeed && fit !== "bad" && <span className="text-sv-muted">{estSpeed}</span>}
                </div>
                
                <div>
                  {isDownloading || isPaused ? (
                    <div className="flex items-center gap-1.5">
                      <div className="flex w-28 items-center gap-2">
                        <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-sv-surface-2 border border-sv-border">
                          <div className={`h-full ${isPaused ? "bg-sv-muted" : "bg-sv-accent"} transition-all`} style={{ width: `${pct}%` }} />
                        </div>
                        <span className="w-8 text-right text-xs text-sv-muted">{isPaused ? "Paused" : `${pct}%`}</span>
                      </div>
                      {isDownloading ? (
                        <button
                          onClick={() => pauseStore(mId)}
                          title="Pause download" aria-label="Pause download"
                          className="p-1 text-sv-muted transition-colors duration-75 hover:text-sv-text"
                        >
                          <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
                        </button>
                      ) : (
                        <button
                          onClick={doDownload}
                          title="Resume download" aria-label="Resume download"
                          className="p-1 text-sv-accent transition-colors duration-75 hover:text-sv-accent/80"
                        >
                          <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><polygon points="5,3 19,12 5,21" /></svg>
                        </button>
                      )}
                      <button
                        onClick={() => cancelStore(mId)}
                        title="Cancel download" aria-label="Cancel download"
                        className="p-1 text-sv-muted transition-colors duration-75 hover:text-sv-bad"
                      >
                        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" /></svg>
                      </button>
                    </div>
                  ) : isDl ? (
                    <div className="flex flex-col items-end gap-1">
                      <div className="flex items-center gap-3">
                        {isActive ? (
                          <>
                            <span className="text-xs font-medium text-sv-good">In use</span>
                            {track === "stt" && (
                              <button
                                onClick={() => setSettings({ active_stt_model: "" })}
                                title="Stop using this model for dictation"
                                className="rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-1.5 text-xs font-medium text-sv-text transition-colors duration-75 hover:border-sv-accent hover:text-sv-accent"
                              >
                                Unselect
                              </button>
                            )}
                          </>
                        ) : (
                          track === "stt" ? (
                            <button onClick={() => selectStt(mId)} className="rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-1.5 text-xs font-medium text-sv-text transition-colors duration-75 hover:border-sv-accent hover:text-sv-accent">
                              Select
                            </button>
                          ) : (
                            <Link to="/modes" className="rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-1.5 text-xs font-medium text-sv-text transition-colors duration-75 hover:border-sv-accent hover:text-sv-accent">
                              Assign to a mode
                            </Link>
                          )
                        )}
                        <button onClick={() => setRemoveTarget({ id: mId, name: `${name} (${track === "stt" ? selectedFile.name.split('/').pop() : parseQuant(selectedFile.name)})`, activeStt: isActiveStt })} className="rounded-lg border border-sv-border px-2.5 py-1.5 text-xs font-medium text-sv-muted transition-colors duration-75 hover:border-sv-bad/40 hover:bg-sv-bad/10 hover:text-sv-bad">
                          Remove
                        </button>
                      </div>
                    </div>
                  ) : (
                    <button onClick={requestDownload} className="rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-1.5 text-xs font-medium text-sv-text transition-colors duration-75 hover:border-sv-accent hover:text-sv-accent">
                      Download
                    </button>
                  )}
                </div>
              </div>
            );
          })()}
        </div>
      )}

      <FitCheckDialog
        check={fitCheck}
        onDownloadAnyway={() => {
          setFitCheck(null);
          pendingDownload.current?.();
        }}
        onCancel={() => setFitCheck(null)}
      />
      <RemoveModelDialog
        open={removeTarget !== null}
        name={removeTarget?.name ?? ""}
        inUse={!removeTarget ? null : track === "stt" ? (removeTarget.activeStt ? STT_IN_USE : null) : llmInUseNote(modes, removeTarget.id)}
        onRemove={async () => {
          if (!removeTarget) return;
          if (track === "stt") {
            await removeStt(removeTarget.id);
            if (removeTarget.activeStt) setSettings({ active_stt_model: "" });
          } else {
            await removeLlm(removeTarget.id);
          }
        }}
        onClose={() => setRemoveTarget(null)}
      />

      {details.readme && (
        <div className="rounded-xl border border-sv-border bg-sv-surface">
          <button 
            onClick={() => setReadmeExpanded(!readmeExpanded)}
            className="flex w-full items-center justify-between p-4 text-left font-medium hover:bg-sv-surface-2/50"
          >
            <span>About this model</span>
            <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className={`transition-transform ${readmeExpanded ? "rotate-180" : ""}`}><path d="M6 9l6 6 6-6" /></svg>
          </button>
          {readmeExpanded && (
            <div className="border-t border-sv-border p-4 text-sm text-sv-text max-w-full overflow-hidden">
              <SimpleMarkdown content={details.readme} />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
