# Copyright 2026 The Quotehuna Authors
# SPDX-License-Identifier: Apache-2.0

import argparse
import asyncio
import os
import signal
import subprocess
import sys
import time
import uuid
from dataclasses import dataclass, field, replace
from typing import Optional

import nats
import zstandard as zstd
from nats.errors import TimeoutError as NatsTimeout
from nats.js.errors import BadRequestError

import quote_pb2

NATS_URL = os.getenv("NATS_URL", "nats://127.0.0.1:4222")
JOBS_QUEUE = "generate:jobs"
RESULTS_QUEUE = "generate:results"
PUBLISH_CHUNK = 500
PROBE_INTERVAL = 5.0
WEBP_MAGIC_RIFF = b"RIFF"
WEBP_MAGIC_TAG = b"WEBP"

compressor = zstd.ZstdCompressor(level=9)
decompressor = zstd.ZstdDecompressor()


def uuid7() -> str:
    """UUIDv7: time-sortable, unique — the request id the generator echoes."""
    ms = time.time_ns() // 1_000_000
    b = bytearray(os.urandom(16))
    b[0:6] = ms.to_bytes(6, "big")
    b[6] = (b[6] & 0x0F) | 0x70
    b[8] = (b[8] & 0x3F) | 0x80
    return str(uuid.UUID(bytes=bytes(b)))


class Colors:
    GREEN = "\033[92m"
    RED = "\033[91m"
    YELLOW = "\033[93m"
    CYAN = "\033[96m"
    DIM = "\033[2m"
    RESET = "\033[0m"
    BOLD = "\033[1m"


def paint(color: str, text: str) -> str:
    return f"{color}{text}{Colors.RESET}"


@dataclass
class FakeForwardOrigin:
    username: str
    color_index: int = 0
    hidden: bool = False
    image_bytes: Optional[bytes] = None


@dataclass
class FakeReply:
    content: str
    username: Optional[str] = None
    color_index: int = 0
    entities: list = field(default_factory=list)
    is_quote: bool = False

    def __post_init__(self):
        nbytes = len(self.content.encode("utf-8"))
        for ent in self.entities:
            if ent["offset"] < 0 or ent["offset"] + ent["length"] > nbytes:
                raise ValueError(f"reply entity out of range: {ent} in {self.content!r}")


@dataclass
class FakeMessage:
    username: str
    content: str
    sender_index: int = 0
    color_index: int = 0
    user_status: Optional[str] = None
    user_role: Optional[str] = "member"
    entities: list = field(default_factory=list)
    image_bytes: Optional[bytes] = None
    forward: Optional[FakeForwardOrigin] = None
    reply: Optional[FakeReply] = None

    def __post_init__(self):
        # Entity offsets/lengths are byte offsets into the content: the bot
        # service converts Telegram's UTF-16 offsets before sending them.
        nbytes = len(self.content.encode("utf-8"))
        for ent in self.entities:
            if ent["offset"] < 0 or ent["offset"] + ent["length"] > nbytes:
                raise ValueError(f"entity out of range: {ent} in {self.content!r}")

    def to_pb(self) -> "quote_pb2.QuoteMessage":
        msg = quote_pb2.QuoteMessage(content=self.content)
        author = msg.author
        author.sender_index = self.sender_index
        author.color_index = self.color_index
        author.username = self.username
        if self.user_status is not None:
            author.user_status = self.user_status
        if self.user_role is not None:
            author.user_role = self.user_role
        if self.image_bytes is not None:
            author.image = self.image_bytes
        for ent in self.entities:
            pb_ent = msg.entities.add()
            pb_ent.type = ent["type"]
            pb_ent.offset = ent["offset"]
            pb_ent.length = ent["length"]
            if ent.get("language"):
                pb_ent.language = ent["language"]
        if self.forward is not None:
            msg.forward.author.username = self.forward.username
            msg.forward.author.color_index = self.forward.color_index
            msg.forward.hidden = self.forward.hidden
            if self.forward.image_bytes is not None:
                msg.forward.author.image = self.forward.image_bytes
        if self.reply is not None:
            reply = msg.reply
            if self.reply.username is not None:
                reply.author.username = self.reply.username
                reply.author.color_index = self.reply.color_index
                reply.content = self.reply.content
                if self.reply.is_quote:
                    reply.is_quote = True
            for ent in self.reply.entities:
                pb_ent = reply.entities.add()
                pb_ent.type = ent["type"]
                pb_ent.offset = ent["offset"]
                pb_ent.length = ent["length"]
                if ent.get("language"):
                    pb_ent.language = ent["language"]
        return msg


@dataclass
class FakeQuote:
    messages: list[FakeMessage]
    theme: str = "light"
    dpi: Optional[int] = None
    req_id: str = field(default_factory=uuid7)

    def with_fresh_id(self) -> "FakeQuote":
        """Same quote, new request id — for load tests that must not dedup."""
        return replace(self, req_id=uuid7())

    def to_protobuf_bytes(self) -> bytes:
        req = quote_pb2.QuoteRequest(theme=self.theme, req_id=self.req_id)
        if self.dpi is not None:
            req.dpi = self.dpi
        req.messages.extend(m.to_pb() for m in self.messages)
        return req.SerializeToString()

    def to_job(self) -> bytes:
        return compressor.compress(self.to_protobuf_bytes())


def solo(theme: str = "light", dpi: Optional[int] = None, **kw) -> FakeQuote:
    return FakeQuote([FakeMessage(**kw)], theme=theme, dpi=dpi)

def ent(content: str, sub: str, type_: str, **extra) -> dict:
    """Entity covering the first occurrence of `sub`, in UTF-8 byte offsets."""
    i = content.index(sub)
    return {
        "type": type_,
        "offset": len(content[:i].encode("utf-8")),
        "length": len(sub.encode("utf-8")),
        **extra,
    }


def reply_case(reply: FakeReply, theme: str = "light", **kw) -> FakeQuote:
    return solo(
        color_index=4,
        username="Reply User",
        content="this is one hell of the message",
        theme=theme,
        reply=reply,
        **kw,
    )


REPLY_LONG = (
    "This is bold text for important things; this reply is far too long to "
    "fit on one line of the bubble, so a plain reply must be cut with an "
    "ellipsis while a quote reply keeps every word of it."
)
REPLY_URL = "see https://example.com/a/very/long/path/that/keeps/going/and/going for details"
REPLY_SPOILER = "short start then " + "secret " * 20 + "end"

# Spoiler texts. Entity offsets and lengths are byte offsets into the content
# (the bot service converts Telegram's UTF-16 offsets), so for these ASCII
# strings the offsets are plain character counts.
SPOILER_LONG_PREFIX = (
    "The plan is to meet at the usual place and wait for everyone to "
)
SPOILER_LONG = (
    "arrive before we say anything about it, because the whole point "
    "is that nobody else should know that we already agreed on the "
    "details of the whole thing last week."
)
SPOILER_RUNS_PREFIX = "Look: "
SPOILER_RUNS = "secret sauce secret bold secret italic secret"
SPOILER_MULTI_FIRST = "First one is short."
SPOILER_MULTI_SECOND = (
    "Second one is much longer and wraps over "
    "more than a single line of the bubble, so it has to be feathered "
    "and masked on every line it touches."
)
SPOILER_MULTI_THIRD = "Third is short again."

# Manual visual cases for Telegram's `pre` entity. The bot converts Telegram's
# UTF-16 offsets to byte offsets before publishing them; these fixtures are
# ASCII, so Python string lengths are also their byte lengths.
PRE_BLOCK_CODE = (
    "fn main() {\n"
    '    let greeting = "hello, pre block";\n'
    '    println!("{greeting}");\n'
    "}"
)
PRE_BLOCK_BEFORE = "The following snippet should render as a block:\n"
PRE_BLOCK_AFTER = "\nThat should sit below the block."
PRE_BLOCK_UNICODE = 'print("héllo 🌍")'


def build_tests() -> dict[str, FakeQuote]:
    return {
        "basic": solo(
            color_index=3,
            username="Test User",
            content="Hello, this is a test message!",
        ),
        "dark_theme": solo(
            color_index=5,
            username="Dark Mode Fan",
            user_status="Premium",
            user_role="administrator",
            content="Testing dark theme rendering",
            theme="dark",
        ),
        "custom_dpi": solo(
            color_index=1,
            username="Hi-DPI User",
            content="Rendering at 150 DPI",
            dpi=150,
        ),
        "with_entities": solo(
            color_index=2,
            username="Entity User",
            content="Hello bold and italic world",
            entities=[
                {"type": "bold", "offset": 6, "length": 4},
                {"type": "italic", "offset": 15, "length": 6},
            ],
        ),
        "more_entities": solo(
            color_index=3,
            username="More Entities User",
            user_status="entities!",
            user_role="member",
            content="Spoiler text, code here, and underline!",
            entities=[
                {"type": "spoiler", "offset": 0, "length": 7},
                {"type": "code", "offset": 14, "length": 9},
                {"type": "underline", "offset": 29, "length": 9},
            ],
        ),
        "all_entities": solo(
            color_index=4,
            username="All Entities",
            content="b i u s code pre spoiler link mention emoji",
            entities=[
                {"type": "bold", "offset": 0, "length": 1},
                {"type": "italic", "offset": 2, "length": 1},
                {"type": "underline", "offset": 4, "length": 1},
                {"type": "strikethrough", "offset": 6, "length": 1},
                {"type": "code", "offset": 8, "length": 4},
                {"type": "pre", "offset": 13, "length": 3},
                {"type": "spoiler", "offset": 17, "length": 7},
                {"type": "text_link", "offset": 25, "length": 4},
                {"type": "mention", "offset": 30, "length": 7},
                {"type": "custom_emoji", "offset": 38, "length": 5},
            ],
        ),
        "long_text": solo(
            color_index=6,
            username="Verbose User",
            user_status="Long statusgvgv",
            content=(
                "This is a much longer message to test word wrapping and layout. "
                "The generator should handle multi-line text gracefully and produce "
                "a properly sized output image. Let's see how it does with a few "
                "more sentences to really push the wrapping logic. 🚀✨🔥"
            ),
        ),
        "no_avatar": solo(
            color_index=4,
            username="No Avatar User",
            content="User without a profile photo",
            image_bytes=b"",
        ),
        "forwarded": FakeQuote(
            [
                FakeMessage(
                    "Alice Smith",
                    "Forwarded from a known user",
                    sender_index=0,
                    color_index=2,
                    forward=FakeForwardOrigin(
                        username="Max Mustermann",
                        color_index=3,
                    ),
                ),
                FakeMessage(
                    "Alice Smith",
                    "Forwarded from a hidden user",
                    sender_index=0,
                    color_index=2,
                    forward=FakeForwardOrigin(
                        username="Anonymous",
                        hidden=True,
                    ),
                ),
            ]
        ),
        "multi_same_sender": FakeQuote(
            [
                FakeMessage("Alice Smith", "First message in the run", color_index=2),
                FakeMessage("Alice Smith", "Second message", color_index=2),
                FakeMessage("Alice Smith", "Third and last message", color_index=2),
            ]
        ),
        "multi_two_groups": FakeQuote(
            [
                FakeMessage("Alice Smith", "Hi!", sender_index=0, color_index=2),
                FakeMessage(
                    "Alice Smith", "Anyone around?", sender_index=0, color_index=2
                ),
                FakeMessage("Bob", "Yep, here", sender_index=1, color_index=5),
                FakeMessage("Bob", "What's up?", sender_index=1, color_index=5),
            ]
        ),
        "multi_alternating": FakeQuote(
            [
                FakeMessage("Alice Smith", "Question?", sender_index=0, color_index=2),
                FakeMessage("Bob", "Answer.", sender_index=1, color_index=5),
                FakeMessage("Alice Smith", "Thanks!", sender_index=0, color_index=2),
            ]
        ),
        "multi_entities": FakeQuote(
            [
                FakeMessage("Entity User", "plain text, no entities", color_index=1),
                FakeMessage(
                    "Entity User",
                    "Hello bold and italic world",
                    color_index=1,
                    entities=[
                        {"type": "bold", "offset": 6, "length": 4},
                        {"type": "italic", "offset": 15, "length": 6},
                    ],
                ),
                FakeMessage(
                    "Entity User",
                    "code here and a link",
                    color_index=1,
                    entities=[
                        {"type": "code", "offset": 0, "length": 4},
                        {"type": "text_link", "offset": 16, "length": 4},
                    ],
                ),
            ]
        ),
        "multi_roles": FakeQuote(
            [
                FakeMessage(
                    "Admin Person",
                    "Reminder: be nice",
                    sender_index=0,
                    color_index=3,
                    user_status="Moderator",
                    user_role="administrator",
                ),
                FakeMessage(
                    "Admin Person",
                    "Rules are pinned",
                    sender_index=0,
                    color_index=3,
                    user_status="Moderator",
                    user_role="administrator",
                ),
                FakeMessage(
                    "The Creator",
                    "Thanks all",
                    sender_index=1,
                    color_index=0,
                    user_status="Owner",
                    user_role="creator",
                ),
            ],
            theme="dark",
        ),
        "multi_avatar": FakeQuote(
            [
                FakeMessage("Pic User", "Message one", sender_index=0),
                FakeMessage("Pic User", "Message two", sender_index=0),
                FakeMessage("No Pic", "I have initials", sender_index=1, color_index=4),
            ]
        ),
        "multi_long": FakeQuote(
            [
                FakeMessage("Verbose User", f"Message number {i}", color_index=6)
                for i in range(5)
            ]
            + [
                FakeMessage(
                    "Verbose User",
                    "This is a much longer message to test word wrapping inside a group. "
                    * 3,
                    color_index=6,
                )
            ]
        ),
        "multi_hidpi": FakeQuote(
            [
                FakeMessage(
                    "Alice Smith", "High DPI, first", sender_index=0, color_index=2
                ),
                FakeMessage("Bob", "High DPI, second", sender_index=1, color_index=5),
            ],
            dpi=150,
        ),
        "spoiler_long": solo(
            color_index=3,
            username="Spoiler User",
            content=SPOILER_LONG_PREFIX + SPOILER_LONG,
            entities=[
                {
                    "type": "spoiler",
                    "offset": len(SPOILER_LONG_PREFIX),
                    "length": len(SPOILER_LONG),
                },
            ],
        ),
        "spoiler_runs": solo(
            color_index=4,
            username="Run Cutter",
            content=SPOILER_RUNS_PREFIX + SPOILER_RUNS + " end",
            entities=[
                {
                    "type": "spoiler",
                    "offset": len(SPOILER_RUNS_PREFIX),
                    "length": len(SPOILER_RUNS),
                },
                {
                    "type": "bold",
                    "offset": len(SPOILER_RUNS_PREFIX + "secret sauce secret "),
                    "length": len("bold"),
                },
                {
                    "type": "italic",
                    "offset": len(SPOILER_RUNS_PREFIX + "secret sauce secret bold secret "),
                    "length": len("italic"),
                },
            ],
        ),
        "spoiler_multiple": solo(
            color_index=5,
            username="Many Spoilers",
            content=(
                SPOILER_MULTI_FIRST
                + " "
                + SPOILER_MULTI_SECOND
                + " "
                + SPOILER_MULTI_THIRD
            ),
            entities=[
                {"type": "spoiler", "offset": 0, "length": len(SPOILER_MULTI_FIRST)},
                {
                    "type": "spoiler",
                    "offset": len(SPOILER_MULTI_FIRST) + 1,
                    "length": len(SPOILER_MULTI_SECOND),
                },
                {
                    "type": "spoiler",
                    "offset": len(SPOILER_MULTI_FIRST) + 1 + len(SPOILER_MULTI_SECOND) + 1,
                    "length": len(SPOILER_MULTI_THIRD),
                },
            ],
        ),
        "spoiler_edges": solo(
            color_index=6,
            username="Edge Spoiler",
            content="Hidden at the start, visible in the middle, hidden at the end",
            entities=[
                {
                    "type": "spoiler",
                    "offset": 0,
                    "length": len("Hidden at the start"),
                },
                {
                    "type": "spoiler",
                    "offset": len("Hidden at the start, visible in the middle, "),
                    "length": len("hidden at the end"),
                },
            ],
        ),
        "pre_block": solo(
            color_index=2,
            username="Pre Block User",
            content=PRE_BLOCK_CODE,
            entities=[
                {
                    "type": "pre",
                    "offset": 0,
                    "length": len(PRE_BLOCK_CODE),
                },
            ],
        ),
        "pre_block_with_context": solo(
            color_index=3,
            username="Pre Block Context",
            content=PRE_BLOCK_BEFORE + PRE_BLOCK_CODE + PRE_BLOCK_AFTER,
            entities=[
                {
                    "type": "pre",
                    "offset": len(PRE_BLOCK_BEFORE),
                    "length": len(PRE_BLOCK_CODE),
                },
            ],
        ),
        "pre_block_dark": solo(
            color_index=5,
            username="Dark Pre Block",
            content=PRE_BLOCK_BEFORE + PRE_BLOCK_CODE + PRE_BLOCK_AFTER,
            entities=[
                {
                    "type": "pre",
                    "offset": len(PRE_BLOCK_BEFORE),
                    "length": len(PRE_BLOCK_CODE),
                },
            ],
            theme="dark",
        ),
        "pre_block_unicode": solo(
            color_index=6,
            username="Unicode Pre Block",
            content=PRE_BLOCK_UNICODE,
            entities=[
                {
                    "type": "pre",
                    "offset": 0,
                    "length": len(PRE_BLOCK_UNICODE.encode("utf-8")),
                },
            ],
        ),
        "pre_block_language": solo(
            color_index=2,
            username="Language Pre Block",
            content=PRE_BLOCK_CODE,
            entities=[
                {
                    "type": "pre",
                    "offset": 0,
                    "length": len(PRE_BLOCK_CODE),
                    "language": "rust",
                },
            ],
        ),
        "reply_quote": solo(
            color_index=4,
            username="Reply User",
            content="Replying with a quote.",
            reply=FakeReply(
                username="Quoted User",
                color_index=1,
                content="The original message",
                entities=[{"type": "bold", "offset": 4, "length": 8}],
            ),
        ),
        "date_time_entity": solo(
            color_index=1,
            username="Time User",
            content="Meeting tomorrow at noon",
            entities=[{"type": "date_time", "offset": 8, "length": 8}],
        ),
        "reply_quote_dark": solo(
            color_index=4,
            username="Reply User",
            content="Replying with a quote.",
            theme="dark",
            reply=FakeReply(
                username="Quoted User",
                color_index=1,
                content="The original message",
                entities=[{"type": "bold", "offset": 4, "length": 8}],
            ),
        ),
        "reply_plain_long": reply_case(
            FakeReply(REPLY_LONG, username="Quoted User", color_index=1,
                      entities=[ent(REPLY_LONG, "bold text", "bold")])
        ),
        "reply_quote_long": reply_case(
            FakeReply(REPLY_LONG, username="Quoted User", color_index=1,
                      entities=[ent(REPLY_LONG, "bold text", "bold")],
                      is_quote=True)
        ),
        "reply_plain_short": reply_case(
            FakeReply("fits fine", username="Quoted User", color_index=2)
        ),
        "reply_plain_link": reply_case(
            FakeReply(REPLY_URL, username="Quoted User", color_index=3,
                      entities=[ent(REPLY_URL, "https://example.com/a/very/long/path/that/keeps/going/and/going", "url")])
        ),
        "reply_quote_link": reply_case(
            FakeReply(REPLY_URL, username="Quoted User", color_index=3,
                      entities=[ent(REPLY_URL, "https://example.com/a/very/long/path/that/keeps/going/and/going", "url")],
                      is_quote=True)
        ),
        "reply_plain_mono": reply_case(
            FakeReply("run cargo build --release now", username="Quoted User",
                      entities=[ent("run cargo build --release now", "cargo build", "code")])
        ),
        "reply_plain_spoiler_cut": reply_case(
            FakeReply(REPLY_SPOILER, username="Quoted User", color_index=5,
                      entities=[ent(REPLY_SPOILER, "secret " * 20, "spoiler")])
        ),
        "reply_plain_emoji_cut": reply_case(
            FakeReply("👨‍👩‍👧‍👦" * 40, username="Quoted User", color_index=6)
        ),
        "reply_plain_rtl": reply_case(
            FakeReply("שלום עולם " * 20, username="Quoted User", color_index=0)
        ),
        "reply_plain_newlines": reply_case(
            FakeReply("line one\nline two\nline three", username="Quoted User")
        ),
        "reply_plain_cyrillic": reply_case(
            FakeReply("Привіт, це дуже довге повідомлення, яке не поміститься в один рядок бульбашки",
                      username="Максим", color_index=2,
                      entities=[ent("Привіт, це дуже довге повідомлення, яке не поміститься в один рядок бульбашки", "Привіт", "bold")])
        ),
        "reply_plain_long_author": reply_case(
            FakeReply("short", username="An extremely long display name that should not stretch the bubble " * 2)
        ),
        "reply_plain_dark": reply_case(
            FakeReply(REPLY_LONG, username="Quoted User", color_index=1), theme="dark"
        ),
    }


def is_webp(data: bytes) -> bool:
    return data[:4] == WEBP_MAGIC_RIFF and data[8:12] == WEBP_MAGIC_TAG


def decode_result(raw: bytes) -> "quote_pb2.ResultImage":
    result = quote_pb2.ResultImage()
    result.ParseFromString(decompressor.decompress(raw))
    return result


async def await_result(sub, req_id: str, deadline: float):
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise NatsTimeout()
        raw = (await sub.next_msg(timeout=remaining)).data
        try:
            result = decode_result(raw)
        except Exception:
            return raw, None
        if result.req_id == req_id:
            return raw, result


async def run_test(
    nc, js, name: str, msg: FakeMessage, timeout: float, output_dir: Optional[str]
) -> bool:
    print(f"\n{'-' * 60}")
    print(f"  {Colors.BOLD}{Colors.CYAN}TEST: {name}{Colors.RESET}")
    print(f"{'-' * 60}")
    print(f"  theme    : {msg.theme}")
    print(f"  dpi      : {msg.dpi or 'default'}")
    print(f"  {paint(Colors.DIM, f'req_id   : {msg.req_id}')}")
    senders = len({m.sender_index for m in msg.messages})
    print(
        f"  messages : {len(msg.messages)} ({senders} sender{'s' if senders != 1 else ''})"
    )
    for i, m in enumerate(msg.messages):
        avatar = f"{len(m.image_bytes)}B" if m.image_bytes else "no"
        forwarded = (
            f", forwarded from {m.forward.username}" if m.forward is not None else ""
        )
        print(
            f"  [{i}] s{m.sender_index} {m.username}: {m.content[:40]!r}"
            f"{'...' if len(m.content) > 40 else ''} (avatar {avatar}, {len(m.entities)} entities"
            f"{forwarded})"
        )

    payload = msg.to_protobuf_bytes()
    compressed = compressor.compress(payload)
    print(
        f"\n  {paint(Colors.DIM, f'Payload   : {len(payload)} bytes PB -> {len(compressed)} bytes zstd')}"
    )

    sub = await nc.subscribe(RESULTS_QUEUE)
    try:
        t0 = time.monotonic()
        await js.publish(JOBS_QUEUE, compressed, headers={"Nats-Msg-Id": msg.req_id})
        print(f"  {paint(Colors.DIM, f'Pushed to : {JOBS_QUEUE}')}")
        print(
            f"  {paint(Colors.DIM, f'Waiting   : (timeout {timeout}s) ...')}",
            end="",
            flush=True,
        )

        try:
            raw, result = await await_result(sub, msg.req_id, t0 + timeout)
        except NatsTimeout:
            print(f"\r  {paint(Colors.RED, f'TIMEOUT - no response in {timeout}s')}")
            return False
        elapsed_ms = (time.monotonic() - t0) * 1000
    finally:
        await sub.unsubscribe()

    print(
        f"\r  {paint(Colors.DIM, f'Got result: {len(raw)} bytes in {elapsed_ms:.0f} ms')}    "
    )

    if result is None:
        print(f"  {paint(Colors.RED, 'DECOMPRESS/PARSE FAILED')}")
        return False

    if result.WhichOneof("outcome") == "error":
        print(f"  {paint(Colors.RED, f'Generator returned error: {result.error}')}")
        return False

    if not result.image:
        print(f"  {paint(Colors.RED, 'Missing image in response')}")
        return False

    img = result.image
    ok = True

    if result.req_id != msg.req_id:
        print(
            f"  {paint(Colors.RED, f'req_id mismatch: expected {msg.req_id}, got {result.req_id}')}"
        )
        ok = False

    webp = is_webp(img)
    print(
        f"  {paint(Colors.DIM, f'Image     : {len(img)} bytes ({'WebP' if webp else 'unknown'})')}"
    )
    print(f"  {paint(Colors.DIM, f'Header    : req_id={result.req_id}')}")
    print(f"  {paint(Colors.DIM, f'Roundtrip : {elapsed_ms:.0f} ms')}")

    if not webp:
        print(f"  {paint(Colors.RED, 'Image does not have WebP magic bytes')}")
        ok = False

    if output_dir:
        os.makedirs(output_dir, exist_ok=True)
        out_path = os.path.join(output_dir, f"{name}.webp")
        with open(out_path, "wb") as f:
            f.write(img)
        print(f"  {paint(Colors.DIM, f'Saved to  : {out_path}')}")

    if ok:
        print(f"  {paint(Colors.GREEN, 'PASSED')} ({elapsed_ms:.0f} ms)")
    else:
        print(f"  {paint(Colors.RED, 'FAILED')}")
    return ok


async def run_load_test(nc, js, total: int, idle_timeout: float) -> bool:
    print(
        f"\n{paint(Colors.BOLD + Colors.CYAN, f'Starting Load Test: {total} messages')}"
    )

    received = 0
    last_activity = time.monotonic()
    finished_at = 0.0
    done = asyncio.Event()

    async def on_result(_):
        nonlocal received, last_activity, finished_at
        received += 1
        last_activity = time.monotonic()
        if received % 1000 == 0:
            print(f"  Received {received} / {total} results...")
        if received >= total:
            finished_at = last_activity
            done.set()

    sub = await nc.subscribe(RESULTS_QUEUE, cb=on_result)
    base = solo(
        color_index=4,
        username="All Entities",
        content="b i u s code pre spoiler link mention emoji",
        entities=[
            {"type": "bold", "offset": 0, "length": 1},
            {"type": "italic", "offset": 2, "length": 1},
            {"type": "underline", "offset": 4, "length": 1},
            {"type": "strikethrough", "offset": 6, "length": 1},
            {"type": "code", "offset": 8, "length": 4},
            {"type": "pre", "offset": 13, "length": 3},
            {"type": "spoiler", "offset": 17, "length": 7},
            {"type": "text_link", "offset": 25, "length": 4},
            {"type": "mention", "offset": 30, "length": 7},
            {"type": "custom_emoji", "offset": 38, "length": 5},
        ],
    )

    async def send_one():
        quote = base.with_fresh_id()
        await js.publish(
            JOBS_QUEUE, quote.to_job(), headers={"Nats-Msg-Id": quote.req_id}
        )

    try:
        print(f"Publishing {total} jobs to '{JOBS_QUEUE}'...")
        start = time.monotonic()
        published = 0
        while published < total:
            batch = min(PUBLISH_CHUNK, total - published)
            await asyncio.gather(*(send_one() for _ in range(batch)))
            published += batch
            if published % 1000 < PUBLISH_CHUNK:
                print(f"  Published {published} / {total}...")

        print(
            paint(
                Colors.YELLOW,
                "All jobs published. Waiting for generator to finish processing...",
            )
        )
        last_activity = time.monotonic()
        while not done.is_set() and time.monotonic() - last_activity < idle_timeout:
            try:
                await asyncio.wait_for(done.wait(), timeout=0.5)
            except asyncio.TimeoutError:
                pass
    finally:
        await sub.unsubscribe()

    if received < total:
        print(
            paint(
                Colors.RED, f"Timeout waiting for results! Received {received}/{total}"
            )
        )
        return False

    elapsed = finished_at - start
    print(
        paint(
            Colors.GREEN,
            f"Successfully processed {total} jobs in {elapsed:.2f} seconds ({total / elapsed:.1f} msg/s).",
        )
    )
    return True


def start_flamegraph() -> subprocess.Popen:
    env = os.environ.copy()
    env.setdefault("TEMPLATE", "templates")
    print(
        paint(
            Colors.YELLOW,
            "Starting cargo flamegraph... (this may take a moment to build)",
        )
    )
    return subprocess.Popen(
        ["cargo", "flamegraph"],
        cwd="services/generator",
        env=env,
        start_new_session=True,
    )


def signal_group(proc: subprocess.Popen, sig: int):
    try:
        os.killpg(proc.pid, sig)
    except ProcessLookupError:
        pass


async def stop_flamegraph(proc: subprocess.Popen, grace: float = 60.0):
    print(paint(Colors.YELLOW, "Stopping cargo flamegraph to generate SVG..."))
    signal_group(proc, signal.SIGINT)
    try:
        await asyncio.wait_for(asyncio.to_thread(proc.wait), timeout=grace)
    except asyncio.TimeoutError:
        print(paint(Colors.RED, "Flamegraph did not exit in time, terminating"))
        signal_group(proc, signal.SIGTERM)
        try:
            await asyncio.wait_for(asyncio.to_thread(proc.wait), timeout=10)
        except asyncio.TimeoutError:
            signal_group(proc, signal.SIGKILL)
            await asyncio.to_thread(proc.wait)
        return
    print(
        paint(Colors.GREEN, "Flamegraph generated at services/generator/flamegraph.svg")
    )


async def wait_until_ready(
    nc, js, proc: Optional[subprocess.Popen], timeout: float
) -> bool:
    print(
        paint(
            Colors.YELLOW, f"Waiting for generator to come up (up to {timeout:g}s)..."
        )
    )
    started = time.monotonic()
    deadline = started + timeout
    sub = await nc.subscribe(RESULTS_QUEUE)
    try:
        while True:
            if proc is not None and proc.poll() is not None:
                print(
                    paint(
                        Colors.RED,
                        f"Generator process exited early with code {proc.returncode}",
                    )
                )
                return False
            now = time.monotonic()
            if now >= deadline:
                print(paint(Colors.RED, "Timed out waiting for generator"))
                return False
            probe = solo(color_index=3, username="Probe", content="probe")
            await js.publish(
                JOBS_QUEUE, probe.to_job(), headers={"Nats-Msg-Id": probe.req_id}
            )
            try:
                await await_result(
                    sub, probe.req_id, min(now + PROBE_INTERVAL, deadline)
                )
                break
            except NatsTimeout:
                print(
                    f"\r  {paint(Colors.DIM, f'still waiting... {time.monotonic() - started:.0f}s')}",
                    end="",
                    flush=True,
                )
        while True:
            try:
                await sub.next_msg(timeout=1.0)
            except NatsTimeout:
                break
    finally:
        await sub.unsubscribe()
    print(
        f"\r{paint(Colors.GREEN, f'Generator ready after {time.monotonic() - started:.0f}s')}          "
    )
    return True


async def ensure_streams(js):
    for queue in (JOBS_QUEUE, RESULTS_QUEUE):
        try:
            await js.add_stream(name=queue, subjects=[queue])
        except BadRequestError:
            pass


def parse_args():
    parser = argparse.ArgumentParser(description="Test generator service locally")
    parser.add_argument("--nats-url", default=NATS_URL)
    parser.add_argument("--timeout", type=float, default=10)
    parser.add_argument("--save-images", action="store_true")
    parser.add_argument("--output-dir", default="tests/output")
    parser.add_argument("--test", default=None)
    parser.add_argument("--load", type=int, default=0)
    parser.add_argument("--startup-timeout", type=float, default=900)
    parser.add_argument("--flamegraph", action="store_true")
    parser.add_argument("--list", action="store_true")
    return parser.parse_args()


async def main() -> int:
    args = parse_args()
    tests = build_tests()

    if args.list:
        print("Available tests:")
        for name in tests:
            print(f"  - {name}")
        return 0

    if args.test and args.test not in tests:
        print(
            paint(
                Colors.RED,
                f"Unknown test '{args.test}'. Use --list to see available tests.",
            )
        )
        return 1

    print(paint(Colors.BOLD, "Generator Service Test Harness"))
    print(f"NATS: {args.nats_url}")

    try:
        nc = await nats.connect(args.nats_url)
        js = nc.jetstream()
        await ensure_streams(js)
    except Exception as e:
        print(paint(Colors.RED, f"Cannot connect to NATS at {args.nats_url}: {e}"))
        return 1

    print(paint(Colors.GREEN, "NATS connected"))

    try:
        if args.load > 0:
            generator_proc = None
            if args.flamegraph:
                generator_proc = start_flamegraph()
            try:
                if not await wait_until_ready(
                    nc, js, generator_proc, args.startup_timeout
                ):
                    return 1
                try:
                    await js.purge_stream(RESULTS_QUEUE)
                except Exception:
                    pass
                ok = await run_load_test(nc, js, args.load, args.timeout)
            finally:
                if generator_proc:
                    await stop_flamegraph(generator_proc)
            return 0 if ok else 1

        selected = {args.test: tests[args.test]} if args.test else tests
        output_dir = args.output_dir if args.save_images else None

        passed = failed = 0
        for name, msg in selected.items():
            if await run_test(nc, js, name, msg, args.timeout, output_dir):
                passed += 1
            else:
                failed += 1

        color = Colors.GREEN if failed == 0 else Colors.RED
        suffix = f"  {paint(Colors.RED, f'({failed} failed)')}" if failed else ""
        print(f"\n{'=' * 60}")
        print(f"  {paint(color, f'{passed}/{passed + failed} passed')}{suffix}")
        print("=" * 60)
        return 0 if failed == 0 else 1
    finally:
        await nc.close()


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
