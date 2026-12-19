# Changelog

## Unreleased

- Dropped files load as one "Opening files" job, like files picked with File ▸ Open: it can be
  cancelled, and a file that cannot be read is named in the error even when the others load.
- Files larger than 32 MiB open with File ▸ Open instead of being refused.
- Picked MiniSEED files whose records leave the sequence number blank load, because every opened
  file named `.mseed`, `.msd` or `.seed` is read as MiniSEED and `.sac` as SAC, as dropped files
  already were.
- A dataset bundle that replaces the session stops the watch on the files it replaced, also when
  it was dropped or picked in a browser without the File System Access API.
- A screen reader names the STA/LTA detector's variant options "centered" and "right", in a group
  named "Variant", instead of calling both of them "Variant".
- Keyboard shortcuts such as Ctrl+A work on non-Latin keyboard layouts while an accessibility
  control has focus, as they do on the canvas.
- On screen, characters the bundled fonts lack, such as emoji, are drawn with the browser's fonts
  instead of a placeholder box. Exported PNGs still use only the bundled fonts.
