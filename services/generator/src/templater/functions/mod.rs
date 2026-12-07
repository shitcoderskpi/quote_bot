mod colors;
pub(crate) mod helpers;
mod nodes;
mod paints;
mod shapes;
mod style;
mod text;
mod units;
pub mod entities;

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
    entities::register(engine);


    engine.compile_and_run_raw_program(
        r#"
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
(define (%proc? v) (function? v))

(define (%rule-wrapper v)
  (cond [(%proc? v) v]
        [(and (list? v) (not (null? v)) (%proc? (car (reverse v))))
         (car (reverse v))]
        [else #f]))

(define (%rule-mods v)
  (cond [(%proc? v) #f]
        [(list? v) (if (%rule-wrapper v) (reverse (cdr (reverse v))) v)]
        [else (error! "text: #:rules values must be a procedure or a list of mods, got" v)]))

(define (%rules->triples rules)
  (map (lambda (k)
         (let ([v (hash-ref rules k)])
           (list k (%rule-mods v) (if (%rule-wrapper v) #t #f))))
       (hash-keys->list rules)))

(define (%render-items items rules)
  (if (and (null? (cdr items)) (not (car (car items))))
      (cadr (car items))
      (%stack-column
        (map (lambda (it)
               (let ([kind (car it)] [payload (cadr it)])
                 (if kind
                     ((%rule-wrapper (hash-ref rules kind))
                      (%render-items payload rules))
                     payload)))
             items))))

(define (text content #:entities [entities #f] #:rules [rules (hash)] . mods)
  (%render-items
    (%make-text-pieces content mods entities (%rules->triples rules))
    rules))
    "#,
    ).expect("Failed to register Scheme wrapper functions");
}
