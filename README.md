# Quotehuna

A Telegram bot that turns quoted messages into stickers.

Reply to a message with `/q` and get it back as a clean, Telegram-style quote bubble, in light or
dark, with the original avatar, formatting, and forward origin. Rendering runs on the GPU, and
the look of every quote is defined by small, hackable [templates](#templates).

## Features

- **Quote a message or a whole run of them.** Up to 50 messages per image, with consecutive messages from the same sender grouped into one stack.
- **Reply info and reply quotes.** Replies, quotes and reply quotes are all supported, with reply info shown _when it's available_.
- **Browser-grade rendering.** Text layout and drawing give you close to the flexibility and fidelity of a browser, thanks to [vello](https://github.com/linebender/vello).
- **Light and dark themes**, with adjustable output resolution.
- **Avatars, roles and statuses.** Avatars are a photo or generated initials. Also supported: user roles, statuses, and forwarded-from labels.
- **Templates in [Scheme](https://www.scheme.org/).** Restyle an existing layout or build a new theme without touching the Rust code.

### Rich text

Telegram entity types supported:

| Category          | Entity types                                                   |
|-------------------|----------------------------------------------------------------|
| Inline formatting | `bold`, `italic`, `underline`, `strikethrough`, `spoiler`      |
| Code              | `code`, `pre`                                                  |
| Links             | `text_link`, `url`, `email`, `phone_number`                    |
| Mentions and tags | `mention`, `text_mention`, `hashtag`, `cashtag`, `bot_command` |
| Quotes            | `blockquote`, `expandable_blockquote`                          |
| Date and time     | `date_time`                                                    |

Each entity is styled by a **rule set** you write in the template. Rules can restyle a kind, replace its styling 
entirely, or wrap it in your own layout node:

See [services/generator/DSL.md](services/generator/DSL.md) for the full reference.

## How it works

The bot turns a `/q` command into a render job and publishes it to NATS. The generator service
picks it up, evaluates a template against the quote data, lays it out, renders it on the GPU,
encodes it, and publishes the result, which the bot sends back as a sticker.

If a CPU rasterizer is available and `ALLOW_CPU` is set to `true`, the generator can render on
the CPU as well.

## Quick start

### Requirements

- Docker or Podman, with Compose
- A Telegram `api_id` and `api_hash` from [my.telegram.org](https://my.telegram.org)
- A bot token from [@BotFather](https://t.me/BotFather)
- A GPU with a [wgpu](https://wgpu.rs)-compatible adapter on the host running the generator

### 1. Clone

```bash
git clone --recursive https://github.com/shitcoderskpi/quote_bot.git
cd quote_bot
```

### 2. Configure

```bash
cp infra/.env.example infra/.env
```

Then fill in the blank values:

| Variable            | Description                                                                                                                                   |
|---------------------|-----------------------------------------------------------------------------------------------------------------------------------------------|
| `TELEGRAM_API_ID`   | `api_id` from my.telegram.org. Used by the local Bot API server.                                                                              |
| `TELEGRAM_API_HASH` | `api_hash` from my.telegram.org.                                                                                                              |
| `BOT_TOKEN`         | Bot token from @BotFather.                                                                                                                    |
| `TEMPLATE`          | Directory with the `.scm` templates inside the generator container. Default: `/app/templates`.                                                |
| `DPI`               | Default output resolution. Telegram shows stickers at 96 DPI, so higher values give a sharper image that Telegram downscales. Default: `300`. |
| `BOT_API_URL`       | Bot API endpoint. With the bundled compose file this is `http://telegram-bot-api:8081`. (optional)                                            |
| `LOG_LVL`           | Bot log level. (optional)                                                                                                                     |
| `LOG_PATH`          | Log directory, relative to each service's working directory (`services/{LOG_PATH}`). (optional)                                               |

### 3. Build the Bot API binary

The stack runs a local Bot API server, which is needed for multi-message quotes. The fork's
Dockerfile only copies a prebuilt binary, so build it once first:

```bash
./infra/build-tba.sh            # auto-detects podman or docker
./infra/build-tba.sh docker     # or force a runtime
```

This compiles the sources in a throwaway container and writes
`extern/telegram-bot-api/binaries/<arch>/telegram-bot-api`. Re-run it only when the submodule is
updated. The submodule itself is never modified.

### 4. Start

```bash
docker compose -f infra/docker-compose.yml up --build -d
# or
podman-compose -f infra/docker-compose.yml up --build -d
```

## Usage

Reply to a message with a command:

| Command          | Result                                                |
|------------------|-------------------------------------------------------|
| `/q`             | Quote the replied message                             |
| `/q x3`          | Quote the replied message and the next two (up to 50) |
| `/q dark`        | Dark theme (`light` is the default)                   |
| `/q 150`         | Render at 150 DPI (clamped to 72-300)                 |
| `/q x3 dark 150` | Options can be combined in any order                  |

Consecutive messages from one sender are grouped: the name is shown on the first bubble, the avatar
and tail on the last. Multi-message quotes use `getMessages`, which needs the local Bot API server.

## Templates

Every quote is drawn from a template. A template is a Scheme script that receives the quote data
as `payload` and returns a layout tree of text, shapes, gradients and images. Themes live in
`services/generator/templates/`:

| File        | Theme           |
|-------------|-----------------|
| `light.scm` | Light (default) |
| `dark.scm`  | Dark            |

To change a theme, edit its file. To add one, drop a new `.scm` file in the directory and use its
name in the command (`/q mytheme`). Templates are compiled at startup, so restart the generator
after changing them.

Entity styling (see [Rich text](#rich-text)) is done with rule sets defined at the top level of
the template.

## Generator service

The generator consumes render jobs from NATS JetStream, draws them on the GPU and publishes the
results. It is built as a SEDA pipeline: each step is an independent stage with its own queue,
worker pool and batch size, so a slow stage applies backpressure instead of stalling the whole
service, and each stage can be scaled and tuned on its own.

Stages pull work in batches, and batch sizes adapt to the load. A job is acknowledged only after
its result has been published. Requests that fail with a terminal render error are also copied to
a dead-letter stream.

### Configuration

All generator variables are optional; defaults are in parentheses.

| Variable            | Description                                                                              |
|---------------------|------------------------------------------------------------------------------------------|
| `NATS_URL`          | NATS endpoint (`nats://127.0.0.1:4222`).                                                 |
| `QUEUE_NAME`        | Incoming job stream (`generate:jobs`).                                                   |
| `RESULTS_QUEUE`     | Outgoing result stream (`generate:results`).                                             |
| `DEAD_LETTER_QUEUE` | Stream retaining requests that produced terminal render errors (`generate:deadletter`).  |
| `TEMPLATE`          | Template directory (`templates/`). Must exist; validated at startup.                     |
| `DPI`               | Default DPI for requests without one (`300`).                                            |
| `METRICS_ADDR`      | Prometheus endpoint (`127.0.0.1:9100`; empty disables).                                  |

<details>
<summary>Performance tuning</summary>

| Variable           | Description                                                                                                                |
|--------------------|----------------------------------------------------------------------------------------------------------------------------|
| `SCENE_WORKERS`    | Scene worker count (`2`).                                                                                                  |
| `GPU_WORKERS`      | GPU worker count (`0` = one per adapter).                                                                                  |
| `ENCODE_WORKERS`   | Encode worker count (`3`).                                                                                                 |
| `PUBLISH_CONNS`    | Publisher threads / NATS connections (`2`).                                                                                |
| `BATCH_MAX`        | Maximum events a stage may pull per batch (`64`).                                                                          |
| `BATCH_INITIAL`    | Starting batch size (`BATCH_MAX`). The controller adjusts it from there.                                                   |
| `ALLOW_CPU`        | Whether to allow software rasterizers (e.g. [`llvmpipe`](https://docs.mesa3d.org/drivers/llvmpipe.html)), false by default |
| `CALIBRATION_FILE` | Path of the calibration cache. Unset disables calibration and the static worker counts apply.                              |

With `CALIBRATION_FILE` set, the first startup measures the real pipeline on a synthetic job mix
(about 45 seconds), finds the best worker counts for the hardware and caches them. Later startups
load the cache instantly, and a drift monitor discards it if live throughput stops matching. A
calibration result always overrides the static worker counts above.

Current batch sizes are exported as the `generator_batch_factor` metric.

</details>

## Development

```bash
cd services/generator
cargo test
UPDATE_SNAPSHOT=1 cargo test golden
cargo bench
```

The golden test pins the pixels of the full render path for a request that exercises every
text entity, spoilers, message grouping and a noninteger DPI. GPU antialiasing is not
bit-deterministic, so pixels are compared with a small per-byte tolerance.

`tests/test_generator.py` is an end-to-end manual harness that drives a running generator over NATS:
render cases, image validation, a load test (`--load N`) and flamegraph profiling. It needs a
local running NATS server and a running generator.

## Documentation

| Document                                                         | Contents                    |
|------------------------------------------------------------------|-----------------------------|
| [services/generator/DSL.md](services/generator/DSL.md)           | Template language reference |
| [services/generator/COVERAGE.md](services/generator/COVERAGE.md) | Test coverage tooling       |

## License

Licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution.

Third-party dependency licenses:
* [THIRD_PARTY_LICENSES.html](services/generator/THIRD_PARTY_LICENSES.html)
* [services/bot/third_party/go-licenses/*](services/bot/third_party/go-licenses)