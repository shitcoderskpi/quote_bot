# Quotehuna

Telegram bot that renders quoted messages as stickers.

## Installation

```bash
git clone --recursive https://github.com/shitcoderskpi/quote_bot.git
cd quote_bot
```

## Configuration

```bash
cp infra/.env.example infra/.env
```

Then fill in everything that is blank.

| Variable            | Description                                                                                                                                             |
|---------------------|---------------------------------------------------------------------------------------------------------------------------------------------------------|
| `TELEGRAM_API_ID`   | `api_id` from my.telegram.org. Used by the local Bot API server.                                                                                        |
| `TELEGRAM_API_HASH` | `api_hash` from my.telegram.org.                                                                                                                        |
| `BOT_TOKEN`         | Bot token from @BotFather.                                                                                                                              |
| `TEMPLATE`          | Directory with the `.scm` templates inside the generator container. Default: `/app/templates`.                                                          |
| `DPI`               | Default output resolution. Telegram displays stickers at 96 DPI, so higher values give a sharper image that Telegram downscales. Default: `300`.        |
| `BOT_API_URL`       | Bot API endpoint. With the bundled compose file this is `http://telegram-bot-api:8081`. (optional)                                                      |
| `LOG_LVL`           | Bot log level (optional).                                                                                                                               |
| `LOG_PATH`          | Log directory, relative to each service's working directory (`services/{LOG_PATH}`) (optional).                                                         |

## Build and deployment

### 1. Build once the Bot API binary

The fork's own Dockerfile only copies a prebuilt binary, so build it first:

```bash
./infra/build-tba.sh            # auto-detects podman or docker
./infra/build-tba.sh docker     # or force a runtime
```

This compiles the sources in a throwaway container and writes
`extern/telegram-bot-api/binaries/<arch>/telegram-bot-api`.
Check the result:

```bash
file extern/telegram-bot-api/binaries/amd64/telegram-bot-api
```

Re-run the script only when the submodule is updated. The submodule itself is never modified.

### 2. Start the stack

```bash
podman-compose -f infra/docker-compose.yml up --build -d
# or
docker compose -f infra/docker-compose.yml up --build -d
```

## Usage

Reply to a message with:

| Command         | Result                                                         |
|-----------------|----------------------------------------------------------------|
| `/q`            | Quote the replied message                                      |
| `/q x3`         | Quote the replied message and the next two (up to 50)          |
| `/q dark`       | Dark theme (`light` is the default)                            |
| `/q 150`        | Render at 150 DPI (clamped to 72-300)                          |
| `/q x3 dark 150`| Options can be combined in any order                           |

Consecutive messages from one sender are grouped: the name is shown on the first bubble, the avatar and
tail on the last. Multi-message quotes need the local Bot API server, because they use `getMessages`.

## Generator service

The generator (`services/generator`) consumes jobs from NATS JetStream, renders quote images on the
GPU (vello/wgpu) and pushes the results back. It is a SEDA pipeline: dequeue → scene workers
(protobuf decode, Steel template, Taffy layout, vello scene) → GPU workers (render + readback) →
encode workers (WebP, protobuf, zstd) → publishers.

### Configuration

All generator variables are optional; defaults in parentheses.

| Variable           | Description                                                                                     |
|--------------------|-------------------------------------------------------------------------------------------------|
| `NATS_URL`         | NATS endpoint (`nats://127.0.0.1:4222`).                                                        |
| `QUEUE_NAME`       | Incoming job stream (`generate:jobs`).                                                          |
| `RESULTS_QUEUE`    | Outgoing result stream (`generate:results`).                                                    |
| `DEAD_LETTER_QUEUE`| Stream retaining requests that produced terminal render errors (`generate:deadletter`).        |
| `TEMPLATE`         | Template directory (`templates/`). Must exist; validated at startup.                            |
| `DPI`              | Default DPI for requests without one (`300`).                                                   |
| `METRICS_ADDR`     | Prometheus endpoint (`127.0.0.1:9100`; empty disables).                                         |
| `SCENE_WORKERS`    | Static scene worker default (`2`); calibration overrides it when enabled.                       |
| `GPU_WORKERS`      | Static GPU worker default (`0` = one per adapter); calibration overrides it when enabled.       |
| `ENCODE_WORKERS`   | Static encode worker default (`3`); calibration overrides it when enabled.                      |
| `PUBLISH_CONNS`    | Publisher threads / NATS connections (`2`). Independent of worker calibration.                  |
| `BATCH_MAX`        | Maximum events a stage may pull per batch (`64`).                                               |
| `BATCH_INITIAL`    | Starting batching factor (`BATCH_MAX`). Starts maximal — an idle queue is drained just as fast, while a cold start avoids the per-event overhead of factor 1 — and the controller probes down from there. |
| `CALIBRATION_FILE` | Path of the calibration cache. Unset = calibration disabled and the static defaults above win.  |

### Worker-count calibration

Without `CALIBRATION_FILE` the service uses the static defaults above. With it set, the first
startup measures the real pipeline on a synthetic job mix (~45 s budget), sweeps worker counts with
coordinate descent and caches the winner keyed by a hardware fingerprint - later startups load it
instantly. `SCENE_WORKERS`/`GPU_WORKERS`/`ENCODE_WORKERS` only provide the static defaults used
when calibration is off, unavailable or fails; a calibration result always wins. A drift monitor
invalidates the cache if live throughput stops matching the calibrated expectation.

Incoming jobs are acknowledged only after their result has been published successfully. Terminal
render failures are also copied to the bounded dead-letter stream before the job is acknowledged.

Each stage pulls a SEDA batch from its incoming queue. A rate-driven batching controller samples
per-stage output, probes the factor up and down around the throughput knee, and adapts a separate
factor for the scene, GPU, encode and publish stages. Factors are pinned during calibration probes, exposed as
`generator_batch_factor`, and reset to `BATCH_MAX` when load suddenly drops.

### Template

Visual appearance is controlled by template files in services/generator/templates/:

| File        | Theme           |
|-------------|-----------------|
| light.scm   | Light (default) |
| dark.scm    | Dark            |

Templates use a Steel scheme to build a node layout tree with text, shapes, and gradients.
The script receives a payload variable with the quote details. Templates are compiled at startup,
so the service must be restarted to pick up edits.
The full DSL reference is documented in [services/generator/DSL.md](services/generator/DSL.md).

### Documentation

| Document                                        | Contents                                                        |
|-------------------------------------------------|-----------------------------------------------------------------|
| [services/generator/DSL.md](services/generator/DSL.md)                   | Template DSL reference.                                          |
| [services/generator/COVERAGE.md](services/generator/COVERAGE.md)         | Test coverage tooling.                                           |

## Development

### Tests

```bash
cd services/generator
cargo test --release                        # unit tests (~285) + golden snapshot test
UPDATE_SNAPSHOT=1 cargo test --test golden  # regenerate golden pixels after an intended change
```

The golden test pins the exact pixels of the full render path for a kitchen-sink request
(all text entities, spoiler, message grouping, non-integer DPI). GPU antialiasing is not
bit-deterministic, so pixels compare with a small per-byte tolerance;

### Benchmarks

```bash
cargo bench        # criterion: decode/template, layout, WebP+zstd, GPU roundtrip
```

### End-to-end harness

`tests/test_generator.py` exercises the running service over NATS — 16 render cases, image
validation, a `--load N` throughput gate and flamegraph profiling. It needs a local
`nats-server -js` and a running generator.
