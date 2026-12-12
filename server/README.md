# pasteAI server

A stateless Rust service for private deployments. When the desktop uses this server, rewrite requests, dictation hints and microphone audio pass through it to OpenAI. The OpenAI key stays on the server. The service has no accounts, database, billing, or request logging.

The [Rust builder](https://hub.docker.com/_/rust) and [Google Distroless runtime](https://github.com/GoogleContainerTools/distroless) both use Debian 13 for ABI compatibility. The `cc` image supplies glibc, `libgcc_s` and CA certificates without a shell or package manager. The server runs as UID/GID 65532 and supports a read-only root filesystem. Multi-architecture digests pin both images across amd64 and arm64.

## Run your own server

1. Generate a separate random key for each trusted client and store the original in a password manager. Give the client this key. Compute its SHA-256 digest without a trailing newline.

   ```sh
   client_key="$(openssl rand -hex 32)"
   printf '%s' "$client_key" | shasum -a 256
   ```

2. Set `OPENAI_API_KEY` in the server environment and `PASTEAI_KEY_SHA256` to the 64-character hex digest from the first column. Separate multiple digests with commas. Every authorized client can incur costs on the server's OpenAI account.
3. From the repository root, build and run the container.

   ```sh
   docker build -t pasteai-server server
   docker run --rm --read-only -p 127.0.0.1:8080:8080 \
     -e OPENAI_API_KEY -e PASTEAI_KEY_SHA256 pasteai-server
   ```

4. Terminate TLS at your reverse proxy and forward the `Authorization` header. Enable WebSocket upgrades on `/api/v1/transcription` and allow connections lasting up to 630 seconds. Keep credentials, request bodies and WebSocket frames out of proxy logs. Configure the desktop with your HTTPS origin and personal client key. To revoke access, remove that key's digest and restart the service.

Without either variable the server starts locked. Its API returns HTTP 503. Partial configuration and malformed digests fail startup. The Kubernetes deployment waits for the `pasteai-server-env` Secret so it can start with the correct credentials even on first sync. Restart the pod after changing the Secret.

## API

`GET /healthz` and `GET /readyz` report process health and readiness to serve the configured mode, including locked mode. They make no provider calls.

Both API routes require `Authorization: Bearer <personal key>` in the HTTP request headers. The WebSocket handshake checks the same key before accepting a connection.

### POST /api/v1/improve

Send JSON such as `{"text":"Helo","prompt":"Fix spelling"}` (maximum 256 KiB). The server uses [GPT-5.6 Luna](https://developers.openai.com/api/docs/models/gpt-5.6-luna) and returns `{"response":"Hello"}` or `{"error":{"message":"…"}}`.

### GET /api/v1/transcription (WebSocket)

Use one WSS connection per dictation. The server validates the first JSON text message before opening its own [OpenAI Realtime transcription](https://developers.openai.com/api/docs/guides/realtime-transcription) connection.

1. Send this session configuration. Only `languages` (1–64 lowercase two- or three-letter codes), `prompt` (up to 1,200 characters) and optional `keywords` (up to 50 nonempty terms of at most 64 characters each) may vary.

   ```json
   {
     "type": "session.update",
     "session": {
       "type": "transcription",
       "audio": {
         "input": {
           "format": {"type": "audio/pcm", "rate": 24000},
           "transcription": {
             "model": "gpt-transcribe",
             "languages": ["de", "en"],
             "prompt": "Desktop dictation",
             "keywords": ["pasteAI"]
           },
           "turn_detection": null
         }
       }
     }
   }
   ```

2. Wait for `session.updated`. Send `{"type":"input_audio_buffer.append","audio":"<base64>"}` for each chunk of mono 24 kHz signed 16-bit little-endian PCM. Each chunk holds 1–2,400 samples. The limit is 6,000 chunks, or 10 minutes at 100 ms per chunk.
3. Send `{"type":"input_audio_buffer.commit"}` once. The server forwards `input_audio_buffer.committed`, then `conversation.item.input_audio_transcription.completed` with the `transcript`. On failure, expect `error` or `conversation.item.input_audio_transcription.failed` with a sanitized `error.message`.

Close the socket to cancel. Client messages are limited to 32 KiB. The server times out after 15 seconds of inactivity or 630 seconds total.

Run `cargo test --locked --manifest-path server/Cargo.toml` to exercise the API against a local test endpoint without a provider key.
