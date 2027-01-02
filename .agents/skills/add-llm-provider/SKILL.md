---
name: add-llm-provider
description: Add or verify a local or hosted LLM provider for Didakt AI Chat. Use for provider discovery, authentication, routing, streamed paper answers, or provider-specific failure recovery.
---

# Add a Didakt AI Chat provider

## Establish the contract

Compare the provider's current API documentation with maintained clients such as Aider and OpenCode.
Check the actual authentication, model discovery, streaming and structured output paths. Record which
data leaves the device, which endpoint receives it, and what happens if the model disappears.

Trace `app/src/assistant/provider_login.rs`, `provider_profile.rs`, `provider_settings.rs` and `provider_api.rs`
before editing. Keep one owner for the registry, settings, picker and routing when providers land together.
Agree on the exact shared base and isolate each adapter and its tests. Exercise existing Codex and Claude
routes after adding a row. A positional navigation test can silently start selecting a different provider.

Keep stable model IDs separate from display labels and transport selectors. Persist provider, model and
credential source in preferences. Keep secrets out of preferences, URLs, captures, logs and error messages.
Recheck the selected profile before each request, including pagination and inference. Follow the existing
`send_request` admission pattern so a changed profile stops dispatch without holding a lock over network I/O.
Fail visibly if the selected route fails. Never silently substitute a model, account or provider.

## Apply the relevant provider lessons

### Local Ollama

- Follow `app/src/assistant/ollama.rs`. Skip cloud login and API keys. Use numeric loopback on port 11434
  with proxies and redirects disabled. Check `/api/tags` and `/api/show` for installed completion models.
  Reject cloud selectors, remote metadata and embedding-only models. A local endpoint can expose cloud aliases.
- Repeat the capability and locality check immediately before sending paper text. An alias can change
  after discovery. Force `:local` on show and chat requests and keep the suffix out of the picker and saved ID.
  Test a missing model, a remote alias and a stopped service. Assert that rejected models receive no paper.
- Parse NDJSON across arbitrary byte boundaries, including split UTF-8. Bound metadata and stream size.
  Reject errors, truncation and missing completion. Cancel by dropping the request future.

### Local OpenCode service

- Follow `app/src/assistant/opencode.rs`. Paper text goes to the OpenCode service on this device, which
  sends it to the selected model's provider. Read the address and password from `service.json` in
  OpenCode's state folder for each operation. Accept only plain HTTP on a loopback host.
- Use `/api/experimental/generate/text`. It runs without a session, so paper text cannot reach OpenCode's
  tools or files. Avoid the session endpoints and the `opencode` command.
- The endpoint takes one prompt string and returns one reply without token counts. Put the schema in the
  prompt and repeat the format after the input, because a question can ask for another one. Cut the reply
  to its outermost JSON object before the shared parser checks it.
- Map failures from the HTTP status and the `reason` field. Discard the raw `message`.

### Hosted Gemini

- Follow `app/src/assistant/provider_api/gemini.rs`. Offer a new key, a saved Keychain key or
  `GEMINI_API_KEY` inherited when Didakt starts. Send the key only in the sensitive `x-goog-api-key` header.
- Bound pages and total bytes for `v1beta/models`. Follow `nextPageToken`, strip `models/`, and intersect
  `generateContent` results with supported structured text models. Media generators can advertise the
  same method. Revalidate the selected ID before dispatch.
- Use `streamGenerateContent?alt=sse`, `systemInstruction`, the grounded user input with history and
  `responseJsonSchema`. Ignore thought parts. Require a successful `STOP` before accepting the answer.
  Test blocked output, quota, invalid key, access denial, unavailable model and network failure.
  HTTP 400 can carry `API_KEY_INVALID`. Read machine reasons and discard raw diagnostics.

## Plan live verification early

Own the end-to-end test. When inference is in scope, check existing permissions at the start.
If permission is missing, ask once up front for the specific provider and
account, synthetic data destination, request limit and cost ceiling. For example, propose up to three
Copilot Auto requests using the existing sign-in and included quota only. Explain any quota use.
Prior approvals for other tasks do not carry over. Keep working offline while awaiting a decision.

Use the supported sign-in without extracting credentials. Involve the user only for missing consent
or an unavoidable account action, then resume testing yourself. Downloads and paid overage require
separate approval. If you cannot enforce the agreed limits, stop live testing and record the blocker.

## Exercise failures offline

1. Use a disposable library and explicit PDF path, a fake key for hosted mocks and loopback-only networking.
   Check the mock port is free. On macOS the sandbox rule accepts `localhost:11434` while the adapter
   connects to `127.0.0.1:11434`. Keep real profiles and credentials out of the fixture.
2. Drive the app through `/login`, selection, a question with a known page answer, a follow-up, restart
   and `/model`. Verify system instructions and user input arrive separately, history arrives once, and
   streamed text reaches the UI. Validate the final answer with the shared schema, parser and supplied pages.
3. Cancel mid-stream, check the socket closes and no turn is saved, then retry. Inject malformed output,
   stale settings and provider failures. Check draft retention, recovery and absence of leaked secrets.
   Inspect wide, compact and short terminals. Empty pickers should reserve no list rows. Align wrapped
   errors with the heading, leave one gap and keep status separate.

## Run an authorized live question yourself

1. Launch the actual candidate in a private headless terminal, such as a separate tmux socket.
   Reuse the synthetic setup from `app/tests/pdf_terminal.py` and `app/tests/fixtures/pixel-smoke.pdf` with
   explicit temporary library and PDF paths, private clipboard shims and the real approved provider.
   Leave personal papers, drafts and running previews untouched.
2. Select the intended account and model in Didakt. Before each send, verify the route and any
   applicable quota and spending limits. One owner tracks the budget across retries and resumes.
   Share the remaining allowance with reviewers to prevent duplicate calls. Record each
   attempt before dispatch, including failures. Disable automatic retries if they could exceed the cap.
3. Ask a checkable question such as “Which three sites appear on page 1? Cite the page.” Watch the
   stream in AI Chat and verify the final answer names Ridge, Coast and Basin and cites page 1.
   Check the selected route against provider events. For Copilot Auto, distinguish the virtual
   `auto` marker from a concrete model choice and correlate usage with the answer.
4. On failure, trace sanitized event types and validation outcomes. Never log raw provider payloads.
   Reproduce the failure in a mock, add a regression test and reserve a live request to repeat the
   same question after the fix. Stop on success or when the budget runs out. Clean up the private session.
5. Report mock results, live access, answer accuracy and preview revision separately. Record the tested
   build, attempts used and any unverified behavior. A mock cannot establish free-tier availability.

A local Llama 3.2 3B run produced zero correct cited answers across ten synthetic questions despite
successful transport. A direct plain-text control answered correctly and a structured control returned
empty passages. When this happens, compare the same excerpt and question with and without the schema,
then inspect the actual app prompt and citations. Keep the cause open until isolated.
