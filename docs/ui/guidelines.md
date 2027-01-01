# Terminal UI guidelines

Start with a similar screen in Didakt. Reuse its controls, spacing and keyboard behavior where they fit.

## Layout

- Design for a desktop terminal (144 columns by 43 rows). Leave space below section headings and keep the first control visible in shorter windows.
- Reserve the status bar for global actions such as Settings. Put screen-specific actions in the screen's footer. For example, Open and Resume belong in the Saved papers footer.
- Keep routine hints like `↑/↓ Move` in shortcut help. Use the footer for less obvious actions, such as reordering a paper.
- Number items `1, 2, 3` and use spaces for alignment. Show a scrollbar only when the list overflows, counting wrapped lines.

## Keyboard and mouse

- Make every action reachable by keyboard, including inline actions like Show more and buttons in the footer. Try the whole interaction without a mouse.
- Prefer familiar single keys for pane actions. If a key conflicts with typing or Vim bindings, use `prefix` followed by a letter. For example, `prefix` then `s` opens Settings.
- Avoid function keys, Page Up, Page Down and Alt/Option shortcuts. Preserve pasted text and characters typed with Option.
- Use the shared hover styles. Hover alone should never underline text, including in the Terminal theme and with `NO_COLOR` set.

## Dialogs and modals

- Cycle through visible, focusable sections in layout order with `Tab` and in reverse with `Shift+Tab`. Within a section, arrow keys and `h`, `j`, `k`, `l` stop at the first and last items. Preserve typing and cursor movement in text fields.
- For a single row of choices, also accept `↓` or `j` for next and `↑` or `k` for previous.
- Use a single caret only at the left edge of a focused list or navigation row. Keep carets off headings and out of buttons and other controls.
- Highlight focused controls without shifting labels or relying on color or underlines. Keep focus distinct from selection. Moving focus must never apply or discard changes.
- Use the shared backdrop to dim the workspace behind a modal. Keep the active dialog at full contrast and dim parent dialogs only once. If a modal covers a PDF, check that the image returns when the modal closes.
- Test both ends of each section and caret placement in desktop and compact layouts.

## Terminal compatibility

- Prefer recognizable monochrome icons. Check their width, alignment and contrast in more than one terminal. If an icon is unclear or renders inconsistently, fall back to a short text label.
- If a feature depends on a particular font, terminal capability or setting, explain what it needs and show how it works without that support.
