;; Copyright 2026 The Quotehuna Authors
;; SPDX-License-Identifier: Apache-2.0

(define theme-bg-color     (hex "#EFFDDE"))
(define theme-link-color   (hex "#4CA635"))
(define theme-code-family  "SF Mono")
(define theme-code-color   (hex "#64AA7C"))
(define theme-forwarded-color (hex "#7DD071"))
(define theme-pre-bg       (hex "#DBF1D0"))
(define theme-block-bar (hex "#56A373"))
(define theme-pre-header   (hex "#56A3733B"))
(define theme-pre-label theme-block-bar)
(define theme-quote-bg   (hex "#4CA6351F"))

; From https://github.com/DrKLO/Telegram/blob/master/TMessagesProj/src/main/java/org/telegram/ui/ActionBar/MessageDrawable.java#L745
(define tail-path
  "M 5.708 0 A 6.5 10 0 0 1 0.477 9.808 A 0.5 0.5 0 0 0 0.143 10.423 L 0.204 10.638 A 0.5 0.5 0 0 0 0.685 11 L 6.708 11 L 6.708 0 Z")
; From https://github.com/TelegramMessenger/Telegram-Android/blob/master/TMessagesProj/src/main/res/drawable/iv_pullquote.xml
(define quote-icon-path
  "M 2.180 0.000 C 3.384 0.000 4.360 0.989 4.360 2.209 C 4.451 3.138 4.355 4.089 4.075 5.061 C 3.878 5.740 3.588 6.400 3.202 7.041 C 2.913 7.521 2.312 7.710 1.801 7.481 L 1.734 7.451 C 1.325 7.267 1.150 6.780 1.350 6.378 C 1.629 5.817 1.826 5.265 1.940 4.723 C 1.961 4.620 1.982 4.516 2.000 4.410 C 0.880 4.317 0.000 3.367 0.000 2.209 C 0.000 0.989 0.976 0.000 2.180 0.000 Z M 7.729 0.000 C 8.933 0.000 9.909 0.989 9.909 2.209 C 10.000 3.138 9.904 4.089 9.624 5.061 C 9.427 5.740 9.137 6.400 8.751 7.041 C 8.462 7.521 7.861 7.710 7.350 7.481 L 7.283 7.451 C 6.874 7.267 6.699 6.780 6.899 6.378 C 7.178 5.817 7.375 5.265 7.489 4.723 C 7.510 4.620 7.531 4.516 7.549 4.410 C 6.429 4.317 5.549 3.367 5.549 2.209 C 5.549 0.989 6.525 0.000 7.729 0.000 Z")

(define (status-color role)
  (cond
    [(equal? role "creator")       (hex "#955CDB")]
    [(equal? role "administrator") (hex "#40A920")]
    [else                          (hex "#999999")]))

(define (status-bg role)
  (cond
    [(equal? role "creator")       (hex "#955CDB1F")]
    [(equal? role "administrator") (hex "#40A9201F")]
    [else                          (hex "#00000000")]))

(define (avatar m)
  (define img (get-payload m 'image #f))
  (node (style (relative) (direction 'row) (align-items 'center) (justify-content 'center)
          (width (px 36)) (height (px 36))
          (margin-right (px 10)))
    (if img
      (image img (circle (px 36)))
      (node (style (relative) (width (px 36)) (height (px 36))
              (direction 'row) (align-items 'center) (justify-content 'center))
        (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
          (shape (circle)
            (fill (linear-gradient
                    (hex (get-payload m 'avatar_color_top "#ddd"))
                    (hex (get-payload m 'avatar_color_bottom "#fff"))))))
        (text (get-payload m 'avatar_initials "CD")
          (size (pt 14)) (color (hex "#ffffff")) (family "sans-serif") (bold))))))

;; keeps bubbles aligned when the avatar is not shown
(define (avatar-spacer)
  (node (style (width (px 36)) (margin-right (px 10)))))

;; mini avatar of the author a message was forwarded from; hidden users get
;; no avatar at all
(define (forwarded-avatar m)
  (define img (get-payload m 'forwarded_image #f))
  (if (get-payload m 'forwarded_hidden #f)
    #f
    (node (style (relative) (direction 'row) (align-items 'center) (justify-content 'center)
            (width (px 21)) (height (px 21)))
      (if img
        (image img (circle (px 21)))
        (node (style (relative) (width (px 21)) (height (px 21))
                (direction 'row) (align-items 'center) (justify-content 'center))
          (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
            (shape (circle)
              (fill (linear-gradient
                      (hex (get-payload m 'forwarded_avatar_color_top "#ddd"))
                      (hex (get-payload m 'forwarded_avatar_color_bottom "#fff"))))))
          (text (get-payload m 'forwarded_avatar_initials "CD")
            (size (pt 7.5)) (color (hex "#ffffff")) (family "sans-serif") (bold)))))))


;; "Forwarded from <name>" label, drawn above the message content
(define (forwarded-label m)
  (define name (get-payload m 'forwarded_username ""))
  (if (equal? name "")
    #f
    (node (style (direction 'row) (align-items 'center)
            (gap (px 4))
            (margin-bottom (px 4)))
      (text "Forwarded from"
        (size (pt 13)) (color theme-forwarded-color) (family "SF Pro Display"))
      (forwarded-avatar m)
      (text name
        (size (pt 13)) (color theme-forwarded-color) (family "SF Pro Display")
        (if (get-payload m 'forwarded_hidden #f) (regular) (bold))))))

(define (header m)
  (define user-status (get-payload m 'user_status ""))
  (define user-role   (get-payload m 'user_role "user"))
  (node (style (flex-row) (align-items 'center) (justify-content 'space-between)
          (margin-bottom (px 4)) (gap (px 6)))
    (text (get-payload m 'username "Clanker Dev")
      (size (pt 15))
      (color (hex (get-payload m 'name_color "#fff")))
      (family "sans-serif") (bold) (wrap #f))
    (if (equal? user-status "")
      #f
      (node (style (relative) (direction 'row) (align-items 'center) (justify-content 'center)
              (padding-xy (px 6) (px 0)) (margin-right (px -6)))
        (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
          (shape (rounded-rect (px 100))
            (fill (solid (status-bg user-role)))))
        (text user-status
          (size (pt 13)) (color (status-color user-role))
          (family "sans-serif") (wrap #f))))))

;; `pre` entities may name the language they contain. Telegram omits it for
;; plain code blocks, so fall back to the same placeholder Telegram uses.
(define (pre-language entity)
  (define language (get-payload entity 'language ""))
  (if (equal? language "") "code" language))

;; Body background layer: starts right of the side bar, square on the left.
(define (body-layer paint)
  (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 6)))
    (shape (rounded-rect (px 0) (px 6) (px 6) (px 0))
      (fill (solid paint)))))

;; Code block.
(define (pre-block inner entity)
  (node (style (relative) (direction 'column)
          (margin-top (px 2)) (margin-bottom (px 2)))
    ;; Bottom layer: whole container in the bar color. Its left sliver is
    ;; the side bar, so the bar shares the container's exact corner radius.
    (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
      (shape (rounded-rect (px 6)) (fill (solid theme-block-bar))))

    ;; Opaque bubble color first, so the translucent tint below doesn't
    ;; blend with the bar color.
    (body-layer theme-bg-color)
    (body-layer theme-pre-bg)

    ;; Header strip, in flow, starting right of the bar.
    (node (style (relative) (direction 'row) (align-items 'center)
            (height (px 22)) (margin-left (px 6))
            (padding (px 0) (px 8) (px 0) (px 6)))
      (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
        (shape (rounded-rect (px 0) (px 6) (px 0) (px 0))
          (fill (solid theme-pre-header))))
      (text (pre-language entity)
        (size (pt 10.5)) (color theme-pre-label)
        (family "SF Pro Display") (bold)))

    ;; Code body, in flow below the header.
    (node (style (margin-top (px 8)) (margin-right (px 8))
            (margin-bottom (px 8)) (margin-left (px 15)))
      inner)))

;; Reusable quote container. `bar` and `tint` are colors; `icon?` toggles the
;; top-right quote glyph.
(define (quote-container author inner bar tint icon?)
  (node (style (relative) (direction 'column)
          (margin-top (px 2)) (margin-bottom (px 6)))
    (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
      (shape (rounded-rect (px 6)) (fill (solid bar))))

    (body-layer theme-bg-color)
    (body-layer tint)

    (node (style (relative) (direction 'column)
            (margin-left (px 4))
            (padding (px 5) (px 22) (px 6) (px 8)))
      (if icon?
        (node (style (absolute) (top (px 6)) (right (px 7))
                (width (px 10)) (height (px 8)))
          (shape (svg-path quote-icon-path)
            (fill (solid bar))))
        #f)

      (if (and author (not (equal? author "")))
        (node (style (margin-bottom (px 2)))
          (text author
            (size (pt 13))
            (color bar)
            (family "SF Pro Display")
            (bold)
            (text-overflow 'ellipsis)
            (wrap #f)))
        #f)

      inner)))

;; Quoted text of a reply. A plain reply is clamped to one line, as Telegram
;; does. A quote reply shows the full quoted fragment.
(define (reply-text reply is-quote?)
  (if is-quote?
    (text (get-payload reply 'content "")
      #:entities (get-payload reply 'entities #f)
      #:rules text-rules
      (size (pt 15))
      (overflow-wrap 'anywhere)
      (color (hex "#000000"))
      (family "SF Pro Display"))
    (text (get-payload reply 'content "")
      #:entities (get-payload reply 'entities #f)
      #:rules reply-rules
      (size (pt 15))
      (overflow-wrap 'anywhere)
      (line-clamp 1)
      (color (hex "#000000"))
      (family "SF Pro Display"))))

(define (reply-quote m)
  (define reply (get-payload m 'reply #f))
  (if reply
    (quote-container
      (get-payload reply 'username "")
      (reply-text reply (get-payload reply 'is_quote #f))
      (hex (get-payload reply 'name_color "#56A373"))
      (hex (string-append (get-payload reply 'name_color "#56A373") "1F"))
      (get-payload reply 'is_quote #f))
    #f))

(define reply-rules
  (rules
    (on '(links bot_command) #:style (list (color theme-link-color)))
    (on 'mono                #:style (list (family theme-code-family) (color theme-code-color)))))

(define text-rules
  (rules
    reply-rules
    (on 'pre    #:block pre-block)
    (on 'quotes #:block (lambda (inner entity)
                          (quote-container #f inner theme-block-bar theme-quote-bg #t)))))

(define (render-message m)
  (define start? (get-payload m 'group_start #t))
  (define end?   (get-payload m 'group_end #t))

  (node (style (flex-row) (align-items 'end)
          (padding (px 2) (px 4) (if end? (px 4) (px 0)) (px 1)))

    (if end? (avatar m) (avatar-spacer))

    (node (style (direction 'column) (relative)
            (padding (px 10) (px 14) (px 14) (px 10))
            (max-width (px 400)))

      (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
        (shape (rounded-rect (if start? (px 16) (px 6))
                 (px 16)
                 (px 16)
                 (if end? (px 0) (px 6)))
          (fill (solid theme-bg-color))))

      (if end?
        (node (style (absolute) (left (px -5.508)) (bottom (px 0))
                (width (px 6.708)) (height (px 11)))
          (shape (svg-path tail-path)
            (fill (solid theme-bg-color))))
        #f)

      (if start? (header m) #f)

      (forwarded-label m)

      (reply-quote m)

      (text (get-payload m 'content "")
        #:entities (get-payload m 'entities #f)
        #:rules text-rules
        (size (pt 15))
        (overflow-wrap 'anywhere)
        (color (hex "#000000"))
        (family "SF Pro Display")))))

(%make-node
  (cons (style (flex-column) (align-items 'start))
    (map render-message (hash-ref payload 'messages))))
