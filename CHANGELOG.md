# Changelog

## Unreleased

- Keyboard shortcuts such as Ctrl+A work on non-Latin keyboard layouts while an accessibility
  control has focus, as they do on the canvas.
- Dropped files load as one "Opening files" job, like files picked with File ▸ Open: it can be
  cancelled, and a file that cannot be read is named in the error even when the others load.
- On screen, characters the bundled fonts lack, such as emoji, are drawn with the browser's fonts
  instead of a placeholder box. Exported PNGs still use only the bundled fonts.
