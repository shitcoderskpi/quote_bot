// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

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

(struct %rule     (sel mods replace? wrapper))
(struct %rule-set (entries wrappers native))

(define (on sel #:style [style #f] #:replace [replace #f] #:block [block #f])
  (let ([styled? (list? style)] [replaced? (list? replace)])
    (cond [(and styled? replaced?) (error! "on: give #:style or #:replace, not both")]
          [(and block (not (function? block))) (error! "on: #:block must be a procedure, got" block)]
          [else (%rule sel (cond [replaced? replace] [styled? style] [else '()]) replaced? block)])))

(define (%entries item)
  (cond [(%rule-set? item) (%rule-set-entries item)]
        [(%rule? item)
         (map (lambda (k) (%rule k (%rule-mods item) (%rule-replace? item) (%rule-wrapper item)))
              (%expand-kinds (%rule-sel item)))]
        [else (error! "rules: expected (on ...) or another rules set, got" item)]))

(define (%wrapper-table entries)
  (let loop ([es entries] [h (hash)])
    (cond [(null? es) h]
          [(%rule-wrapper (car es))
           (loop (cdr es) (hash-insert h (%rule-sel (car es)) (%rule-wrapper (car es))))]
          [else (loop (cdr es) h)])))

(define (rules . items)
  (let ([entries (apply append (cons '() (map %entries items)))])
    (%rule-set entries
               (%wrapper-table entries)
               (%compile-rules
                 (map (lambda (r) (list (%rule-sel r) (%rule-mods r) (%rule-replace? r)
                                        (if (%rule-wrapper r) #t #f)))
                      entries)))))

(define %default-rules (rules))

;; Block wrappers keep their old `(lambda (inner) ...)` shape or take the
;; entity metadata as a second argument: `(lambda (inner entity) ...)`.
(define (%call-block wrapper inner entity)
  (if (>= (arity? wrapper) 2)
      (wrapper inner entity)
      (wrapper inner)))

(define (%render-items items wrappers)
  (if (and (null? (cdr items)) (not (car (car items))))
      (cadr (car items))
      (%stack-column
        (map (lambda (it)
               (if (car it)
                   (let ([wrapper (hash-ref wrappers (car it))])
                     (%call-block wrapper
                                  (%render-items (caddr it) wrappers)
                                  (cadr it)))
                   (cadr it)))
             items))))

(define (text content #:entities [entities #f] #:rules [rs %default-rules] . mods)
  (cond [(not (%rule-set? rs)) (error! "text: #:rules must come from (rules ...), got" rs)]
        [(or (not entities) (null? entities)) (%make-plain-text content mods)]
        [else (%render-items (%make-text-pieces content mods entities (%rule-set-native rs))
                             (%rule-set-wrappers rs))]))
    "#,
    ).expect("Failed to register Scheme wrapper functions");
}
