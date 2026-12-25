# Changelog

## Unreleased

- **Breaking:** a dropped file larger than 32 MiB is refused, as File ▸ Open already refused it,
  with an error that names the file. Dropping used to load such a file.
- Dropped files load as one "Opening files" job, like files picked with File ▸ Open: it can be
  cancelled, and a file that cannot be read is named in the error even when the others load. A
  dataset bundle dropped on its own still stops the running load, as an example does.
- Delete selected and Clear all in the Markers window wait while an example or dataset bundle
  loads, as they already did for file loads, since the loaded markers would replace the edit.
- Delete and Backspace on the traces wait for the same jobs as those buttons, instead of removing
  markers that the job's result would bring back.
- Deleting an event's last marker just before a reload, a watched-file check, a catalog search or a
  snuffling run no longer removes the event again after that job has brought it back.
- MiniSEED files whose records leave the sequence number blank load however they are opened: a
  file whose content names no format is read as MiniSEED when it is named `.mseed`, `.msd` or
  `.seed`. A file still loads as what its content is, whatever its name.
- Moving the canvas while Python is busy for more than 30 seconds no longer restarts Python, which
  lost all loaded data. Neither does a view that takes that long itself. The status line offers
  "Restart Python" when any work looks stuck, also while it shows another job.
- An open figure window asks for one figure at a time. Dragging the canvas or following a live stream
  used to queue one for every frame, which filled the queue and refused other work.
- A dataset bundle that replaces the session stops the watch on the files it replaced, also when
  it was dropped or picked in a browser without the File System Access API.
- A screen reader names the STA/LTA detector's variant options "centered" and "right", in a group
  named "Variant", instead of calling both of them "Variant".
- Keyboard shortcuts such as Ctrl+A work on non-Latin keyboard layouts while an accessibility
  control has focus, as they do on the canvas.
- On screen, characters the bundled fonts lack, such as emoji, are drawn with the browser's fonts
  instead of a placeholder box. Exported PNGs still use only the bundled fonts.
