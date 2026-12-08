# Template DSL Reference

Templates are full [Scheme](https://www.scheme.org/) programs, run by the embedded
[Steel](https://github.com/mattwparas/steel) interpreter. The template's last expression must
evaluate to a `node`, which becomes the rendered layout tree.

> [!TIP]
> Because templates are real Scheme, you can `(define)` your own helper functions and use
> conditionals and list operations freely. The functions below are just the registered
> building blocks - everything Scheme gives you is available.

Each section below corresponds to a module in `src/templater/functions/`:
[units](src/templater/functions/units.rs), [colors](src/templater/functions/colors.rs),
[paints](src/templater/functions/paints.rs), [shapes](src/templater/functions/shapes.rs),
[nodes](src/templater/functions/nodes.rs), [style](src/templater/functions/style.rs),
[text](src/templater/functions/text.rs), [entities](src/templater/functions/entities.rs).

**Contents:** [Payload](#payload) · [Units](#units) · [Colors](#colors) · [Paints](#paints) ·
[Shapes](#shapes) · [Nodes](#node-constructors) · [Text](#text-content-mods) ·
[Entity rules](#entity-rules) · [Style](#style)

---

## Payload

The quote data is bound to the global `payload` hash. Read a key with:

```scheme
(get-payload HASH 'key default-value)
```

Missing keys evaluate to the given default instead of raising an error. Messages are hashes
too, so inside a per-message function the call looks like `(get-payload m 'username "")`.

### Top-level keys

| Key        | Type           | Description                                         |
|------------|----------------|-----------------------------------------------------|
| `messages` | list of hashes | The quoted messages, in order                       |
| `theme`    | string         | Requested theme name (the file stem, e.g. `"dark"`) |

### Per-message keys

| Key                   | Type   | Description                                                                        |
|-----------------------|--------|------------------------------------------------------------------------------------|
| `username`            | string | Author's display name                                                              |
| `user_status`         | string | Author's status; **absent if the user has none**                                   |
| `user_role`           | string | Author's role (`"member"`, `"administrator"`, `"creator"`, ...); **may be absent** |
| `content`             | string | Message text                                                                       |
| `entities`            | list   | Rich-text entities for `content`; may be empty (see [Entities](#entities))         |
| `image`               | string | Avatar photo, JPEG; **absent when the user has no photo**                          |
| `avatar_initials`     | string | Initials derived from `username` (up to two, upper-case)                           |
| `avatar_color_top`    | string | Avatar gradient top color (hex, derived from the peer color index)                 |
| `avatar_color_bottom` | string | Avatar gradient bottom color (hex)                                                 |
| `name_color`          | string | Username color (hex)                                                               |
| `group_start`         | bool   | `#t` on the first message of a group from one sender                               |
| `group_end`           | bool   | `#t` on the last message of a group from one sender                                |

### Forwarded-message keys

When a message has a forward origin, the following keys are also available in its
payload hash:

| Key                             | Type   | Description                                                                |
|---------------------------------|--------|----------------------------------------------------------------------------|
| `forwarded_username`            | string | Display name of the original author, chat, or channel                      |
| `forwarded_hidden`              | bool   | `#t` when the original author is hidden                                    |
| `forwarded_image`               | string | Original author's avatar photo as JPEG data; absent when there is no photo |
| `forwarded_avatar_initials`     | string | Initials derived from `forwarded_username` (up to two, upper-case)         |
| `forwarded_avatar_color_top`    | string | Original avatar gradient top color (hex)                                   |
| `forwarded_avatar_color_bottom` | string | Original avatar gradient bottom color (hex)                                |
| `forwarded_name_color`          | string | Original author's name color (hex)                                         |

All forwarded-message keys are absent when the message was not forwarded. A template
can therefore detect and render a forward origin with a default value:

```scheme
(define name (get-payload m 'forwarded_username ""))
(if (equal? name "")
  #f
  (text "Forwarded from" (size (pt 13))))
```

### Reply-quote keys

When a message quotes another message, the `reply` key holds a hash describing the
quoted message. It is absent otherwise.

| Key                   | Type   | Description                                                   |
|-----------------------|--------|---------------------------------------------------------------|
| `username`            | string | Author of the quoted message                                  |
| `color_index`         | number | Peer color index of the quoted author                         |
| `name_color`          | string | Username color for the quoted author (hex)                    |
| `avatar_initials`     | string | Initials derived from `username`                              |
| `avatar_color_top`    | string | Avatar gradient top color (hex)                               |
| `avatar_color_bottom` | string | Avatar gradient bottom color (hex)                            |
| `image`               | string | Quoted author's avatar photo, JPEG; absent when there is none |
| `content`             | string | Quoted text                                                   |
| `entities`            | list   | Rich-text entities for the quoted text; may be absent         |

```scheme
(define reply (get-payload m 'reply #f))
(if reply
  (text (get-payload reply 'content "") (size (pt 15)))
  #f)
```

### Entities

Each item of `entities` describes one formatted range of `content`:

| Field      | Description                                                           |
|------------|-----------------------------------------------------------------------|
| `type`     | Entity kind, such as `"bold"` or `"pre"` (see [kinds](#entity-kinds)) |
| `offset`   | Start of the range, in **bytes** from the start of `content`          |
| `length`   | Length of the range, in **bytes**                                     |
| `language` | For `pre` only, the programming language; may be absent               |

> [!IMPORTANT]
> The generator expects **byte offsets into the UTF-8 `content`**, not character counts and not
> UTF-16 code units. Telegram's Bot API reports offsets in UTF-16 code units, so whatever
> produces the payload has to convert them first. Text with emoji or non-Latin letters is where
> a wrong unit shows up: formatting lands a few characters off. `(string-byte-length S)` is
> available to templates for building or checking offsets.

Entities are sanitized once before rendering:

- A range that runs past the end of the text is clamped to it.
- Empty ranges, and ranges that start or end inside a multibyte character, are dropped.
- Entities of an unknown kind are ignored.

## Units

| Call            | Description                                 |
|-----------------|---------------------------------------------|
| `(px N)`        | Pixels                                      |
| `(pt N)`        | Points (1pt = 1.333px)                      |
| `(pct N)`       | Percentage                                  |
| `(min-content)` | Minimum intrinsic size                      |
| `(max-content)` | Maximum intrinsic size                      |
| `(fit-content)` | The smallest size needed to fit the content |
| `(stretch)`     | Fits the available size of the container    |
| `(auto)`        | Auto sizing                                 |

## Colors

| Call             | Example              | Description                                                               |
|------------------|----------------------|---------------------------------------------------------------------------|
| `(hex S)`        | `(hex "#FF0000")`    | Hex string `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA`, with or without `#` |
| `(rgb R G B)`    | `(rgb 255 0 0)`      | RGB, each 0–255                                                           |
| `(rgba R G B A)` | `(rgba 255 0 0 128)` | RGBA, each 0–255                                                          |

## Paints

| Call                                    | Example                                                                                | Description                                   |
|-----------------------------------------|----------------------------------------------------------------------------------------|-----------------------------------------------|
| `(solid COLOR)`                         | `(solid (hex "#FFF"))`                                                                 | Solid fill.                                   |
| `(linear-gradient COLOR COLOR)`         | `(linear-gradient (hex "#fff") (hex "#000"))`                                          | Simple top-to-bottom gradient.                |
| `(linear-gradient ANGLE STOP STOP ...)` | `(linear-gradient (angle 0) (stop 0 (hex "#fff")) (stop 100 (hex "#000")))`            | Gradient with custom angle and stops          |
| `(radial-gradient COLOR COLOR)`         | `(radial-gradient (hex "#fff") (hex "#000"))`                                          | Radial gradient from center to edge.          |
| `(radial-gradient STOP STOP ...)`       | `(radial-gradient (stop 0 (hex "#fff")) (stop 100 (hex "#000")))`                      | Radial gradient with custom stops             |
| `(sweep-gradient ANGLE ANGLE STOP ...)` | `(sweep-gradient (angle 0) (angle 360) (stop 0 (hex "#fff")) (stop 100 (hex "#000")))` | Sweep gradient from start angle to end angle. |

### Rich gradient helpers

| Call               | Description                                                                                    |
|--------------------|------------------------------------------------------------------------------------------------|
| `(angle DEG)`      | Gradient angle in degrees. CSS semantics: `0` points up, `90` points right, `180` points down. |
| `(stop PCT COLOR)` | Gradient color stop at percentage `0`-`100`.                                                   |

**Example:**
```scheme
(linear-gradient (angle 135)
  (stop 0   (hex "#FF6B6B"))
  (stop 50  (hex "#4ECDC4"))
  (stop 100 (hex "#45B7D1")))
```

## Shapes

| Call                         | Description                            |
|------------------------------|----------------------------------------|
| `(circle)`                   | Circle (inscribed in the node's box)   |
| `(circle DIM)`               | Circle with explicit diameter          |
| `(circle DIM DIM)`           | Ellipse with explicit width and height |
| `(rect)`                     | Rectangle with sharp corners           |
| `(rounded-rect DIM)`         | Rectangle with uniform corner radius.  |
| `(rounded-rect TL TR BR BL)` | Per-corner radii.                      |
| `(svg-path STR)`             | Arbitrary SVG path data.               |

All forms without a size are laid out by the node's box; explicit sizes set the
clip/layout dimensions when used as an image clip shape.

## Node Constructors

### `(node [STYLE] CHILDREN...)`

Creates a layout node. First arg can be a `style`; remaining args are child nodes, text, or shapes.

```scheme
(node (style (flex-row) (gap (px 10)))
  (text "Hello" (size (pt 16)))
  (text "World" (size (pt 16))))
```

Children that evaluate to `void` or `'()` are silently skipped.

A `node` with no explicit `style` uses default flex layout. A single non-group child is
unwrapped, so `(node (style ...) (shape ...))` is a styled shape node, not a group around it.

> [!WARNING]
> A node, style or text value can be placed in the tree **once**. Placing the same value a second
> time gives an empty node. To reuse a piece of layout, wrap it in a function and call it each time:
> `(define (bar) (node ...))`. The same applies to the `inner` value a wrapper receives.

### `(text CONTENT [MODS...])`

Creates a text node. First arg is the string content; remaining args are text modifiers.

```scheme
(text "Hello world"
  (size (pt 15))
  (color (hex "#000"))
  (family "Inter")
  (weight 700)
  (align 'center))
```

#### Text modifiers

| Call                    | Description                                                                                                           |
|-------------------------|-----------------------------------------------------------------------------------------------------------------------|
| `(size DIM)`            | Font size                                                                                                             |
| `(color C)`             | Text color, or any paint                                                                                              |
| `(family STR)`          | Font family name. `"sans-serif"`, `"Inter"`, etc.                                                                     |
| `(weight N)`            | Font weight                                                                                                           |
| `(italic)`              | Sets italic font style                                                                                                |
| `(underline)`           | Adds an underline                                                                                                     |
| `(strikethrough)`       | Adds a strikethrough                                                                                                  |
| `(line-height N)`       | Sets relative line height                                                                                             |
| `(wrap BOOL)`           | Sets whether text should wrap (`#t` or `#f`)                                                                          |
| `(overflow-wrap SYM)`   | `'normal`, `'anywhere`, `'break-word`                                                                                 |
| `(align SYM)`           | `'start`, `'center`, `'end`, `'justify`                                                                               |
| `(spoiler SYM)`         | Spoiler style: `'none`, `'tg-masked`, `'tg-overlay`, `'redacted`, `'faded`                                            |
| `(spoiler-feather DIM)` | Width of the fade at the edges of a spoiler. `0` keeps hard edges.                                                    |
| `(letter-spacing DIM)`  | Extra space between letters, in pixels                                                                                |
| `(baseline-shift DIM)`  | Moves the text up (positive) or down (negative), in pixels                                                            |
| `(line-clamp N)`        | Show at most `N` laid-out lines (wrapped lines count, not just `\n`), then end with `…`. `N` must be an integer >= 1. |
| `(line-clamp N MARKER)` | Same, with `MARKER` `'ellipsis` (default) or `'clip` (hard cut, no `…`).                                              |
| `(text-overflow SYM)`   | `'visible` (default), `'clip` or `'ellipsis`. Cuts a line that is wider than the node, typically with `(wrap #f)`.    |

Weight aliases: `(thin)` 100, `(extra-light)` 200, `(light)` 300, `(regular)` 400,
`(medium)` 500, `(semi-bold)` 600, `(bold)` 700, `(extra-bold)` 800, `(black)` 900.

Link and code colors are not text modifiers. They are set per entity kind with
[entity rules](#entity-rules).

#### Spoiler styles

`(spoiler SYM)` picks how a spoiler entity is drawn:

| Style         | Appearance                                               |
|---------------|----------------------------------------------------------|
| `'none`       | No spoiler treatment, the text is shown as-is            |
| `'tg-masked`  | Telegram-like noise pattern over the hidden text         |
| `'tg-overlay` | The text stays visible, dimmed by a noise pattern on top |
| `'redacted`   | The text is covered by a solid bar                       |
| `'faded`      | The text is dimmed to 30% opacity                        |

The noise pattern is seeded from the request id and the position of the spoiler in the
message, so every spoiler in a quote gets its own pattern while the same quote always
renders the same way.

`(spoiler-feather DIM)` fades the edges of a spoiler over `DIM` instead of ending in a
hard edge. A spoiler that continues on the next line is not feathered at the line break,
because that is not a real spoiler boundary.

### Applying entities to a text

Pass the message's entities with the `#:entities` keyword, after the content string:

```scheme
(text (get-payload m 'content "")
  #:entities (get-payload m 'entities '())
  (size (pt 15))
  (color (hex "#000"))
  (family "Inter"))
```

Without `#:rules`, every entity kind gets its [default styling](#defaults). Offsets are byte
offsets, see [Entities](#entities).

### Entity rules

Entities are styled by a **rule set**, built once with `(rules ...)` and passed with
`#:rules`. A rule set is validated and compiled when it is created, so define it at the
top level of the template, not inside per-message code.

```scheme
(define base
  (rules
    (on 'links      #:style (list (color (hex "#4B8FCA"))))
    (on 'code       #:replace (list (family "Inter") (color (hex "#BFD4E7"))))
    (on 'hashtag    #:replace '())
    (on 'blockquote #:block (lambda (inner)
      (node (style (flex-row) (gap (px 8)))
        (node (style (width (px 3)))
          (shape (rounded-rect (px 2)) (fill (solid (hex "#4ECDC4")))))
        inner)))))

(text (get-payload m 'content "")
  #:entities (get-payload m 'entities '())
  #:rules base
  (size (pt 15))
  (color (hex "#fff")))
```

#### `(on SELECTOR option ...)`

| Option           | Meaning                                                                                     |
|------------------|---------------------------------------------------------------------------------------------|
| `#:style MODS`   | Append `MODS` to what the kind has so far (the defaults come first)                         |
| `#:replace MODS` | Discard everything the kind has so far and use `MODS`. `'()` means no styling.              |
| `#:block PROC`   | Wrapper `(lambda (inner [entity]) ...)`; makes the kind a block (see [Wrappers](#wrappers)) |

`#:style` and `#:replace` are mutually exclusive. `#:block` combines with either.

A selector is a kind symbol (`'pre`), a group name (`'links`), or a list mixing both
(`'(url mention bold)`).

#### Entity kinds

| Kind                                                           | Meaning                 |
|----------------------------------------------------------------|-------------------------|
| `bold` `italic` `underline` `strikethrough`                    | Inline formatting       |
| `spoiler`                                                      | Hidden text             |
| `code`, `pre`                                                  | Inline code, code block |
| `text_link`, `url`, `email`, `phone_number`                    | Links                   |
| `mention`, `text_mention`, `hashtag`, `cashtag`, `bot_command` | Mentions and tags       |
| `blockquote`, `expandable_blockquote`                          | Quotes                  |
| `date_time`                                                    | Formatted date and time |
| `custom_emoji`                                                 | Custom emoji            |

#### Groups

| Group        | Kinds                                                                                        |
|--------------|----------------------------------------------------------------------------------------------|
| `links`      | `url`, `text_link`, `mention`, `text_mention`, `hashtag`, `cashtag`, `email`, `phone_number` |
| `mono`       | `code`, `pre`                                                                                |
| `quotes`     | `blockquote`, `expandable_blockquote`                                                        |
| `blocks`     | `pre`, `blockquote`, `expandable_blockquote`                                                 |
| `inline-fmt` | `bold`, `italic`, `underline`, `strikethrough`                                               |
| `all`        | every kind                                                                                   |

> [!NOTE]
> Unknown kinds and groups in a rule are an error with a "did you mean" hint. An unknown kind in
> the *data* is ignored.

#### `(rules ITEM ...)`

Items are `(on ...)` results or other rule sets. They apply left to right, so later items
win, and merging is just listing:

```scheme
(define dark  (rules base (on 'links #:style (list (color (hex "#8ab4f8"))))))
(define light (rules base (on 'links #:style (list (color (hex "#0a58ca"))))))
```

Pick the rule set by theme: `(if (equal? (get-payload payload 'theme "dark") "dark") dark light)`.

#### Defaults

Before any rule applies:

| Kinds                                              | Default                      |
|----------------------------------------------------|------------------------------|
| `bold` `italic` `underline` `strikethrough`        | The matching style           |
| `spoiler`                                          | Marks the range as a spoiler |
| `code`, `pre`                                      | Monospace font family        |
| every link-like kind (`links` group)               | Underline                    |
| `bot_command`, quotes, `date_time`, `custom_emoji` | None                         |

Links and code have no default color. They inherit the text color, so set one with a rule.

#### Allowed modifiers

`#:style` and `#:replace` accept: `size`, `color`, `family`, `weight` (and its aliases such as
`bold`), `italic`, `underline`, `strikethrough`, `line-height` and `spoiler`.

Modifiers that only make sense for a whole text (`wrap`, `overflow-wrap`, `align`,
`spoiler-feather`, `letter-spacing`, `baseline-shift`) are an error in a rule.

Inside a rule, `(spoiler SYM)` only marks the range as a spoiler. How spoilers are drawn
still comes from the `(spoiler SYM)` modifier on the text itself.

#### Wrappers

A wrapper receives `inner`, the already-styled text (or node) for that entity's range, and
returns the node that replaces it. It can take the entity metadata as an optional second
argument:

```scheme
(on 'pre #:block (lambda (inner entity)
  (node (style (flex-column))
    (text (get-payload entity 'language "code"))
    inner)))

;; The one-argument form keeps working and ignores entity metadata.
(on 'quotes #:block (lambda (inner)
  (node (style (flex-column)) inner)))
```

The metadata hash has `type` (the kind symbol), `offset` and `length` (bytes), and
kind-specific fields such as `language` for `pre`. A field is absent when Telegram did not
send it, so read it with `get-payload` and a default.

- A wrapper is a block: it ends the current line and stands on its own. The text before and
  after it is laid out in a column with it.
- Wrappers nest. A `blockquote` containing a `pre` passes the `pre`'s node as part of its `inner`.
- Entities that only partly overlap a wrapped entity are dropped. The outer one wins.
- One newline directly next to a wrapped entity is not rendered. It is treated as the
  separator between the block and the surrounding text.
- Inline entities (`bold`, links and so on) keep working inside every wrapper.

### `(shape KIND [MODS...])`

Creates a shape node with optional fill and stroke.

```scheme
(shape (circle)
  (fill (solid (hex "#FF0000"))))

(shape (rounded-rect (px 8))
  (fill (linear-gradient (hex "#eee") (hex "#ddd"))))
```

#### Fill & stroke wrappers

| Call                   | Description                                                                                                   |
|------------------------|---------------------------------------------------------------------------------------------------------------|
| `(fill PAINT)`         | Fill paint for the shape                                                                                      |
| `(stroke PAINT WIDTH)` | Stroke paint + width for the shape. Only solid paints produce a colored stroke; gradients fall back to black. |

### `(image DATA [CLIP])`

Creates an image node from a JPEG image (only!). Optionally specify a clip shape.
A clip shape with explicit dimensions also sizes the node.

```scheme
(image (get-payload m 'image "") (circle))
```

An empty or absent image produces an empty node, so a template can use it unconditionally.

## Style

Creates a style from one or more style modifiers, applied left-to-right.

```scheme
(style
  (direction 'row)
  (align-items 'center)
  (padding (px 10))
  (gap (px 6)))
```

### Property Functions

These accept a value argument and return a style modifier. Use inside `(style ...)`.

#### Layout Direction & Alignment

| Call                    | Values                                                                     | Description          |
|-------------------------|----------------------------------------------------------------------------|----------------------|
| `(direction SYM)`       | `'row` `'column` `'row-reverse` `'column-reverse`                          | Flex direction       |
| `(align-items SYM)`     | `'start` `'end` `'center` `'stretch` `'baseline` (flex- forms accepted)    | Cross-axis alignment |
| `(justify-content SYM)` | `'start` `'end` `'center` `'space-between` `'space-around` `'space-evenly` | Main-axis alignment  |
| `(display SYM)`         | `'flex` `'none`                                                            | Display mode         |
| `(position SYM)`        | `'absolute` `'relative`                                                    | Position type        |

#### Sizing

| Call               | Arg                             | Description |
|--------------------|---------------------------------|-------------|
| `(width DIM)`      | `(px N)` / `(pct N)` / `(auto)` | Width       |
| `(height DIM)`     | `(px N)` / `(pct N)` / `(auto)` | Height      |
| `(max-width DIM)`  | `(px N)` / `(pct N)` / `(auto)` | Max width   |
| `(max-height DIM)` | `(px N)` / `(pct N)` / `(auto)` | Max height  |
| `(min-width DIM)`  | `(px N)` / `(pct N)` / `(auto)` | Min width   |
| `(min-height DIM)` | `(px N)` / `(pct N)` / `(auto)` | Min height  |

#### Spacing

| Call                   | Args        | Description                   |
|------------------------|-------------|-------------------------------|
| `(padding DIM)`        | 1 dim       | Uniform padding (all 4 sides) |
| `(padding T R B L)`    | 4 dims      | Top, Right, Bottom, Left      |
| `(padding-xy DIM DIM)` | horiz, vert | Horizontal + vertical padding |
| `(margin DIM)`         | 1 dim       | Uniform margin                |
| `(margin-top DIM)`     | 1 dim       | Top margin only               |
| `(margin-right DIM)`   | 1 dim       | Right margin only             |
| `(margin-bottom DIM)`  | 1 dim       | Bottom margin only            |
| `(margin-left DIM)`    | 1 dim       | Left margin only              |
| `(gap DIM)`            | 1 dim       | Uniform gap between children  |

#### Position Insets

| Call              | Args   | Description              |
|-------------------|--------|--------------------------|
| `(inset T R B L)` | 4 dims | All inset values at once |
| `(top DIM)`       | 1 dim  | Top inset                |
| `(right DIM)`     | 1 dim  | Right inset              |
| `(bottom DIM)`    | 1 dim  | Bottom inset             |
| `(left DIM)`      | 1 dim  | Left inset               |

#### Visual

| Call             | Arg     | Description                                      |
|------------------|---------|--------------------------------------------------|
| `(opacity N)`    | 0.0-1.0 | Node opacity                                     |
| `(rotate N)`     | degrees | Rotation                                         |
| `(blend-mode S)` | symbol  | How the node is composited onto what is below it |

Blend modes: `'normal`, `'multiply`, `'screen`, `'overlay`, `'darken`, `'lighten`,
`'color-dodge`, `'color-burn`, `'hard-light`, `'soft-light`, `'difference`, `'exclusion`,
`'hue`, `'saturation`, `'color`, `'luminosity`.

### Convenience Aliases

Zero-argument shorthands for common style modifiers. Use interchangeably with the property functions.

| Alias               | Equivalent                         |
|---------------------|------------------------------------|
| `(flex-row)`        | `(direction 'row)`                 |
| `(flex-column)`     | `(direction 'column)`              |
| `(align-start)`     | `(align-items 'start)`             |
| `(align-center)`    | `(align-items 'center)`            |
| `(align-end)`       | `(align-items 'end)`               |
| `(justify-center)`  | `(justify-content 'center)`        |
| `(justify-between)` | `(justify-content 'space-between)` |
| `(justify-evenly)`  | `(justify-content 'space-evenly)`  |
| `(hidden)`          | `(display 'none)`                  |
| `(absolute)`        | `(position 'absolute)`             |
| `(relative)`        | `(position 'relative)`             |

## Misc

| Call                     | Description                                    |
|--------------------------|------------------------------------------------|
| `(string-byte-length S)` | Byte length of a string (not character count). |

## Full Example

See the [dark](templates/dark.scm) and [light](templates/light.scm) templates.
