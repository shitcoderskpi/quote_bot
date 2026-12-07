use quote_generator::primitives::{Renderer, Viewport};
use quote_generator::proto::quote::{Author, Entity, QuoteMessage, QuoteRequest};
use quote_generator::renderer::{RenderContext, SceneTask};
use quote_generator::templater::Templater;
use vello::Scene;
use webpx::{Encoder, Preset, Unstoppable};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let theme = std::env::args().nth(1).unwrap_or_else(|| "light".into());
    let content = "fn main() {\n    let greeting = \"hello, pre block\";\n    println!(\"{greeting}\");\n}";
    let req = QuoteRequest {
        theme: theme.clone(),
        dpi: Some(150),
        req_id: "preview".into(),
        messages: vec![QuoteMessage {
            author: Some(Author {
                username: "Test User".into(),
                user_status: Some("member".into()),
                user_role: Some("member".into()),
                ..Default::default()
            }),
            content: content.into(),
            entities: vec![Entity {
                r#type: "pre".into(),
                offset: 0,
                length: content.len() as i32,
            }],
            ..Default::default()
        }],
    };

    let template = std::fs::read_to_string(format!(
        "{}/templates/{theme}.scm",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    let mut templater = Templater::new();
    let executable = templater.compile(template)?;
    let node = templater.render_template(&executable, req)?;
    let mut renderer = Renderer::new();
    let (width, height, root) = renderer.compute_layout(&node, Viewport { width: 1.0, height: 1.0 })?;
    let scale = 150.0 / 96.0;
    let w = (width * scale).ceil() as u32;
    let h = (height * scale).ceil() as u32;
    let mut scene = Scene::new();
    renderer.render_scaled(&mut scene, &node, root, scale, 0);

    let ctx = RenderContext::new()?;
    ctx.send_render_task(SceneTask::new(scene, w, h))?;
    let job = ctx.output_receiver().recv()?;
    let pixels = job.frame?;
    let webp = Encoder::new_rgba(&pixels, w, h)
        .preset(Preset::Text)
        .lossless(true)
        .method(0)
        .encode(Unstoppable)?;
    let path = format!("/tmp/pre-{theme}.webp");
    std::fs::write(&path, webp)?;
    eprintln!("wrote {path}: {w}x{h}");
    Ok(())
}
