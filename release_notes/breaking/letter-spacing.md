gpui: Track text with `Styled::letter_spacing` or `TextStyle::letter_spacing`.
The space goes between characters without changing kerning, and wrapping,
truncation, hit testing and caret positions account for it. If you build a
`TextRun` field by field, set `letter_spacing` from the text style, or use
`TextStyle::to_run`. Struct literals of `TextStyle` need the new field too.
