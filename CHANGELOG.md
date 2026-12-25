# Changelog

## Unreleased

- **Breaking:** a dropped file larger than 32 MiB is refused, as File ▸ Open already refused it,
  with an error that names the file. Dropping used to load such a file.
- A low-pass or band-pass shows the same band at every zoom. Zooming out under the Adaptive visible
  length used to remove it without a notice: a 3 Hz signal in a 1–5 Hz band was gone from a
  5-minute window on. "Allow downsampling" now only acts under the four fixed visible lengths.
- Filters with corners far below the sampling rate, such as a 500 s low-pass on 100 Hz data, no
  longer grow without bound.
- Panning, zooming and filtering process only the channels on screen instead of every loaded one.
- One undefined sample no longer breaks the waterfall for every channel, nor blanks its own channel
  when Demean is on. Undefined samples, such as the blinded ends of a SeisBench annotation trace,
  are transparent. A filter can still leave the rest of the segment undefined.
- Dropped files load as one "Opening files" job, like files picked with File ▸ Open: it can be
  cancelled, and a file that cannot be read is named in the error even when the others load. A
  dataset bundle dropped on its own still stops the running load, as an example does.
- An FDSN waveform download that finds no data says so and changes nothing. It used to delete every
  marker and event of the session.
- An empty MiniSEED record in a download or a live stream no longer breaks every view until
  File ▸ Close all.
- Files opened and waveforms downloaded while a live stream receives data stay beside it, instead of
  vanishing with its next packet.
- Opening many files, `:` commands, event edits and live packets no longer copy the samples of every
  loaded trace, which made a large directory slow to open and doubled the memory it needed.
- Files, downloads and live packets no longer stay in memory after newer data has replaced them,
  nor a second time while they are loaded. Watching a growing file used to run out of memory.
- Delete selected and Clear all in the Markers window wait while an example or dataset bundle
  loads, as they already did for file loads, since the loaded markers would replace the edit.
- Delete and Backspace on the traces wait for the same jobs as those buttons, instead of removing
  markers that the job's result would bring back.
- Deleting an event's last marker just before a reload, a watched-file check, a catalog search or a
  snuffling run no longer removes the event again after that job has brought it back.
- The traces of a live stream stay on screen while the view with the next packet is computed, and
  keep updating when packets arrive faster than that. Every packet used to replace them with
  "Loading…".
- An open live stream loses no data while an analysis, a figure or a download runs for more than 10
  seconds. Only a backlog of more than 8 MiB still drops packets.
- When a SeedLink server refuses a request, such as the station, the selector or SeedLink 4 itself,
  the stream ends and shows the server's answer instead of staying empty.
- A classic SeedLink selector with a location code, such as `00BHZ`, selects that location. It used
  to select nothing.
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
- Reload and Watch Files read only files that loaded. After opening a directory, they used to read
  every other file in it, such as a README, again and again. A file that failed to load is named once
  and stays named while Watch Files reads others. Open it again to retry it.
- Loading a StationXML or station file from disk updates the traces, their order and their labels at
  once, as fetching the same data from a data center does.
- A screen reader names the STA/LTA detector's variant options "centered" and "right", in a group
  named "Variant", instead of calling both of them "Variant".
- Keyboard shortcuts such as Ctrl+A work on non-Latin keyboard layouts while an accessibility
  control has focus, as they do on the canvas.
- On screen, characters the bundled fonts lack, such as emoji, are drawn with the browser's fonts
  instead of a placeholder box. Exported PNGs still use only the bundled fonts.
