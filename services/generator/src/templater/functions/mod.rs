mod colors;
mod helpers;
mod nodes;
mod paints;
mod shapes;
mod style;
mod text;
mod units;

use steel::rvals::SteelVal;
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

pub fn register_all(engine: &mut Engine) {
    engine.register_value("payload", SteelVal::ListV(Default::default()));
    engine.register_fn("string-byte-length", |s: String| s.len());

    units::register(engine);
    colors::register(engine);
    paints::register(engine);
    shapes::register(engine);
    style::register(engine);
    text::register(engine);
    nodes::register(engine);


    engine.compile_and_run_raw_program(
            r#"
            (define (text content #:entities [entities #f] . mods)
                (%make-text content mods entities))
            (define (get-payload m key default)
                (if (hash-contains? m key) (hash-ref m key) default))
            (define (style . mods) (%make-style mods))
            (define (circle . args) (%make-circle args))
            (define (rect . args) (%make-rect args))
            (define (node . args) (%make-node args))
            (define (shape kind . mods) (%make-shape kind mods))
            (define (linear-gradient . args) (%make-linear-gradient args))
            (define (radial-gradient . args) (%make-radial-gradient args))
            (define (sweep-gradient . args) (%make-sweep-gradient args))
            (define (rounded-rect . args) (%make-rounded-rect args))
            (define (padding . args) (%make-padding args))
            (define (image data . args) (%make-image data args))
            "#,
        ).expect("Failed to register Scheme wrapper functions");
}
