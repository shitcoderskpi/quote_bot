(define theme-bg-color     (hex "#2A2F33"))
(define theme-link-color   (hex "#4B8FCA"))
(define theme-code-family  "SF Mono")
(define theme-code-color   (hex "#BFD4E7"))
(define theme-forwarded-color (hex "#77BCFC"))
(define theme-pre-bg       (hex "#0A0C0D"))
(define theme-pre-bar      (hex "#BDD3E5"))
(define theme-pre-header   (hex "#BDD3E573"))
(define theme-pre-label    theme-pre-bar)

; From https://github.com/DrKLO/Telegram/blob/master/TMessagesProj/src/main/java/org/telegram/ui/ActionBar/MessageDrawable.java#L745
(define tail-path
  "M 5.708 0 A 6.5 10 0 0 1 0.477 9.808 A 0.5 0.5 0 0 0 0.143 10.423 L 0.204 10.638 A 0.5 0.5 0 0 0 0.685 11 L 6.708 11 L 6.708 0 Z")

(define (status-color role)
  (cond
    [(equal? role "creator")       (hex "#955CDB")]
    [(equal? role "administrator") (hex "#40A920")]
    [else                          (hex "#ffffffb3")]))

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

;; Placeholder until the hook can see the entity's language.
(define pre-language-placeholder "code")

;; Body background layer: starts right of the side bar, square on the left.
(define (pre-body-layer paint)
  (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 6)))
    (shape (rounded-rect (px 0) (px 6) (px 6) (px 0))
      (fill (solid paint)))))

;; Code block.
(define (pre-block inner)
  (node (style (relative) (direction 'column)
          (margin-top (px 2)) (margin-bottom (px 2)))
    ;; Bottom layer: whole container in the bar color. Its left sliver is
    ;; the side bar, so the bar shares the container's exact corner radius.
    (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
      (shape (rounded-rect (px 6)) (fill (solid theme-pre-bar))))

    ;; Opaque bubble color first, so the translucent tint below doesn't
    ;; blend with the bar color.
    (pre-body-layer theme-bg-color)
    (pre-body-layer theme-pre-bg)

    ;; Header strip, in flow, starting right of the bar.
    (node (style (relative) (direction 'row) (align-items 'center)
            (height (px 22)) (margin-left (px 6))
            (padding (px 0) (px 8) (px 0) (px 6)))
      (node (style (absolute) (inset (px 0) (px 0) (px 0) (px 0)))
        (shape (rounded-rect (px 0) (px 6) (px 0) (px 0))
          (fill (solid theme-pre-header))))
      (text pre-language-placeholder
        (size (pt 10.5)) (color theme-pre-label)
        (family "SF Pro Display") (bold)))

    ;; Code body, in flow below the header.
    (node (style (margin-top (px 8)) (margin-right (px 8))
            (margin-bottom (px 8)) (margin-left (px 15)))
      inner)))

(define link-mods (list (color theme-link-color) (underline)))

(define text-rules
  (hash
    'text_link    link-mods
    'url          link-mods
    'mention      link-mods
    'text_mention link-mods
    'hashtag      link-mods
    'cashtag      link-mods
    'email        link-mods
    'phone_number link-mods
    'bot_command  (list (color theme-link-color))
    'code         (list (family theme-code-family) (color theme-code-color))
    'pre          (list (family theme-code-family) (color theme-code-color)
                        pre-block)))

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
        (node (style (absolute) (left (px -5.708)) (bottom (px 0))
                (width (px 6.708)) (height (px 11)))
          (shape (svg-path tail-path)
            (fill (solid theme-bg-color))))
        #f)

      (if start? (header m) #f)

      (forwarded-label m)

      (text (get-payload m 'content "")
        #:entities (get-payload m 'entities #f)
        #:rules text-rules
        (size (pt 15))
        (overflow-wrap 'anywhere)
        (color (hex "#D8DFE5"))
        (family "SF Pro Display")))))

(%make-node
  (cons (style (flex-column) (align-items 'start))
    (map render-message (hash-ref payload 'messages))))