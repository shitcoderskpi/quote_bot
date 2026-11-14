mod types;
mod functions;
pub mod image;

use crate::primitives::node::Node;
use crate::proto::quote::SerializableMessage;
use crate::templater::image::SteelImage;
use steel::HashMap;
use steel::SteelErr;
use steel::compiler::program::Executable;
use steel::gc::Gc;
use steel::rvals::IntoSteelVal;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
pub use types::SchemeNode;
use types::TextEntities;

pub struct Symbols {
    username: SteelVal,
    user_status: SteelVal,
    user_role: SteelVal,
    content: SteelVal,
    image: SteelVal,
    avatar_initials: SteelVal,
    avatar_color_top: SteelVal,
    avatar_color_bottom: SteelVal,
    name_color: SteelVal,
}

impl Symbols {
    fn default() -> Self {
        Self {
            username: SteelVal::SymbolV("username".into()),
            user_status: SteelVal::SymbolV("user_status".into()),
            user_role: SteelVal::SymbolV("user_role".into()),
            content: SteelVal::SymbolV("content".into()),
            image: SteelVal::SymbolV("image".into()),
            avatar_initials: SteelVal::SymbolV("avatar_initials".into()),
            avatar_color_top: SteelVal::SymbolV("avatar_color_top".into()),
            avatar_color_bottom: SteelVal::SymbolV("avatar_color_bottom".into()),
            name_color: SteelVal::SymbolV("name_color".into()),
        }
    }
}

pub struct Templater {
    engine: Engine,
    symbols: Symbols,
    payload_map: HashMap<SteelVal, SteelVal>,
}

impl Templater {
    pub fn new() -> Self {
        let mut engine = Engine::new();
        functions::register_all(&mut engine);
        Self {
            engine,
            symbols: Symbols::default(),
            payload_map: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub fn compile_str(&mut self, template_src: &'static str) -> Result<Executable, SteelErr> {
        let program = self.engine.emit_raw_program_no_path(template_src)?;
        let executable = self.engine.raw_program_to_executable(program)?;
        Ok(executable)
    }
    pub fn compile(&mut self, template_src: String) -> Result<Executable, SteelErr> {
        let program = self.engine.emit_raw_program_no_path(template_src)?;
        let executable = self.engine.raw_program_to_executable(program)?;
        Ok(executable)
    }

    pub fn update_payload(&mut self, msg: &mut SerializableMessage) -> Result<(), SteelErr> {
        self.payload_map.clear();
        let initials = msg.username.split_whitespace()
            .take(2)
            .filter_map(|s| s.chars().next())
            .collect::<String>()
            .to_uppercase();
        self.payload_map.insert(self.symbols.avatar_initials.clone(), SteelVal::StringV(initials.into()));
        self.payload_map.insert(self.symbols.username.clone(), SteelVal::StringV(std::mem::take(&mut msg.username).into()));

        if let Some(status) = msg.user_status.take() {
            self.payload_map.insert(self.symbols.user_status.clone(), SteelVal::StringV(status.into()));
        }
        if let Some(role) = msg.user_role.take() {
            self.payload_map.insert(self.symbols.user_role.clone(), SteelVal::StringV(role.into()));
        }

        let entities = TextEntities(std::mem::take(&mut msg.entities).into_boxed_slice());

        self.payload_map.insert(self.symbols.content.clone(),
                                SteelVal::StringV(std::mem::take(&mut msg.content).into())
        );

        let image = std::mem::take(&mut msg.image);
        if !image.is_empty() {
            self.payload_map.insert(
                self.symbols.image.clone(),
                SteelImage::new(image.into_boxed_slice()).into_steelval(),
            );
        }

        let (top, bottom) = Self::grad_colors(msg.grad_id as u64);
        self.payload_map.insert(self.symbols.avatar_color_top.clone(), SteelVal::StringV(top.into()));
        self.payload_map.insert(self.symbols.avatar_color_bottom.clone(), SteelVal::StringV(bottom.into()));
        self.payload_map.insert(self.symbols.name_color.clone(), SteelVal::StringV(Self::peer_color(msg.grad_id as u64).into()));

        let payload_val = SteelVal::HashMapV(Gc::new(self.payload_map.clone()).into());

        self.engine.update_value("payload", payload_val);
        self.engine.update_value("g-entities", entities.into_steelval()?);
        Ok(())
    }

    pub fn render_template(
        &mut self,
        template: &Executable,
        msg: &mut SerializableMessage,
    ) -> Result<Node, Box<dyn std::error::Error>> {
        self.update_payload(msg)?;
        let res = self.engine.run_executable(template)?;
        let last_val = res.last()
            .ok_or("Template returned no value")?;

        extract_node(last_val)
    }

    #[cfg(test)]
    fn compile_and_render_template(
        &mut self,
        template: &'static str,
        msg: &mut SerializableMessage,
    ) -> Result<Node, Box<dyn std::error::Error>> {
        let executable = self.compile_str(template)?;
        self.render_template(&executable, msg)
    }

    fn grad_colors(grad_id: u64) -> (&'static str, &'static str) {
        match grad_id % 7 {
            0 => ("#FF845E", "#D45246"), // Red
            1 => ("#FEBB5B", "#F68136"), // Orange
            2 => ("#B694F9", "#6C61DF"), // Violet
            3 => ("#9AD164", "#46BA43"), // Green
            4 => ("#5BCBE3", "#359AD4"), // Cyan
            5 => ("#5CAFFA", "#408ACF"), // Blue
            _ => ("#FF8AAC", "#D95574"), // Pink
        }
    }

    fn peer_color(grad_id: u64) -> &'static str {
        match grad_id % 7 {
            0 => "#E17076", // Red
            1 => "#EFA65A", // Orange
            2 => "#A695E7", // Purple
            3 => "#7BC862", // Green
            4 => "#6EC9CB", // Cyan
            5 => "#65AADD", // Blue
            _ => "#EE7AAE", // Pink
        }
    }
}

fn extract_node(val: &SteelVal) -> Result<Node, Box<dyn std::error::Error>> {
    let scheme_node = SchemeNode::from_steelval(val)
        .map_err(|e| format!("Template must return a (node ...), got: {:?} ({})", val, e))?;
    Ok(scheme_node.0.borrow_mut().take().ok_or("Reusing root node is forbidden!")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::node::Content;
    use crate::proto::quote::{Entity, SerializableMessage};

    fn epsilon() -> f32 {
        0.1
    }

    #[test]
    fn render_minimal_node() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            "(node (style (width (px 100)) (height (px 50))))",
            &mut SerializableMessage::default(),
        ).unwrap();
        assert!(matches!(node.content, Content::Group(ref c) if c.is_empty()));
        assert_eq!(node.style.layout.size.width, taffy::prelude::Dimension::length(100.0));
        assert_eq!(node.style.layout.size.height, taffy::prelude::Dimension::length(50.0));
    }

    #[test]
    fn render_shape_node() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            "(node (shape (rect) (fill (solid (hex \"#FF0000\")))))",
            &mut SerializableMessage::default(),
        ).unwrap();
        assert!(matches!(node.content, Content::Shape { ref fill, .. } if fill.is_some()));
    }

    #[test]
    fn render_text_from_payload() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'username "Default")))"#,
            &mut SerializableMessage {
                username: "Alice".to_string(),
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "Alice"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_text_payload_default() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'missing_key "fallback")))"#,
            &mut SerializableMessage::default(),
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "fallback"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_avatar_initials() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'avatar_initials "")))"#,
            &mut SerializableMessage {
                username: "John Doe".to_string(),
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "JD"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_avatar_initials_single_name() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'avatar_initials "")))"#,
            &mut SerializableMessage {
                username: "Alice".to_string(),
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "A"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_avatar_initials_three_names() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'avatar_initials "")))"#,
            &mut SerializableMessage {
                username: "Foo Bar Baz".to_string(),
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "FB"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_avatar_colors_by_grad_id() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'avatar_color_top "")))"#,
            &mut SerializableMessage {
                grad_id: 3,
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "#9AD164"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_bold() {
        let mut t = Templater::new();
        let _payload = r#"{"content": "Hello bold world"}"#;
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "Hello bold world".to_string(),
                entities: vec![Entity { r#type: "bold".to_string(), offset: 6, length: 4 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert_eq!(rich.text, "Hello bold world");
                assert!(!rich.spans.is_empty(), "Should have entity spans");
                assert_eq!(rich.spans[0].weight, Some(parley::FontWeight::BOLD));
                assert_eq!(rich.spans[0].range, 6..10);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_italic() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "hi there".to_string(),
                entities: vec![Entity { r#type: "italic".to_string(), offset: 0, length: 2 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert_eq!(rich.spans[0].italic, true);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_link() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "click here".to_string(),
                entities: vec![Entity { r#type: "text_link".to_string(), offset: 6, length: 4 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert_eq!(rich.spans[0].underline, true);
                assert!(rich.spans[0].paint.is_some());
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_nested_nodes() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (style (flex-column))
                 (node (style (width (px 100)) (height (px 30))))
                 (node (style (width (px 100)) (height (px 30)))))"#,
            &mut SerializableMessage::default(),
        ).unwrap();
        match &node.content {
            Content::Group(children) => assert_eq!(children.len(), 2),
            other => panic!("Expected Group with 2 children, got {:?}", other),
        }
    }

    #[test]
    fn render_with_style_modifiers() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (style (flex-row) (align-center) (justify-between)
                         (padding (px 10)) (gap (px 5))
                         (opacity 0.8) (rotate 45)))"#,
            &mut SerializableMessage::default(),
        ).unwrap();
        assert!((node.style.opacity - 0.8).abs() < epsilon());
        assert!((node.style.rotate_deg - 45.0).abs() < epsilon() as f64);
    }

    #[test]
    fn render_invalid_script_returns_error() {
        let mut t = Templater::new();
        let result = t.compile_and_render_template(
            "(this is not valid scheme +++",
            &mut SerializableMessage::default(),
        );
        assert!(result.is_err());
    }

    #[test]
    fn render_with_conditional() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(if #t
                 (node (style (width (px 100)) (height (px 100))))
                 (node (style (width (px 50)) (height (px 50)))))"#,
            &mut SerializableMessage::default(),
        ).unwrap();
        assert_eq!(node.style.layout.size.width, taffy::prelude::Dimension::length(100.0));
        assert_eq!(node.style.layout.size.height, taffy::prelude::Dimension::length(100.0));
    }

    #[test]
    fn render_with_gradients() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r##"(node (shape (rect) (fill (linear-gradient (hex "#FF0000") (hex "#0000FF")))))"##,
            &mut SerializableMessage::default(),
        ).unwrap();
        match &node.content {
            Content::Shape { fill: Some(crate::primitives::paint::Paint::LinearGradient { .. }), .. } => {}
            other => panic!("Expected Shape with LinearGradient fill, got {:?}", other),
        }
    }

    #[test]
    fn render_rounded_rect() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r##"(node (shape (rounded-rect (px 10)) (fill (solid (hex "#000000")))))"##,
            &mut SerializableMessage::default(),
        ).unwrap();
        assert!(matches!(node.content, Content::Shape { .. }));
    }

    #[test]
    fn render_circle_shape() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r##"(node (shape (circle (px 50)) (fill (solid (hex "#FF0000")))))"##,
            &mut SerializableMessage::default(),
        ).unwrap();
        assert!(matches!(node.content, Content::Shape { .. }));
    }

    #[test]
    fn render_avatar_colors_all_grad_ids() {
        let expected_tops = [
            (0, "#FF845E"), // Red
            (1, "#FEBB5B"), // Orange
            (2, "#B694F9"), // Violet
            (3, "#9AD164"), // Green
            (4, "#5BCBE3"), // Cyan
            (5, "#5CAFFA"), // Blue
            (6, "#FF8AAC"), // Pink
        ];
        for (grad_id, expected_top) in expected_tops {
            let mut t = Templater::new();
            let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'avatar_color_top "")))"#,
            &mut SerializableMessage {
                grad_id,
                ..Default::default()
            },
        ).unwrap();
            match &node.content {
                Content::Text(rich) => assert_eq!(rich.text, expected_top, "grad_id={}", grad_id),
                other => panic!("Expected Text for grad_id={}, got {:?}", grad_id, other),
            }
        }
    }

    #[test]
    fn render_avatar_colors_bottom() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'avatar_color_bottom "")))"#,
            &mut SerializableMessage {
                grad_id: 5,
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => assert_eq!(rich.text, "#408ACF"),
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_underline() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "hello".to_string(),
                entities: vec![Entity { r#type: "underline".to_string(), offset: 0, length: 5 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert_eq!(rich.spans[0].underline, true);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_strikethrough() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "hello".to_string(),
                entities: vec![Entity { r#type: "strikethrough".to_string(), offset: 0, length: 5 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert_eq!(rich.spans[0].strikethrough, true);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_code() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "hello".to_string(),
                entities: vec![Entity { r#type: "code".to_string(), offset: 0, length: 5 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert!(rich.spans[0].font_family.is_some());
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_bot_command() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "/start".to_string(),
                entities: vec![Entity { r#type: "bot_command".to_string(), offset: 0, length: 6 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert!(rich.spans[0].paint.is_some());
                assert!(!rich.spans[0].underline);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_url() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "http://a.com".to_string(),
                entities: vec![Entity { r#type: "url".to_string(), offset: 0, length: 12 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert!(rich.spans[0].paint.is_some());
                assert_eq!(rich.spans[0].underline, true);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }

    #[test]
    fn render_with_entities_mention() {
        let mut t = Templater::new();
        let node = t.compile_and_render_template(
            r#"(node (text (get-payload 'content "") #:entities g-entities))"#,
            &mut SerializableMessage {
                content: "@user".to_string(),
                entities: vec![Entity { r#type: "mention".to_string(), offset: 0, length: 5 }],
                ..Default::default()
            },
        ).unwrap();
        match &node.content {
            Content::Text(rich) => {
                assert!(rich.spans[0].paint.is_some());
                assert_eq!(rich.spans[0].underline, true);
            }
            other => panic!("Expected Text, got {:?}", other),
        }
    }
}

