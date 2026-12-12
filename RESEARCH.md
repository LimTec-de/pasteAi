# RESEARCH

## OpenAI realtime transcription — 2026-12-12
- Hold-to-talk = committed-turn Realtime transcription, model `gpt-transcribe`. `gpt-live-transcribe` is live captions (worse WER). Native WebSockets connect to `wss://api.openai.com/v1/realtime?intent=transcription` with `Authorization: Bearer`. Omit the model query parameter. Docs: https://developers.openai.com/api/docs/guides/realtime-transcription#transcribe-a-committed-turn
- Switching the mint URL does not make `gpt-transcribe` caption while you speak. Deltas only after `input_audio_buffer.commit`. Do not send `openai-beta` (removed 2026-05-12).
- PCM 24kHz 16-bit mono LE. `languages` is ISO-639-1 array (not `language`). `keywords` = spoken terms only; `<` `>` CR/LF reject the session; omit when empty. `turn_detection: null`; do not send `delay`. One buffer, one commit on release.
- Wait for `session.updated` after sending `session.update` before `input_audio_buffer.append`. `session.created` arrives on WS open; `session.updated` ~150ms later. Appends at raw WS `open` precede the updated session. Verified 2026-09-21.
- Failed transcription arrives as `conversation.item.input_audio_transcription.failed` with `error.code`/`message` (e.g. `audio_unintelligible`), not as `error`; unhandled, the client just waits for `completed`. `input_audio_buffer.committed` confirms the commit. https://developers.openai.com/api/reference/resources/realtime/server-events (2026-10-01)

## tauri-plugin-global-shortcut 2.3.2 — 2026-08-27
- `ShortcutEvent.state` is `Pressed` | `Released`. Register consumes the key. `CommandOrControl` → macOS `Modifiers::SUPER` (⌘), not ⌃. https://v2.tauri.app/plugin/global-shortcut/

## macOS Accessibility for paste — 2026-08-27
- Cmd+V via `CGEvent` + `kCGHIDEventTap` needs Accessibility, not Input Monitoring. Accessory policy hides TCC dialogs; prompt on main thread after `Regular` + `NSApplication.activate`. Tahoe: `x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility`

## TypeScript 7 vs svelte-check — 2026-12-12
- [svelte-check 4.7.9](https://registry.npmjs.org/svelte-check/4.7.9) requires the TypeScript 5 or 6 API. Check its peer range before adopting TypeScript 7. https://github.com/sveltejs/language-tools/issues/3063

## Apple Foundation Models — 2026-08-27
- `SystemLanguageModel.default` + `LanguageModelSession`. First `respond` loads the model; `prewarm()` is the documented way to hide that. Context 4096. English `Instructions` + other-language prompt may translate; pasteAI uses `You MUST write the edited text in <English name>.` https://developer.apple.com/documentation/foundationmodels
- Tauri Swift C-ABI: Rust default minos 11.0 → dyld `Library not loaded: @rpath/libswift_Concurrency.dylib`. Fix `MACOSX_DEPLOYMENT_TARGET=13.0` + `-Wl,-rpath,/usr/lib/swift`. https://github.com/Brendonovich/swift-rs/issues/69

## Apple SpeechAnalyzer — 2026-08-27
- Finish live input with `inputBuilder.finish()` then `finalizeAndFinishThroughEndOfInput()` — finishing the stream alone does not end the session. Collect `.transcription` after that await. `prepareToAnalyze(in:)` or first audio is dropped. `supportedLocale(equivalentTo:)` maps `de`/`en` → `de_DE`/`en_US`. `SpeechTranscriber` has no custom vocabulary. https://developer.apple.com/documentation/speech/speechanalyzer
- Input-only `AVAudioEngine`: set `kAudioOutputUnitProperty_CurrentDevice` from CoreAudio UID. Do not set `kAudioHardwarePropertyDefaultInputDevice`.

## OpenAI STT dictionary — 2026-08-28
- `keywords` = spoken terms, not replacement output (don’t send emails). `prompt` = recording context, not a restatement of the task. https://developers.openai.com/api/docs/guides/transcription#improve-transcription-quality

## sherpa-onnx + Parakeet TDT v3 — 2026-12-12
- Crate 2.0.4 links static by default. Windows prebuilt is `/MT`; llama-cpp-2 is `/MD` → `LNK2038`. Override with official `*-static-MD-Release-lib` via `SHERPA_ONNX_LIB_DIR`. https://github.com/k2-fsa/sherpa-onnx/releases/tag/v2.0.4
- Linux static libraries in 2.0.4 use the old libstdc++ string ABI on x64 and the new ABI on ARM64. Match llama.cpp per architecture in `.cargo/config.toml`. Mixed `std::regex` scanner symbols can cause `std::bad_alloc` during static initialization. [GCC 118408](https://gcc.gnu.org/pipermail/gcc-bugs/2025-January/895749.html).
- Model: `sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8`. 16 kHz. `provider=Some("cpu")`. Leftover `.tar.bz2` = extract unfinished. Truncated encoder → uncaught `Ort::Exception`.

## llama-cpp-2 + Qwen3-4B GGUF — 2026-12-12
- 0.1.161 supports greedy generation without `common`. `sample()` also accepts the token. `token_to_piece_into` appends to the existing byte buffer. Decode once after generation because a UTF-8 character may span tokens. [Sampler](https://docs.rs/llama-cpp-2/0.1.161/src/llama_cpp_2/sampling.rs.html) and [vocabulary](https://docs.rs/llama-cpp-2/0.1.161/src/llama_cpp_2/vocab.rs.html).
- Default `n_gpu_layers=-1`. If `!supports_gpu_offload()` use `with_n_gpu_layers(0)`. `LlamaBackend::void_logs()` or every `new_context` dumps Metal INFO. Context requires `spawn_blocking` + Mutex. Tokenize with `model.vocab().tokenize(bytes, false, true)` (`add_special` false, `parse_special` true). https://docs.rs/llama-cpp-2/0.1.161/llama_cpp_2/
- File `Qwen3-4B-Instruct-2507-Q4_K_M.gguf` 2497281120 bytes SHA256 `3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597`.

## OpenAI rewrite models — 2026-09-01
- `gpt-5.6-luna` default `reasoning.effort=medium`; for short rewrite set `reasoning_effort: "none"` or first token is much slower. https://developers.openai.com/api/docs/models/gpt-5.6-luna

## WKWebView background throttling (Tauri 2.12 / wry 0.57) — 2026-11-09
- A web view not in a visible window defaults to `WKPreferences.inactiveSchedulingPolicy = suspend`: JS and IPC replies pause until something wakes the page. Tauri window config `backgroundThrottling: "disabled"` → wry sets `.none` (macOS 14+ only; ignored on Linux/Windows). Source: `tauri-utils-2.10.2/src/config.rs` `background_throttling`, `wry-0.57.1/src/wkwebview/mod.rs` L515–536. https://developer.apple.com/documentation/webkit/wkpreferences/inactiveschedulingpolicy
- A running `AudioContext` (silent graph) in a hidden, suspended page keeps the output device on: `pmset -g assertions` shows coreaudiod `PreventUserIdleSystemSleep … audio-out BuiltInSpeakerDevice` for the app's WebKit GPU process (~0.8% CPU) while the web process is idle. `suspend()` releases it. Verified 2026-10-01, macOS 27.
- `getUserMedia` resolves before the mic delivers audio; the source node outputs exact zeros until then. MacBook Pro mic with `echoCancellation`: first non-zero frame ~1.5 s after overlay open. Gating on `getUserMedia` lost the first ~3 spoken numbers. Verified 2026-10-01.
- Keep `echoCancellation: true`. Off: mic start 0.25–1 s, but with music from the speakers dictation failed. Switching it on CoreAudio `kAudioDevicePropertyDeviceIsRunningSomewhere` doesn't pay off: a paused VLC keeps its output device running, and sound that starts mid-dictation goes unseen. Verified 2026-10-01.

## Focus restore other apps — 2026-09-02
- Linux X11: EWMH `_NET_ACTIVE_WINDOW` ClientMessage (`source=1`), then `ConnectionExt::sync()`. Do not `XSetInputFocus`. Wayland: skip remember when `WAYLAND_DISPLAY` set and `DISPLAY` unset.
- Windows: `AttachThreadInput` then `SetForegroundWindow`. `windows` 0.62: `AttachThreadInput` is `Win32::System::Threading`.
- macOS 14+: `NSApplicationActivateIgnoringOtherApps` is a no-op; still call `NSApp.activate` plus `NSRunningApplication.activateWithOptions`. Accessory policy stays.
