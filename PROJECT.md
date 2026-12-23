# PROJECT

## Hold-to-dictate
- Dedicated `dictateShortcut` (default `CommandOrControl+Shift+Space`). Hold=listen, release=clipboard+paste (`dictateOutputMode=insert`) or copy only. Tap <450ms latches the overlay with Discard/Done buttons. Insert writes clipboard then Cmd/Ctrl+V. Second press finishes (before `isBusy`). Never Cmd/Ctrl+key without Shift/Alt. macOS `CommandOrControl` is ⌘, not ⌃. No preview-commit while holding.
- Overlay must not take focus (`showDictate` focus false + immediate `restore_frontmost_app`) or `Released` from tauri-plugin-global-shortcut is unreliable. It is a transparent 200×148 blob at the top right of the cursor's screen and covers the whole flow: gray=starting, orange=listening, dots=transcribing/improving, green check=done. Clicks pass through except while buttons show (latched, improving). Errors and "No speech detected" use the status toast.
- Overlay on press before engine ready. Dictate window prewarms `AudioContext` + PCM worklet (no mic) but keeps the context suspended unless recording (`DictateAudioGraph` acquire/release); a running one blocked idle sleep. Rust buffers PCM until `session.updated`. Overlay connecting (gray) until the first non-zero PCM frame (not `getUserMedia` resolve, see RESEARCH), not OpenAI connected; stays visible through STT (`Transcribing…`). Missing key / Apple unavailable / Parakeet missing → `providers`. No silent fallback.
- On remote STT failure, Retry replays the PCM in a fresh session. Session IDs prevent cancelled recordings and late provider results from overwriting the clipboard.
- `frontmost.rs`: remember macOS pid / Windows HWND / Linux X11 `_NET_ACTIVE_WINDOW`; paste restores then Cmd/Ctrl+V. macOS AX prompt only when paste needs it. Prompt picker: remember, `activate_this_app`, hide, restore. Windows AttachThreadInput. Wayland remember/restore no-op.

## Dictation settings
- Rust loads the legacy `pastai.json` once during startup and moves the old OpenAI key into the system credential store. Keep keys out of webview state. Server credentials are bound to an HTTPS origin in `src-tauri/src/settings.rs`.
- `dictateLanguages` (active ISO-639-1, default de+en) + `dictateDownloadedLanguages` (superset). Legacy `dictateLanguage` `auto`→both; `de`/`en`→that code. Last active cannot turn off. Cap `AssetInventory.maximumReservedLocales`. Empty `dictateMicrophoneId`=default. A disconnected saved mic records from the system default with a note under the blob; the saved choice stays. Apple mic: CoreAudio UID on input-only `AVAudioEngine`, never HAL default input.

## Post-dictation prompt
- `dictatePromptId` null=raw, default builtin `dictate-cleanup`. A deleted dictation prompt resets to the built-in cleanup prompt. Ignore prompt `outputMode`; still `dictateOutputMode`. Improve before clipboard write.

## Provider boundaries
- Rust owns the tray, clipboard state and requests. A hidden controller webview used to stall on background WebKit throttling. The dictation window must complete microphone stop even when hidden.
- A public build has no server URL. The optional build setting `PASTEAI_BASE_URL` only prefills the origin. Text and speech can use different providers. Remote cleanup always uses the text provider.
- Direct OpenAI and the server use the same committed-turn protocol. The self-hosted client sends its personal bearer to `/api/v1/transcription` over WSS. Only the server connects upstream with its provider credential. Keep the event subset in `server/src/transcription.rs` aligned with `src-tauri/src/realtime.rs`.

## Improve progress
- Retry after 4s. Clipboard rewrites use the status toast (`STATUS_ACTION` cancel/retry), dictation uses the overlay (`dictate:cancel`/`dictate:retry` with the session ID). Generation guard drops late LLM result. Clipboard cancel: original stays. Dictation cancel/error after STT: write raw+replacements then paste. Overlay cancel during listen writes nothing. Retry re-runs same prompt/input.

## Dictation dictionary
- Pipeline: STT (OpenAI keywords/prompt) → optional improve (suffix from vocab/rules, do not mutate stored `dictate-cleanup`) → `dictionary::apply` → clipboard. Apple/Parakeet: replace + cleanup suffix only. Learn-from-copy: 5min arm; similar copy does not increment `copyCount`.

## Mac on-device AI
- `llmType=apple`: Swift C-ABI. Same stored prompt + `NLLanguageRecognizer` suffix `You MUST write the edited text in <English language name>.` No locale pin. Speech: no auto-install on probe; packs via Plus or start `ensureInstalled`. `de`→`de_DE`, `en`→`en_US`; picker is language codes. No silent OpenAI fallback. Finish: `finalizeAndFinishThroughEndOfInput` then read transcript. `MACOSX_DEPLOYMENT_TARGET`/`minimumSystemVersion` 13.0 or dyld misses `libswift_Concurrency`. Also `-Wl,-rpath,/usr/lib/swift`.

## Local Parakeet
- sherpa-onnx `OfflineRecognizer` `provider=cpu`. Not in installer. Windows crate `/MT` vs llama `/MD` → CI `scripts/windows-sherpa-md.ps1`. No silent fallback.

## Local rewrite
- Qwen3-4B-Instruct-2507 Q4_K_M via llama-cpp-2, `n_ctx=4096`. Keep loaded while `llmType=local`+installed (preload + `warmup`); unload on switch away. GPU offload when `supports_gpu_offload()`. `LlamaBackend::void_logs()`. File size must be `2497281120`. Missing → `"On-device rewrite model is not installed."` + dashboard `providers`. Migrate `ollama`→`local`. No auto-download.

## Prompt picker
- `askEveryTime` independent of `defaultPromptId`. Full list: click/arrows select only; Enter or Continue confirms (click must not submit). Always prewarm prompt window. Extra instructions belong to a single rewrite in `clipboard.rs`. Dictation / `pasteai:` prefix unchanged.

## Deps / CI
- The updater uses the desktop's reqwest TLS features. Its separate rustls feature adds ring alongside aws-lc-rs, preventing automatic provider selection on a first WebSocket connection. See `src-tauri/Cargo.toml` and `src-tauri/src/realtime.rs`.
- Pair the Windows sherpa-onnx-sys lockfile version with the official /MD archive digests in `scripts/windows-sherpa-md.ps1`. The loader needs the same CRT as llama.cpp.
