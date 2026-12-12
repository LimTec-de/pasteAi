# Legal Information for PasteAI

## Terms of Service

### Usage Agreement
By using PasteAI, you agree to these terms. The application processes text through AI services to improve writing.

### Service Limitations
- The service is provided "as is" without warranties
- Service availability depends on third-party API availability
- We reserve the right to modify or discontinue services

### User Responsibilities
- Users must comply with OpenAI's terms of service when using their API
- Users are responsible for their API keys and usage costs
- Users must not use the service for illegal or harmful purposes

## How version 1 processes data

The desktop runs a local clipboard monitor. It compares copies to recognize the triple-copy gesture and checks for the `pasteai:` prefix. A prefixed copy can trigger a request immediately. While dictionary learning is active it also compares a subsequent copy with the last dictation in memory. The app does not maintain a persistent clipboard history. Results written to the system clipboard can remain available to other applications or clipboard managers.

### What leaves the device

- Rewrite requests include the selected text and prompt, including any extra instructions. With formatting enabled they may include HTML and its attributes.
- Dictation uses the selected microphone. Remote speech recognition transmits audio, selected languages and vocabulary hints. When cleanup is enabled, the chosen text provider also processes the transcript and dictionary hints. These two provider choices are independent.
- Direct OpenAI mode connects to OpenAI. Self-hosted mode sends the selected task's data to the configured server, which relays it to OpenAI. The server operator can access that data. The included service has no accounts, billing database or request-body logging. Hosting infrastructure and upstream providers have their own logging and retention policies.
- Local models and supported Apple features process the selected task on the device. Model downloads and update checks involve network requests. To keep dictation content on the device, also use local cleanup or disable cleanup.

### Local settings and credentials

The app stores settings, prompts, device identifiers, vocabulary and replacement rules in its local application data directory. It saves personal access keys in the operating system credential store. Remove a saved key in **Keys & models**. Server operators can revoke a personal key by removing its digest from the approved list and restarting the server. An operator controls any additional records outside this software.

## Third-Party Services

### OpenAI API
- Users must comply with [OpenAI's Terms of Service](https://openai.com/policies/terms-of-use)
- OpenAI's API usage is subject to their [Privacy Policy](https://openai.com/policies/privacy-policy)

### Qwen3 (local rewrite)
- Optional on-device rewrite model (Qwen3-4B-Instruct-2507 Q4_K_M GGUF) downloaded by the user
- Text is processed locally via llama.cpp; it is not sent to Alibaba, Unsloth, or other cloud services
- Model license: [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0). Attribution: Qwen3-4B-Instruct-2507, https://huggingface.co/Qwen/Qwen3-4B-Instruct-2507
- GGUF conversion: [unsloth/Qwen3-4B-Instruct-2507-GGUF](https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF)
- Runtime: [llama.cpp](https://github.com/ggml-org/llama.cpp) (MIT) via [llama-cpp-2](https://crates.io/crates/llama-cpp-2)

### NVIDIA Parakeet (local dictation)
- Optional on-device speech-to-text model (Parakeet TDT 0.6B v3) downloaded by the user
- Audio is processed locally via sherpa-onnx; it is not sent to NVIDIA
- Model license: [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Attribution: NVIDIA Parakeet TDT 0.6B v3, https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3
- Runtime: [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0)

## Contact

For project inquiries, contact [LimTec GmbH](https://limtec.de/impressum), Halderstraße 16, 86150 Augsburg, Germany, at [info@limtec.de](mailto:info@limtec.de).

The data protection officer for LimTec GmbH is Heiner Dassow, LimTec GmbH, Halderstraße 16, 86150 Augsburg, Germany, +49 (0) 821 32871103, [datenschutz@limtec.de](mailto:datenschutz@limtec.de).

For questions about data processed by a self-hosted instance, contact its operator.
