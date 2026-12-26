import { useEffect } from "react";
import { useSettingsStore } from "../stores/settingsStore";
import { jumpKeyOn, syncShortcut } from "../stores/hotkeyStore";
import {
  recommendDeviceDefaults,
  updateRuntimeConfig,
  setActiveMode,
  setTextReplacements,
  setBehavior,
  setAppProfiles,
  setAutostart,
  setTts,
  setHotkey,
  setPasteLastHotkey,
  setJumpHotkey,
  setQuickWheelHotkey,
  setPopupTheme,
  setPopupSurface,
  listenEvent,
} from "../services/tauriBridge";
import type { ResolvedAppProfile } from "../services/tauriBridge";
import type { Mode, ApiProvider } from "../types";
import { apiModel } from "../services/modes";

// Resolve a mode the same way set_active_mode does: for "api" modes pull the
// provider's base URL / key / model; local modes use the mode's own model id.
function resolveMode(
  mode: Mode,
  providers: ApiProvider[]
): Omit<ResolvedAppProfile, "app_match"> {
  if (mode.model_source === "api") {
    const provider = providers.find((p) => p.id === mode.provider_id);
    return {
      mode_source: "api",
      mode_prompt: mode.system_prompt,
      mode_model: apiModel(mode, provider),
      mode_base_url: provider?.base_url ?? "",
      mode_api_key: provider?.api_key ?? "",
    };
  }
  return {
    mode_source: mode.model_source,
    mode_prompt: mode.system_prompt,
    mode_model: mode.model_id,
    mode_base_url: "",
    mode_api_key: "",
  };
}

// Keeps the Rust-side runtime config (used by the global-hotkey pipeline) in
// sync with the frontend settings store.
export function useRuntimeSync() {
  // Once per install: a strong graphics card (hardware.rs `fast_gpu`) gets Use
  // GPU on. Users who finished onboarding before this existed never got it.
  const gpuChecked = useSettingsStore((s) => s.settings.gpu_auto_checked);
  useEffect(() => {
    if (gpuChecked) return;
    recommendDeviceDefaults().then((r) => {
      if (!r) return;
      useSettingsStore.getState().setSettings(r.use_gpu ? { gpu_auto_checked: true, use_gpu: true } : { gpu_auto_checked: true });
    });
  }, [gpuChecked]);

  const model = useSettingsStore((s) => s.settings.active_stt_model);
  const language = useSettingsStore((s) => s.settings.language);
  const device = useSettingsStore((s) => s.settings.audio_device);
  const hotkey = useSettingsStore((s) => s.settings.hotkey);
  const vocabulary = useSettingsStore((s) => s.settings.custom_vocabulary);
  const useVocabulary = useSettingsStore((s) => s.settings.use_custom_vocabulary);
  const vocabularyStrength = useSettingsStore((s) => s.settings.vocabulary_strength);
  const useGpu = useSettingsStore((s) => s.settings.use_gpu);
  const sttCloudProviderId = useSettingsStore((s) => s.settings.stt_cloud_provider_id);
  const activeModeId = useSettingsStore((s) => s.settings.active_mode_id);
  const modes = useSettingsStore((s) => s.modes);
  const providers = useSettingsStore((s) => s.providers);
  const snippets = useSettingsStore((s) => s.snippets);
  const appProfiles = useSettingsStore((s) => s.appProfiles);
  const toggleMode = useSettingsStore((s) => s.settings.toggle_mode);
  const inputSensitivity = useSettingsStore((s) => s.settings.input_sensitivity);
  const inlineProofread = useSettingsStore((s) => s.settings.inline_proofread);
  const highPerformance = useSettingsStore((s) => s.settings.high_performance);
  const performanceThreads = useSettingsStore((s) => s.settings.performance_threads);
  const proofreadDisabledRules = useSettingsStore((s) => s.settings.proofread_disabled_rules);
  const gectorSensitivity = useSettingsStore((s) => s.settings.gector_sensitivity);
  const proofreadIgnoreApps = useSettingsStore((s) => s.settings.proofread_ignore_apps);
  const pillAutoHide = useSettingsStore((s) => s.settings.pill_auto_hide);
  const appendTrailingSpace = useSettingsStore((s) => s.settings.append_trailing_space);
  const dictationSound = useSettingsStore((s) => s.settings.dictation_sound);
  const coeditEnabled = useSettingsStore((s) => s.settings.coedit_enabled);
  const inlineRewrites = useSettingsStore((s) => s.settings.inline_rewrites);
  const chunkOnSilence = useSettingsStore((s) => s.settings.chunk_on_silence);
  const saveAudio = useSettingsStore((s) => s.settings.save_audio);
  const audioClipLimit = useSettingsStore((s) => s.settings.audio_clip_limit);
  const modelUnloadMinutes = useSettingsStore((s) => s.settings.model_unload_minutes);
  const ttsVoice = useSettingsStore((s) => s.settings.active_tts_voice);
  const pasteLastHotkey = useSettingsStore((s) => s.settings.paste_last_hotkey);
  const jumpHotkey = useSettingsStore((s) => s.settings.jump_hotkey);
  const jumpEnabled = useSettingsStore((s) => s.settings.jump_enabled);
  const quickWheelHotkey = useSettingsStore((s) => s.settings.quick_wheel_hotkey);
  const quickWheelEnabled = useSettingsStore((s) => s.settings.quick_wheel_enabled);
  const quickWheelSize = useSettingsStore((s) => s.settings.quick_wheel_size);
  const ttsHotkey = useSettingsStore((s) => s.settings.tts_hotkey);
  const ttsEnabled = useSettingsStore((s) => s.settings.tts_enabled);
  const autoStart = useSettingsStore((s) => s.settings.auto_start);
  const popupTheme = useSettingsStore((s) => s.settings.popup_theme);

  const popupSurface = useSettingsStore((s) => s.settings.popup_surface);
  const setSettings = useSettingsStore((s) => s.setSettings);

  useEffect(() => {
    const unsubPromise = listenEvent<string>("proofread://add-vocab", (word) => {
      const cleanWord = word.trim();
      if (!cleanWord) return;

      const currentVocab = useSettingsStore.getState().settings.custom_vocabulary || "";
      const entries = currentVocab
        .split(/[,\n]/)
        .map((entry) => entry.trim())
        .filter((entry) => entry.length > 0);

      const exists = entries.some(
        (entry) => entry.toLowerCase() === cleanWord.toLowerCase()
      );

      if (!exists) {
        const trimmedVocab = currentVocab.trim();
        const nextVocab = trimmedVocab ? `${trimmedVocab}, ${cleanWord}` : cleanWord;
        setSettings({ custom_vocabulary: nextVocab });
      }
    });

    return () => {
      unsubPromise.then((unsub) => unsub());
    };
  }, [setSettings]);

  useEffect(() => {
    const sttProvider = sttCloudProviderId
      ? providers.find((p) => p.id === sttCloudProviderId && p.uses.includes("stt"))
      : undefined;
    // Before saved settings load, an empty model means "not known yet", so
    // don't push it. After that it means the user unselected the model, and
    // Rust must hear it or it keeps dictating with the old one.
    if (!model && !sttProvider && !useSettingsStore.persist.hasHydrated()) return;
    updateRuntimeConfig(
      model,
      language,
      device,
      vocabulary,
      useVocabulary,
      vocabularyStrength,
      sttProvider ? "cloud" : "local",
      sttProvider?.base_url ?? "",
      sttProvider?.api_key ?? "",
      sttProvider?.stt_model ?? "",
      useGpu
    );
  }, [model, language, device, vocabulary, useVocabulary, vocabularyStrength, sttCloudProviderId, providers, useGpu]);

  useEffect(() => {
    void syncShortcut("hotkey", () => setHotkey(hotkey));
  }, [hotkey]);

  useEffect(() => {
    setTextReplacements(snippets);
  }, [snippets]);

  useEffect(() => {
    // Debounced: dragging a slider (sensitivity, threads) changes these every
    // few ms, and firing an IPC round-trip per tick is what makes the sliders
    // feel janky. These settings only matter on the next dictation, so waiting
    // for the drag to settle costs nothing.
    const id = setTimeout(() => {
      setBehavior(
        toggleMode,
        inputSensitivity,
        inlineProofread,
        inlineRewrites,
        highPerformance,
        performanceThreads,
        proofreadDisabledRules,
        gectorSensitivity,
        proofreadIgnoreApps.split(",").map((a) => a.trim()).filter(Boolean),
        pillAutoHide,
        appendTrailingSpace,
        coeditEnabled,
        chunkOnSilence,
        saveAudio,
        audioClipLimit,
        modelUnloadMinutes,
        dictationSound
      );
    }, 150);
    return () => clearTimeout(id);
  }, [toggleMode, inputSensitivity, inlineProofread, inlineRewrites, highPerformance, performanceThreads, proofreadDisabledRules, gectorSensitivity, proofreadIgnoreApps, pillAutoHide, appendTrailingSpace, coeditEnabled, chunkOnSilence, saveAudio, audioClipLimit, modelUnloadMinutes, dictationSound]);

  useEffect(() => {
    setAutostart(autoStart);
  }, [autoStart]);

  useEffect(() => {
    void syncShortcut("tts", () => setTts(ttsVoice ?? "", ttsHotkey, ttsEnabled));
  }, [ttsVoice, ttsHotkey, ttsEnabled]);

  useEffect(() => {
    void syncShortcut("paste_last", () => setPasteLastHotkey(pasteLastHotkey));
  }, [pasteLastHotkey]);

  useEffect(() => {
    void syncShortcut("jump", () => setJumpHotkey(jumpHotkey, jumpKeyOn({ jump_enabled: jumpEnabled, inline_proofread: inlineProofread })));
  }, [jumpHotkey, jumpEnabled, inlineProofread]);

  useEffect(() => {
    void syncShortcut("quick_wheel", () =>
      setQuickWheelHotkey(quickWheelHotkey, quickWheelEnabled, quickWheelSize)
    );
  }, [quickWheelHotkey, quickWheelEnabled, quickWheelSize]);

  useEffect(() => {
    setPopupTheme(popupTheme);
  }, [popupTheme]);



  useEffect(() => {
    setPopupSurface(popupSurface);
  }, [popupSurface]);

  // Resolve per-app profile rules to full mode configs and push to Rust.
  useEffect(() => {
    const resolved: ResolvedAppProfile[] = appProfiles
      .filter((r) => r.app_match.trim().length > 0)
      .flatMap((r) => {
        const mode = modes.find((m) => m.id === r.mode_id);
        if (!mode) return [];
        return [{ app_match: r.app_match.trim().toLowerCase(), ...resolveMode(mode, providers) }];
      });
    setAppProfiles(resolved);
  }, [appProfiles, modes, providers]);

  // Push the active AI mode (prompt + model + source) to the backend so the
  // hotkey pipeline can apply it after transcription. For "api" modes, resolve
  // the chosen provider's base URL / key / model.
  useEffect(() => {
    const mode = modes.find((m) => m.id === activeModeId);
    if (!mode) return;

    if (mode.model_source === "api") {
      const provider = providers.find((p) => p.id === mode.provider_id);
      setActiveMode(
        mode.id,
        "api",
        mode.system_prompt,
        apiModel(mode, provider),
        provider?.base_url ?? "",
        provider?.api_key ?? ""
      );
    } else {
      setActiveMode(
        mode.id,
        mode.model_source,
        mode.system_prompt,
        mode.model_id
      );
    }
  }, [activeModeId, modes, providers]);
}
