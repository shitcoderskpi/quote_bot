use super::helpers::steel_list_to_vec;
use crate::primitives::text::{RichText, SpoilerStyle, Span};
use crate::proto::quote::Entity;
use crate::templater::types::{SchemeRichText, TextEntities, TextMod};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use steel::SteelErr;
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, IntoSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("%make-text-pieces", fn_make_text_pieces);
}

macro_rules! entity_kinds {
    ($($variant:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum EntityKind { $($variant),* }

        impl EntityKind {
            pub const NAMES: &'static [&'static str] = &[$($name),*];

            pub fn parse(s: &str) -> Option<Self> {
                match s { $($name => Some(Self::$variant),)* _ => None }
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),* }
            }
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
    CustomEmoji => "custom_emoji",
}

fn kind_name(v: &SteelVal) -> Option<String> {
    match v {
        SteelVal::SymbolV(s) | SteelVal::StringV(s) => Some(s.to_string()),
        _ => None,
    }
}

pub(crate) struct Rules {
    styles: HashMap<EntityKind, Vec<TextMod>>,
    blocks: HashSet<EntityKind>,
}

fn default_styles() -> HashMap<EntityKind, Vec<TextMod>> {
    use EntityKind::*;
    let link = || vec![TextMod::Underline];
    let mono = || vec![TextMod::Family("monospace".into())];
    HashMap::from([
        (Bold, vec![TextMod::Weight(parley::FontWeight::BOLD)]),
        (Italic, vec![TextMod::Italic]),
        (Underline, vec![TextMod::Underline]),
        (Strikethrough, vec![TextMod::Strikethrough]),
        (Spoiler, vec![TextMod::SpoilerStyle(SpoilerStyle::default())]),
        (Code, mono()),
        (Pre, mono()),
        (TextLink, link()),
        (Url, link()),
        (Mention, link()),
        (TextMention, link()),
        (Hashtag, link()),
        (Cashtag, link()),
        (Email, link()),
        (PhoneNumber, link()),
    ])
}

fn rule_err(msg: String) -> SteelErr {
    SteelErr::new(ErrorKind::BadSyntax, msg)
}

impl Rules {
    pub(crate) fn new(blocks: &[EntityKind]) -> Self {
        Rules { styles: default_styles(), blocks: blocks.iter().copied().collect() }
    }

    fn from_steel(triples: &SteelVal) -> Result<Self, SteelErr> {
        let mut rules = Rules::new(&[]);

        for triple in steel_list_to_vec(triples)? {
            let parts = steel_list_to_vec(triple)?;
            let [kind, mods, block] = parts.as_slice() else {
                return Err(rule_err("text: malformed rule".into()));
            };

            let name = kind_name(kind)
                .ok_or_else(|| rule_err(format!("text: rule key must be a symbol, got {:?}", kind)))?;
            let kind = EntityKind::parse(&name).ok_or_else(|| {
                rule_err(format!(
                    "text: unknown entity kind '{}' in #:rules (known: {})",
                    name,
                    EntityKind::NAMES.join(", ")
                ))
            })?;

            if !matches!(**mods, SteelVal::BoolV(false)) {
                let parsed = steel_list_to_vec(mods)?
                    .iter()
                    .map(|m| TextMod::from_steelval(m))
                    .collect::<Result<Vec<_>, _>>()?;
                if parsed.iter().any(|m| !m.apply_span(&mut Span::new(0..0), 0.0)) {
                    return Err(rule_err(format!(
                        "text: rule for '{}' contains a mod that cannot apply to a span",
                        name
                    )));
                }
                rules.styles.insert(kind, parsed);
            }
            if matches!(**block, SteelVal::BoolV(true)) {
                rules.blocks.insert(kind);
            }
        }
        Ok(rules)
    }
}

#[derive(Clone)]
struct Resolved {
    kind: EntityKind,
    range: Range<usize>,
}

fn resolve_entities(text: &str, ents: &[Entity]) -> Vec<Resolved> {
    ents.iter()
        .filter_map(|e| {
            let kind = EntityKind::parse(&e.r#type)?;
            let start = (e.offset as usize).min(text.len());
            let end = (e.offset as usize + e.length as usize).min(text.len());
            (start < end && text.is_char_boundary(start) && text.is_char_boundary(end))
                .then(|| Resolved { kind, range: start..end })
        })
        .collect()
}

pub(crate) enum Item {
    Plain(RichText),
    Block { kind: EntityKind, children: Vec<Item> },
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
        .filter_map(|r| rules.styles.get(&r.kind).map(|m| (m.as_slice(), r.range.clone())))
        .collect();

    let mut blocks: Vec<Resolved> = resolved
        .iter()
        .filter(|r| rules.blocks.contains(&r.kind))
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

fn item_to_steel(item: Item) -> Result<SteelVal, SteelErr> {
    let (tag, payload) = match item {
        Item::Plain(rich) => (SteelVal::BoolV(false), SchemeRichText(rich).into_steelval()?),
        Item::Block { kind, children } => (
            SteelVal::SymbolV(kind.name().into()),
            children
                .into_iter()
                .map(item_to_steel)
                .collect::<Result<Vec<_>, _>>()?
                .into_steelval()?,
        ),
    };
    vec![tag, payload].into_steelval()
}

fn fn_make_text_pieces(
    content: SteelVal,
    mods: SteelVal,
    entities: Option<TextEntities>,
    rules: SteelVal,
) -> Result<SteelVal, SteelErr> {
    let SteelVal::StringV(s) = content else {
        return Err(SteelErr::new(
            ErrorKind::TypeMismatch,
            format!("text: first argument must be a string, got {:?}", content),
        ));
    };
    let text: &str = &s;
    let rules = Rules::from_steel(&rules)?;
    let template = build_template(&mods)?;
    let entities = entities.unwrap_or_default();

    split(text, &template, &rules, entities.as_slice())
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
        Entity { r#type: kind.to_string(), offset: offset as _, length: length as _ }
    }

    fn rules(blocks: &[EntityKind]) -> Rules {
        Rules::new(blocks)
    }

    fn show(items: &[Item]) -> String {
        items
            .iter()
            .map(|i| match i {
                Item::Plain(r) => format!("[{}]", r.text),
                Item::Block { kind, children } => format!("{}({})", kind.name(), show(children)),
            })
            .collect()
    }

    fn run(text: &str, ents: Vec<Entity>, blocks: &[EntityKind]) -> Vec<Item> {
        split(text, &RichText::plain(""), &rules(blocks), &ents)
    }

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
    fn unknown_rule_key_is_an_error() {
        let triple = make_steel_list(vec![
            SteelVal::SymbolV("blockqoute".into()),
            SteelVal::BoolV(false),
            SteelVal::BoolV(true),
        ]);
        assert!(Rules::from_steel(&make_steel_list(vec![triple])).is_err());
    }

    #[test]
    fn bare_wrapper_keeps_default_styles() {
        let triple = make_steel_list(vec![
            SteelVal::SymbolV("pre".into()),
            SteelVal::BoolV(false),
            SteelVal::BoolV(true),
        ]);
        let r = Rules::from_steel(&make_steel_list(vec![triple])).unwrap();
        assert!(r.blocks.contains(&EntityKind::Pre));
        assert!(r.styles.contains_key(&EntityKind::Pre));
    }

    #[test]
    fn empty_mod_list_clears_default_styles() {
        let triple = make_steel_list(vec![
            SteelVal::SymbolV("text_link".into()),
            make_steel_list(vec![]),
            SteelVal::BoolV(false),
        ]);
        let r = Rules::from_steel(&make_steel_list(vec![triple])).unwrap();
        assert!(r.styles[&EntityKind::TextLink].is_empty());
    }
}