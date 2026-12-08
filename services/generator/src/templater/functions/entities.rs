// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use super::helpers::{steel_list_to_vec, symbol_str};
use crate::primitives::text::{RichText, SpoilerStyle, Span};
use crate::proto::quote::Entity;
use crate::templater::types::{SchemeRichText, TextEntities, TextMod};
use std::cmp::Reverse;
use std::ops::Range;
use std::sync::Arc;
use steel::gc::Gc;
use steel::HashMap;
use steel::SteelErr;
use steel::rerrs::ErrorKind;
use steel::rvals::{Custom, FromSteelVal, IntoSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("%make-plain-text", fn_make_plain_text);
    engine.register_fn("%make-text-pieces", fn_make_text_pieces);
    engine.register_fn("%compile-rules", fn_compile_rules);
    engine.register_fn("%expand-kinds", fn_expand_kinds);
}

macro_rules! entity_kinds {
    ($($variant:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum EntityKind { $($variant),* }

        impl EntityKind {
            pub const NAMES: &'static [&'static str] = &[$($name),*];
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];
            pub const COUNT: usize = Self::ALL.len();

            pub fn parse(s: &str) -> Option<Self> {
                match s { $($name => Some(Self::$variant),)* _ => None }
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),* }
            }

            pub const fn index(self) -> usize { self as usize }
            pub const fn bit(self) -> u32 { 1u32 << (self as u32) }
        }
    };
}

entity_kinds! {
    Bold => "bold",
    Italic => "italic",
    Underline => "underline",
    Strikethrough => "strikethrough",
    Spoiler => "spoiler",
    Code => "code",
    Pre => "pre",
    TextLink => "text_link",
    Url => "url",
    Mention => "mention",
    TextMention => "text_mention",
    Hashtag => "hashtag",
    Cashtag => "cashtag",
    Email => "email",
    PhoneNumber => "phone_number",
    BotCommand => "bot_command",
    Blockquote => "blockquote",
    ExpandableBlockquote => "expandable_blockquote",
    DateTime => "date_time",
    CustomEmoji => "custom_emoji",
}

const _: () = assert!(EntityKind::COUNT <= 32);

pub const GROUPS: &[(&str, &[EntityKind])] = {
    use EntityKind::*;
    &[
        ("links", &[Url, TextLink, Mention, TextMention, Hashtag, Cashtag, Email, PhoneNumber]),
        ("mono", &[Code, Pre]),
        ("quotes", &[Blockquote, ExpandableBlockquote]),
        ("blocks", &[Pre, Blockquote, ExpandableBlockquote]),
        ("inline-fmt", &[Bold, Italic, Underline, Strikethrough]),
        ("all", EntityKind::ALL),
    ]
};

fn rule_err(msg: String) -> SteelErr {
    SteelErr::new(ErrorKind::BadSyntax, msg)
}

fn is_true(v: &SteelVal) -> bool {
    matches!(v, SteelVal::BoolV(true))
}

type Styles = [Vec<TextMod>; EntityKind::COUNT];

fn default_styles() -> Styles {
    use EntityKind::*;
    let mut s: Styles = std::array::from_fn(|_| Vec::new());
    let link = || vec![TextMod::Underline];
    let mono = || vec![TextMod::Family("monospace".into())];
    s[Bold.index()] = vec![TextMod::Weight(parley::FontWeight::BOLD)];
    s[Italic.index()] = vec![TextMod::Italic];
    s[Underline.index()] = vec![TextMod::Underline];
    s[Strikethrough.index()] = vec![TextMod::Strikethrough];
    s[Spoiler.index()] = vec![TextMod::SpoilerStyle(SpoilerStyle::default())];
    s[Code.index()] = mono();
    s[Pre.index()] = mono();
    for k in [TextLink, Url, Mention, TextMention, Hashtag, Cashtag, Email, PhoneNumber] {
        s[k.index()] = link();
    }
    s
}

pub(crate) struct Rules {
    styles: [Box<[TextMod]>; EntityKind::COUNT],
    blocks: u32,
}

impl Rules {
    pub(crate) fn with_blocks(blocks: &[EntityKind]) -> Self {
        Rules {
            styles: default_styles().map(Vec::into_boxed_slice),
            blocks: blocks.iter().fold(0, |m, k| m | k.bit()),
        }
    }

    #[inline]
    fn style(&self, k: EntityKind) -> &[TextMod] {
        &self.styles[k.index()]
    }

    #[inline]
    fn is_block(&self, k: EntityKind) -> bool {
        self.blocks & k.bit() != 0
    }
}

#[derive(Clone)]
pub struct SchemeRules(pub(crate) Arc<Rules>);
impl Custom for SchemeRules {}

fn compile_rules(entries: &SteelVal) -> Result<Rules, SteelErr> {
    let mut styles = default_styles();
    let mut blocks = 0u32;

    for entry in steel_list_to_vec(entries)? {
        let parts = steel_list_to_vec(entry)?;
        let [kind, mods, replace, block] = parts.as_slice() else {
            return Err(rule_err("rules: malformed entry".into()));
        };

        let name = symbol_str(kind, "rules")?;
        let kind = EntityKind::parse(&name).ok_or_else(|| unknown_selector(&name))?;

        let parsed = steel_list_to_vec(mods)?
            .iter()
            .map(|m| TextMod::from_steelval(m))
            .collect::<Result<Vec<_>, _>>()?;
        if parsed.iter().any(|m| !m.apply_span(&mut Span::new(0..0), 0.0)) {
            return Err(rule_err(format!(
                "rules: rule for '{}' contains a mod that cannot apply to a span",
                kind.name()
            )));
        }

        let slot = &mut styles[kind.index()];
        if is_true(replace) {
            *slot = parsed;
        } else {
            slot.extend(parsed);
        }
        if is_true(block) {
            blocks |= kind.bit();
        }
    }

    Ok(Rules { styles: styles.map(Vec::into_boxed_slice), blocks })
}

fn fn_compile_rules(entries: SteelVal) -> Result<SchemeRules, SteelErr> {
    compile_rules(&entries).map(|r| SchemeRules(Arc::new(r)))
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn unknown_selector(name: &str) -> SteelErr {
    let best = EntityKind::NAMES
        .iter()
        .chain(GROUPS.iter().map(|(n, _)| n))
        .map(|c| (edit_distance(name, c), c))
        .min_by_key(|(d, _)| *d);
    let hint = match best {
        Some((d, c)) if d <= (name.len() / 3).max(2) => format!(" Did you mean '{c}'?"),
        _ => String::new(),
    };
    rule_err(format!(
        "rules: unknown entity kind or group '{}'.{} Kinds: {}. Groups: {}",
        name,
        hint,
        EntityKind::NAMES.join(", "),
        GROUPS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
    ))
}

fn expand_selector(name: &str, out: &mut Vec<EntityKind>) -> Result<(), SteelErr> {
    if let Some(k) = EntityKind::parse(name) {
        out.push(k);
    } else if let Some((_, g)) = GROUPS.iter().find(|(n, _)| *n == name) {
        out.extend_from_slice(g);
    } else {
        return Err(unknown_selector(name));
    }
    Ok(())
}

fn fn_expand_kinds(sel: SteelVal) -> Result<SteelVal, SteelErr> {
    let mut kinds = Vec::new();
    match &sel {
        SteelVal::ListV(_) => {
            for item in steel_list_to_vec(&sel)? {
                expand_selector(&symbol_str(item, "on")?, &mut kinds)?;
            }
        }
        other => expand_selector(&symbol_str(other, "on")?, &mut kinds)?,
    }
    if kinds.is_empty() {
        return Err(rule_err("on: empty selector".into()));
    }
    kinds
        .into_iter()
        .map(|k| SteelVal::SymbolV(k.name().into()))
        .collect::<Vec<_>>()
        .into_steelval()
}

#[derive(Clone)]
struct Resolved {
    kind: EntityKind,
    range: Range<usize>,
    entity: Entity,
}

fn resolve_entities(text: &str, ents: &[Entity]) -> Vec<Resolved> {
    ents.iter()
        .filter_map(|e| {
            let kind = EntityKind::parse(&e.r#type)?;
            let start = (e.offset as usize).min(text.len());
            let end = (e.offset as usize + e.length as usize).min(text.len());
            (start < end && text.is_char_boundary(start) && text.is_char_boundary(end))
                .then(|| Resolved { kind, range: start..end, entity: e.clone() })
        })
        .collect()
}

pub(crate) enum Item {
    Plain(RichText),
    Block { kind: EntityKind, entity: Entity, children: Vec<Item> },
}

struct Splitter<'a> {
    text: &'a str,
    template: &'a RichText,
    styled: Vec<(&'a [TextMod], Range<usize>)>,
}

impl Splitter<'_> {
    fn plain(&self, r: Range<usize>) -> RichText {
        let mut rich = self.template.clone();
        rich.text = self.text[r.clone()].to_owned();
        rich.spans = self
            .styled
            .iter()
            .filter_map(|(mods, er)| {
                let (s, e) = (er.start.max(r.start), er.end.min(r.end));
                if s >= e {
                    return None;
                }
                let mut span = Span::new((s - r.start)..(e - r.start));
                for m in mods.iter() {
                    m.apply_span(&mut span, self.template.root_font_size);
                }
                Some(span)
            })
            .collect();
        rich
    }

    fn build(&self, range: Range<usize>, blocks: &[Resolved]) -> Vec<Item> {
        let mut items = Vec::new();
        let mut cursor = range.start;
        let mut after_block = false;
        let mut i = 0;

        while i < blocks.len() {
            let b = &blocks[i];
            let mut j = i + 1;
            while j < blocks.len() && blocks[j].range.start < b.range.end {
                j += 1;
            }
            let nested: Vec<Resolved> = blocks[i + 1..j]
                .iter()
                .filter(|n| n.range.end <= b.range.end)
                .cloned()
                .collect();

            let (mut s, mut e) = (cursor, b.range.start);
            if after_block && self.text[s..e].starts_with('\n') {
                s += 1;
            }
            if e > s && self.text[s..e].ends_with('\n') {
                e -= 1;
            }
            if s < e {
                items.push(Item::Plain(self.plain(s..e)));
            }

            items.push(Item::Block {
                kind: b.kind,
                entity: b.entity.clone(),
                children: self.build(b.range.clone(), &nested),
            });
            cursor = b.range.end;
            after_block = true;
            i = j;
        }

        let mut s = cursor;
        if after_block && self.text[s..range.end].starts_with('\n') {
            s += 1;
        }
        if s < range.end {
            items.push(Item::Plain(self.plain(s..range.end)));
        }
        if items.is_empty() {
            items.push(Item::Plain(self.plain(range.start..range.start)));
        }
        items
    }
}

pub(crate) fn split(text: &str, template: &RichText, rules: &Rules, ents: &[Entity]) -> Vec<Item> {
    let resolved = resolve_entities(text, ents);

    let styled = resolved
        .iter()
        .filter_map(|r| {
            let m = rules.style(r.kind);
            (!m.is_empty()).then(|| (m, r.range.clone()))
        })
        .collect();

    let mut blocks: Vec<Resolved> = resolved
        .iter()
        .filter(|r| rules.is_block(r.kind))
        .cloned()
        .collect();
    blocks.sort_by_key(|b| (b.range.start, Reverse(b.range.end)));

    Splitter { text, template, styled }.build(0..text.len(), &blocks)
}

pub(crate) fn build_template(mods: &SteelVal) -> Result<RichText, SteelErr> {
    let list = steel_list_to_vec(mods)
        .map_err(|e| SteelErr::new(ErrorKind::TypeMismatch, e.to_string()))?;
    let mut rich = RichText::plain("");
    for item in &list {
        let mut m = TextMod::from_steelval(item)?;
        m.apply(&mut rich);
    }
    Ok(rich)
}

fn entity_to_steel(kind: EntityKind, entity: &Entity) -> Result<SteelVal, SteelErr> {
    let key = |name: &str| SteelVal::SymbolV(name.into());
    let mut fields = HashMap::new();
    fields.insert(key("type"), SteelVal::SymbolV(kind.name().into()));
    fields.insert(key("offset"), SteelVal::IntV(entity.offset as isize));
    fields.insert(key("length"), SteelVal::IntV(entity.length as isize));
    if let Some(language) = &entity.language {
        if !language.is_empty() {
            fields.insert(key("language"), SteelVal::StringV(language.clone().into()));
        }
    }
    Ok(SteelVal::HashMapV(Gc::new(fields).into()))
}

fn item_to_steel(item: Item) -> Result<SteelVal, SteelErr> {
    match item {
        Item::Plain(rich) => {
            vec![SteelVal::BoolV(false), SchemeRichText(rich).into_steelval()?]
                .into_steelval()
        }
        Item::Block { kind, entity, children } => {
            let children = children
                .into_iter()
                .map(item_to_steel)
                .collect::<Result<Vec<_>, _>>()?
                .into_steelval()?;
            vec![
                SteelVal::SymbolV(kind.name().into()),
                entity_to_steel(kind, &entity)?,
                children,
            ]
            .into_steelval()
        }
    }
}

fn content_str(content: &SteelVal) -> Result<&str, SteelErr> {
    match content {
        SteelVal::StringV(s) => Ok(s.as_str()),
        other => Err(SteelErr::new(
            ErrorKind::TypeMismatch,
            format!("text: first argument must be a string, got {:?}", other),
        )),
    }
}

fn fn_make_plain_text(content: SteelVal, mods: SteelVal) -> Result<SteelVal, SteelErr> {
    let text = content_str(&content)?;
    let mut rich = build_template(&mods)?;
    rich.text = text.to_owned();
    SchemeRichText(rich).into_steelval()
}

fn fn_make_text_pieces(
    content: SteelVal,
    mods: SteelVal,
    entities: Option<TextEntities>,
    rules: SchemeRules,
) -> Result<SteelVal, SteelErr> {
    let text = content_str(&content)?;
    let template = build_template(&mods)?;
    let entities = entities.unwrap_or_default();

    split(text, &template, &rules.0, entities.as_slice())
        .into_iter()
        .map(item_to_steel)
        .collect::<Result<Vec<_>, _>>()?
        .into_steelval()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templater::functions::helpers::test_support::make_steel_list;

    fn ent(kind: &str, offset: u32, length: u32) -> Entity {
        Entity { r#type: kind.to_string(), offset: offset as _, length: length as _, ..Default::default() }
    }

    fn show(items: &[Item]) -> String {
        items
            .iter()
            .map(|i| match i {
                Item::Plain(r) => format!("[{}]", r.text),
                Item::Block { kind, children, .. } => format!("{}({})", kind.name(), show(children)),
            })
            .collect()
    }

    fn run(text: &str, ents: Vec<Entity>, blocks: &[EntityKind]) -> Vec<Item> {
        split(text, &RichText::plain(""), &Rules::with_blocks(blocks), &ents)
    }

    fn entry(kind: &str, mods: Vec<TextMod>, replace: bool, block: bool) -> SteelVal {
        make_steel_list(vec![
            SteelVal::SymbolV(kind.into()),
            make_steel_list(mods.into_iter().map(|m| m.into_steelval().unwrap()).collect()),
            SteelVal::BoolV(replace),
            SteelVal::BoolV(block),
        ])
    }

    fn compile(entries: Vec<SteelVal>) -> Result<Rules, SteelErr> {
        compile_rules(&make_steel_list(entries))
    }

    // --- splitting ---

    #[test]
    fn no_blocks_is_single_piece_with_spans() {
        let out = run("aa bb cc", vec![ent("bold", 0, 2)], &[EntityKind::Blockquote]);
        assert_eq!(show(&out), "[aa bb cc]");
        let Item::Plain(r) = &out[0] else { panic!() };
        assert_eq!(r.spans.len(), 1);
    }

    #[test]
    fn splits_only_at_block_kinds_and_keeps_inline_styles() {
        let out = run(
            "aa bb cc",
            vec![ent("bold", 0, 2), ent("blockquote", 3, 2)],
            &[EntityKind::Blockquote],
        );
        assert_eq!(show(&out), "[aa ]blockquote([bb])[ cc]");
        let Item::Plain(first) = &out[0] else { panic!() };
        assert_eq!(first.spans.len(), 1);
    }

    #[test]
    fn boundary_newlines_are_trimmed() {
        let out = run("intro\nquote\nouter", vec![ent("blockquote", 6, 5)], &[EntityKind::Blockquote]);
        assert_eq!(show(&out), "[intro]blockquote([quote])[outer]");
    }

    #[test]
    fn blocks_nest() {
        let out = run(
            "abcdef",
            vec![ent("pre", 2, 2), ent("blockquote", 0, 6)],
            &[EntityKind::Blockquote, EntityKind::Pre],
        );
        assert_eq!(show(&out), "blockquote([ab]pre([cd])[ef])");
    }

    #[test]
    fn partial_overlap_keeps_outer_only() {
        let out = run(
            "abcdef",
            vec![ent("blockquote", 0, 4), ent("pre", 2, 4)],
            &[EntityKind::Blockquote, EntityKind::Pre],
        );
        assert_eq!(show(&out), "blockquote([abcd])[ef]");
    }

    #[test]
    fn out_of_range_entity_is_clamped() {
        let out = run("short", vec![ent("bold", 3, 100)], &[]);
        let Item::Plain(r) = &out[0] else { panic!() };
        assert_eq!(r.spans.len(), 1);
        assert_eq!(r.spans[0].range, 3..5);
    }

    #[test]
    fn empty_text_is_one_empty_piece() {
        assert_eq!(show(&run("", vec![], &[])), "[]");
    }

    #[test]
    fn byte_offsets_with_multibyte_text() {
        // "Привіт " is 13 bytes; "bold" starts at byte 13.
        let out = run("Привіт bold", vec![ent("bold", 13, 4)], &[]);
        let Item::Plain(r) = &out[0] else { panic!() };
        assert_eq!(r.spans[0].range, 13..17);
    }

    // --- rules compilation ---

    #[test]
    fn style_extends_defaults() {
        let r = compile(vec![entry("text_link", vec![TextMod::Italic], false, false)]).unwrap();
        // default underline + appended italic
        assert_eq!(r.style(EntityKind::TextLink).len(), 2);
    }

    #[test]
    fn replace_discards_defaults() {
        let r = compile(vec![entry("text_link", vec![TextMod::Italic], true, false)]).unwrap();
        assert_eq!(r.style(EntityKind::TextLink).len(), 1);
    }

    #[test]
    fn empty_replace_clears_default_styles() {
        let r = compile(vec![entry("text_link", vec![], true, false)]).unwrap();
        assert!(r.style(EntityKind::TextLink).is_empty());
    }

    #[test]
    fn later_entries_win_in_order() {
        let r = compile(vec![
            entry("url", vec![TextMod::Italic], true, false),
            entry("url", vec![TextMod::Strikethrough], false, false),
        ])
            .unwrap();
        assert_eq!(r.style(EntityKind::Url).len(), 2);
        assert!(matches!(r.style(EntityKind::Url)[1], TextMod::Strikethrough));
    }

    #[test]
    fn bare_wrapper_keeps_default_styles() {
        let r = compile(vec![entry("pre", vec![], false, true)]).unwrap();
        assert!(r.is_block(EntityKind::Pre));
        assert!(!r.style(EntityKind::Pre).is_empty());
    }

    #[test]
    fn non_span_mod_is_an_error() {
        assert!(compile(vec![entry("pre", vec![TextMod::Wrap(false)], false, false)]).is_err());
    }

    // --- selectors ---

    #[test]
    fn group_expands_to_kinds() {
        let out = fn_expand_kinds(SteelVal::SymbolV("quotes".into())).unwrap();
        assert_eq!(steel_list_to_vec(&out).unwrap().len(), 2);
    }

    #[test]
    fn selector_list_mixes_kinds_and_groups() {
        let sel = make_steel_list(vec![SteelVal::SymbolV("code".into()), SteelVal::SymbolV("quotes".into())]);
        let out = fn_expand_kinds(sel).unwrap();
        assert_eq!(steel_list_to_vec(&out).unwrap().len(), 3);
    }

    #[test]
    fn unknown_selector_suggests_closest() {
        let err = fn_expand_kinds(SteelVal::SymbolV("blockqoute".into())).unwrap_err();
        assert!(err.to_string().contains("Did you mean 'blockquote'?"));
    }

    #[test]
    fn empty_selector_is_an_error() {
        assert!(fn_expand_kinds(make_steel_list(vec![])).is_err());
    }

    #[test]
    fn group_names_do_not_shadow_kinds() {
        for (g, _) in GROUPS {
            assert!(EntityKind::parse(g).is_none(), "group '{g}' collides with a kind");
        }
    }

    #[test]
    fn date_time_is_a_known_kind() {
        assert_eq!(EntityKind::parse("date_time"), Some(EntityKind::DateTime));
        assert!(EntityKind::ALL.contains(&EntityKind::DateTime));
    }

    #[test]
    fn block_carries_entity_metadata() {
        let entity = Entity {
            r#type: "pre".into(),
            offset: 0,
            length: 2,
            language: Some("rust".into()),
        };
        let out = run("ab", vec![entity], &[EntityKind::Pre]);
        let Item::Block { entity, .. } = &out[0] else { panic!() };
        assert_eq!(entity.language.as_deref(), Some("rust"));
    }
}