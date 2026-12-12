# pasteAI

pasteAI is a desktop menu bar and tray app for macOS, Windows and Linux. Copy the same selection three times to rewrite it. Hold the dictation shortcut to speak, then release to insert or copy the text. A short tap starts hands-free dictation.

[Download a published release](https://github.com/LimTec-de/pasteAi/releases/latest) · [Run your own server](server/README.md) · [Data handling and licenses](LEGAL.md)

## Download the latest version

| Platform | Installer |
| --- | --- |
| macOS | [Apple silicon](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-macos-arm64.dmg) · [Intel](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-macos-x64.dmg) |
| Windows x64 | [EXE](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-windows-x64.exe) · [MSI](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-windows-x64.msi) |
| Linux x64 | [AppImage](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-linux-x64.AppImage) · [DEB](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-linux-x64.deb) · [RPM](https://github.com/LimTec-de/pasteAi/releases/latest/download/pasteai-linux-x64.rpm) |

## Set up version 1

Public builds start without a pasteAI server address or credentials. There is no pasteAI account, included credit or checkout. Choose a provider in **Improve text** and **Dictation**. Dictation cleanup uses the text provider.

| Option | Setup in Keys & models | Where data goes |
| --- | --- | --- |
| Local models | Install Qwen3 for text and Parakeet for speech | Processing stays on this device. Choose local cleanup or turn cleanup off. |
| Apple | Check availability on a supported Mac and install the required speech languages | On-device Apple Intelligence and Apple Speech |
| OpenAI | Save your own [API key](https://platform.openai.com/api-keys) | The desktop sends text or audio directly to OpenAI. Your API account pays for usage. |
| Self-hosted server | Enter the HTTPS origin and personal access key from your operator | The server forwards text and dictation audio to OpenAI using its own provider key. |

To use only your server for remote processing, select **Self-hosted server** for both tasks. One personal key covers rewriting, speech recognition and cleanup. A server dictation ends automatically after ten minutes. The operator must authorize each key. Knowing the address alone grants no access. Check who operates the server before sharing data with it.

pasteAI saves keys in the system credential store. On Linux this requires an available Secret Service. After the first successful read, pasteAI reuses that key in memory until you quit. Changes in **Keys & models** take effect immediately. If you edit a key outside pasteAI, quit and reopen the app. A failed request never selects a different provider.

## Use pasteAI

- **Rewrite** by copying the same text three times, up to three seconds apart. Choose a prompt and press Enter. Set a default or keep **Ask every time** enabled. Prompts can return text to the clipboard or open a separate answer window.
- **Run a prompt directly** by copying a string such as `pasteai:grammar:This are a test.` once. The Shell page offers a terminal helper. Review generated commands before running them.
- **Dictate** with ⌘⇧Space on macOS or Ctrl+Shift+Space on Windows and Linux. Wait for the recording indicator. Configure the microphone, languages, dictionary, replacements and cleanup in **Dictation**. Automatic paste on macOS needs Accessibility permission. Window restoration on Linux uses X11.
- **Change settings** from the tray. Closing settings leaves the app running. Choose **Quit pasteAI** to stop monitoring.

## Build from source

Install the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/), Rust stable, Node.js 26 LTS and the pnpm version pinned in `package.json`. Local inference also uses CMake and Clang. See the [build workflow](.github/workflows/build.yml) for platform-specific setup.

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
```

Development builds keep settings and saved keys separate from the installed release. The desktop uses Rust for clipboard monitoring, provider connections, shortcuts, settings, dictation and tray controls. Svelte renders five windows and captures microphone audio. The standalone [Rust server](server/) has its own Cargo lockfile and container build.

```sh
pnpm check
pnpm build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path server/Cargo.toml
pnpm tauri build --no-bundle
```

To test all desktop targets in GitHub Actions, run the [build workflow](.github/workflows/build.yml) with `verify_only` enabled. It runs the native tests and cross-compiles the Intel Mac tests without signing or publishing.

For a private build, the optional `PASTEAI_BASE_URL` build environment variable prefills the HTTPS origin on a fresh install. The manual build workflow exposes it as `server_url`. Anything compiled into the app is public. Leave it empty for public releases. Never put keys in build arguments or frontend variables.

Server changes on `master` run the [server workflow](.github/workflows/server.yml). The [staging overlay](deploy/k8s/overlays/staging/) describes the public routing and workload. The cluster supplies credentials separately. Desktop publishing uses a separate workflow.

## License

[GNU GPL v3](LICENSE) · [Legal information](LEGAL.md) · [Imprint](https://limtec.de/impressum)
