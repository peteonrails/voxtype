# Worker config protocol fixtures

voxtype starts the worker with `--config-json`, the engine's config section
serialized by voxtype (`src/transcribe/gguf_subprocess.rs`). The worker
deserializes it into its own mirror types (`src/config.rs`). Each file here
holds the keys the worker reads for one engine:

- `default`: what voxtype sends for a default config section, minus `model`
- `sample`: a non-default section, every key the worker reads

Both sides test against these files instead of against each other's types:
`tests/gguf_worker_protocol.rs` in voxtype checks that voxtype serializes
exactly these values, and the worker's `config.rs` tests check that it reads
them and that its own defaults agree. The worker cannot depend on voxtype for
this: voxtype links whisper-rs, whose ggml collides with transcribe.cpp's.
