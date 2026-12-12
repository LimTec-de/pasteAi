# pasteAI server

A stateless Rust service for private deployments. It sends rewrite requests and dictation hints to OpenAI. Audio goes directly from the desktop to OpenAI using a short-lived transcription credential. The service has no accounts, database, billing, or request logging.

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

4. Terminate HTTPS at your reverse proxy and forward the `Authorization` header. Keep request bodies and credentials out of proxy logs. Configure the desktop with your HTTPS origin and personal client key. To revoke access, remove that key's digest and restart the service.

Without either variable the server starts locked. Its API returns HTTP 503. Partial configuration and malformed digests fail startup. The Kubernetes deployment waits for the `pasteai-server-env` Secret so it can start with the correct credentials even on first sync. Restart the pod after changing the Secret.

## HTTP contract

`GET /healthz` and `GET /readyz` report process health and readiness to serve the configured mode, including locked mode. They make no provider calls.

Both POST routes require `Authorization: Bearer <personal key>` and JSON bodies up to 256 KiB. Errors use `{"error":{"message":"…"}}`.

| Path | Example request | Response |
| --- | --- | --- |
| `/api/v1/improve` | `{"text":"Helo","prompt":"Fix spelling"}` | `{"response":"Hello"}` |
| `/api/v1/transcription` | `{"languages":["de","en"],"prompt":"Desktop dictation","keywords":["pasteAI"]}` | `{"value":"…"}` |

The server uses [GPT-5.6 Luna](https://developers.openai.com/api/docs/models/gpt-5.6-luna) for rewrites and [GPT-Transcribe](https://developers.openai.com/api/docs/models/gpt-transcribe) for committed speech. The transcription route accepts up to 1,200 prompt characters and 50 optional keywords of up to 64 characters each.

Run `cargo test --locked --manifest-path server/Cargo.toml` to exercise the API against a local test endpoint without a provider key.
