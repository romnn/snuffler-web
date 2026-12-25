//! Files the browser reads for the user: picked and dropped waveform files, picked
//! directories, the watched-file reload, and the single files a metadata picker returns.
//!
//! `bridge.js` hands files over a page at a time.
//! A load is one ledger flow whose children are the per-file `LoadBytes` or
//! `LoadBundle` calls, so a cancel stops it between files.

use std::collections::HashSet;

use super::*;

/// How a loaded file relates to what the pile already holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceLoadMode {
    /// Add the file, as `File ▸ Open` does.
    Append,
    /// Replace the traces an earlier read of the same source installed.
    Replace,
}

/// What loading one browser file did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserFileOutcome {
    Installed,
    /// Pyrocko already held identical content, so nothing changed.
    Duplicate,
}

/// How loading one page of files ended.
enum FilePageOutcome {
    /// `bridge.js` has another page to read.
    More,
    Complete,
    Cancelled {
        /// Lower bound on the files not attempted.
        remaining: u32,
    },
    /// A child failed below the rpc layer (transport, protocol drift, stale
    /// generation), so the flow itself is broken and must not issue further
    /// children.
    /// After a runtime loss they would commit into the replacement interpreter's
    /// fresh session under an already-retired job.
    Aborted(CallError),
}

/// Running totals of one multi-page load.
#[derive(Default)]
struct FileLoadProgress {
    /// Files that changed the pile.
    committed: u32,
    /// Files attempted, whether or not they changed anything.
    processed: u32,
    /// Sources Python accepted, whether or not they changed anything.
    loaded: HashSet<String>,
    failures: Vec<ReloadSourceError>,
}

/// Decodes the protobuf page a `bridge.js` file call resolved to.
pub(super) fn decode_browser_file_page(
    result: Result<JsValue, JsValue>,
    field: &'static str,
    action: &'static str,
) -> Result<BrowserFileLoadPage, BridgeError> {
    let value = result.map_err(|error| BridgeError::browser(action, js_value_to_string(error)))?;
    let bytes = uint8_array_bytes(value, field)?;
    proto::decode_message(&bytes, field).map_err(Into::into)
}

/// The files of a picker page, all or nothing.
pub(super) fn file_page_files(
    page: BrowserFileLoadPage,
) -> Result<Vec<pb::BrowserFile>, BridgeError> {
    if page.cancelled {
        return Ok(Vec::new());
    }
    // These aggregate imports are all-or-error: silently loading four of five
    // station files would leave the user with an incomplete table and no signal,
    // so any per-file failure (oversized, unreadable) rejects the operation.
    if !page.failures.is_empty() {
        return Err(BridgeError::browser(
            "reading selected files",
            page.failures
                .iter()
                .map(|failure| format!("{}: {}", failure.name, failure.detail))
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    Ok(page.files)
}

/// The UTF-8 texts of the files a metadata picker returned.
pub(super) fn picked_file_texts(
    result: Result<JsValue, JsValue>,
    field: &'static str,
    action: &'static str,
) -> Result<Vec<String>, BridgeError> {
    let page = decode_browser_file_page(result, field, action)?;
    file_page_files(page)?
        .into_iter()
        .map(|file| {
            String::from_utf8(file.content).map_err(|error| {
                BridgeError::browser("decoding a selected text file", error.to_string())
            })
        })
        .collect()
}

/// Tells `bridge.js` which version of a file is now loaded, so the watched-file poll
/// only rereads a file handle once it changes again, and a bundle forgets the files it
/// replaced even when it has no handle of its own.
fn acknowledge_source(file: &pb::BrowserFile) {
    js_acknowledge_sources(
        BrowserSourceAckList {
            sources: vec![BrowserSourceAck {
                source_id: file.source_id.clone(),
                last_modified: file.last_modified,
                bundle: file.bundle,
            }],
        }
        .encode_to_vec(),
    );
}

/// Loads one file as a bundle or as waveforms, depending on what `bridge.js` saw.
///
/// A bundle replaces the pile, so it retires the live session, but only the one that
/// was current when the load was asked for (`fence`): reading the file can take long
/// enough for the user to start a newer stream, which must survive.
async fn load_browser_file(
    inner: &Rc<RefCell<Inner>>,
    file: &mut pb::BrowserFile,
    mode: SourceLoadMode,
    fence: LiveSessionEpoch,
) -> Result<BrowserFileOutcome, CallError> {
    let content = std::mem::take(&mut file.content);
    if file.bundle {
        let retire = inner.borrow().is_same_live_session(fence);
        if retire {
            retire_live_session(inner);
        }
        return client()
            .load_bundle(pb::LoadBundleRequest {
                url: String::new(),
                sha256: String::new(),
                content,
                name: file.name.clone(),
                marker_budget: Some(standard_marker_budget()),
            })
            .await
            .map(|bundle| {
                inner.borrow_mut().install_bundle_content(bundle);
                BrowserFileOutcome::Installed
            });
    }
    client()
        .load_bytes(pb::LoadBytesRequest {
            name: file.name.clone(),
            format: "detect".to_owned(),
            append: true,
            content,
            source_id: file.source_id.clone(),
            replace_source: mode == SourceLoadMode::Replace && !file.source_id.is_empty(),
        })
        .await
        .map(|result| {
            let outcome = if result.loaded {
                BrowserFileOutcome::Installed
            } else {
                BrowserFileOutcome::Duplicate
            };
            inner.borrow_mut().install_waveform_content(result);
            outcome
        })
}

/// Loads every file of one page, stopping at a cancel or a broken flow.
async fn load_file_page(
    inner: &Rc<RefCell<Inner>>,
    flow: JobHandle,
    mut page: BrowserFileLoadPage,
    mode: SourceLoadMode,
    fence: LiveSessionEpoch,
    progress: &mut FileLoadProgress,
) -> FilePageOutcome {
    // Files the browser could not even read
    progress.failures.extend(
        std::mem::take(&mut page.failures)
            .into_iter()
            .map(|failure| ReloadSourceError {
                source_id: failure.source_id,
                name: failure.name,
                reason: ReloadFailureReason::BrowserRead {
                    detail: failure.detail,
                },
            }),
    );

    let page_count = u32::try_from(page.files.len()).unwrap_or(u32::MAX);
    let known_total = progress
        .processed
        .saturating_add(page_count)
        .saturating_add(u32::from(page.has_more));
    for (index, mut file) in page.files.into_iter().enumerate() {
        let remaining = page_count
            .saturating_sub(u32::try_from(index).unwrap_or(u32::MAX))
            .saturating_add(u32::from(page.has_more));
        if flow_must_stop(inner, flow) {
            return FilePageOutcome::Cancelled { remaining };
        }
        update_flow_progress(
            inner,
            flow,
            u64::from(progress.processed),
            u64::from(known_total),
            format!("Loading {}", file.name),
        );
        match load_browser_file(inner, &mut file, mode, fence).await {
            Ok(BrowserFileOutcome::Installed) => {
                progress.committed = progress.committed.saturating_add(1);
                progress.loaded.insert(file.source_id.clone());
                acknowledge_source(&file);
            }
            Ok(BrowserFileOutcome::Duplicate) => {
                progress.loaded.insert(file.source_id.clone());
                // A file rewritten with the same content is up to date.
                // One opened a second time is not loaded, so there is nothing to reload.
                if mode == SourceLoadMode::Replace {
                    acknowledge_source(&file);
                }
            }
            Err(CallError::Cancelled { .. }) => {
                return FilePageOutcome::Cancelled { remaining };
            }
            // Only a pyrocko rejection is a per-file verdict worth continuing past;
            // anything below the rpc layer is a broken flow.
            Err(CallError::Remote(remote)) => progress.failures.push(ReloadSourceError {
                source_id: file.source_id.clone(),
                name: file.name.clone(),
                reason: ReloadFailureReason::Remote(remote),
            }),
            // The abort still joins the failure list, so the diagnostic keeps the
            // per-file failures that accumulated before the flow broke.
            Err(error) => {
                progress.failures.push(ReloadSourceError {
                    source_id: file.source_id.clone(),
                    name: file.name.clone(),
                    reason: match &error {
                        CallError::Transport(transport) => ReloadFailureReason::Transport {
                            detail: transport.to_string(),
                        },
                        other => ReloadFailureReason::Protocol {
                            detail: other.to_string(),
                        },
                    },
                });
                return FilePageOutcome::Aborted(error);
            }
        }
        progress.processed = progress.processed.saturating_add(1);
    }
    if page.has_more {
        FilePageOutcome::More
    } else {
        FilePageOutcome::Complete
    }
}

/// Tells `bridge.js` to stop reading pages for this load.
fn cancel_browser_file_load(load_id: &str) {
    if !load_id.is_empty() {
        js_cancel_file_load(
            pb::BrowserFileLoadPageRequest {
                load_id: load_id.to_owned(),
            }
            .encode_to_vec(),
        );
    }
}

/// Ends a cancelled load: `Stopped` when some files landed, `Cancelled` otherwise.
fn stop_file_load(
    inner: &Rc<RefCell<Inner>>,
    progress: FileLoadProgress,
    skipped: u32,
    load_id: &str,
) -> Result<Outcome, BridgeError> {
    cancel_browser_file_load(load_id);
    inner
        .borrow_mut()
        .report_file_load(&progress.loaded, progress.failures);
    if progress.committed == 0 {
        Err(BridgeError::Call(CallError::Cancelled {
            method: "browser file load",
        }))
    } else {
        Ok(Outcome::Stopped {
            committed: progress.committed,
            skipped,
        })
    }
}

/// Loads every page of a picked or watched file set, as one ledger flow.
async fn run_file_load(
    inner: Rc<RefCell<Inner>>,
    flow: JobHandle,
    mut page: BrowserFileLoadPage,
    mode: SourceLoadMode,
    fence: LiveSessionEpoch,
) -> Result<Outcome, BridgeError> {
    let load_id = page.load_id.clone();
    if let Err(error) = ensure_flow_live(&inner, flow, "browser file load") {
        cancel_browser_file_load(&load_id);
        return Err(error);
    }
    if page.cancelled {
        return Ok(Outcome::Succeeded);
    }

    // Opening files is a new request, which the failures of an earlier one do not concern
    if mode == SourceLoadMode::Append {
        inner.borrow_mut().clear_file_load_diagnostic();
    }

    // Load page by page
    let mut progress = FileLoadProgress::default();
    loop {
        match load_file_page(&inner, flow, page, mode, fence, &mut progress).await {
            FilePageOutcome::More => {}
            FilePageOutcome::Complete => break,
            FilePageOutcome::Cancelled { remaining } => {
                return stop_file_load(&inner, progress, remaining, &load_id);
            }
            FilePageOutcome::Aborted(error) => {
                cancel_browser_file_load(&load_id);
                // The failure list already carries the abort plus everything
                // accumulated before it; the flow's terminal outcome carries
                // the systemic error itself.
                inner
                    .borrow_mut()
                    .report_file_load(&progress.loaded, progress.failures);
                return Err(BridgeError::Call(error));
            }
        }
        if flow_must_stop(&inner, flow) {
            return stop_file_load(&inner, progress, 1, &load_id);
        }
        let page_request = pb::BrowserFileLoadPageRequest {
            load_id: load_id.clone(),
        }
        .encode_to_vec();
        page = match decode_browser_file_page(
            js_read_file_load_page(page_request).await,
            "read_file_load_page",
            "reading the next file page",
        ) {
            Ok(next) => next,
            Err(error) => {
                cancel_browser_file_load(&load_id);
                return Err(error);
            }
        };
    }

    // Finish
    update_flow_progress(
        &inner,
        flow,
        u64::from(progress.processed),
        u64::from(progress.processed),
        "Finishing file load".to_owned(),
    );
    if flow_must_stop(&inner, flow) {
        // Cancellation arrived after the final commit; nothing was skipped,
        // but per-file failures accumulated on the way must still surface.
        inner
            .borrow_mut()
            .report_file_load(&progress.loaded, progress.failures);
        return Ok(Outcome::TooLate);
    }
    inner
        .borrow_mut()
        .finish_file_load(&progress.loaded, progress.failures, progress.committed)
}

impl Bridge {
    /// Open local waveform files via a browser picker and append them.
    pub fn open_files(&self) -> Submission {
        self.append_browser_files(
            Operation::OpenSelectedFiles,
            "selected files",
            js_open_files(),
            "open_files",
            "opening files",
        )
    }

    /// Append files dropped on the frontend, loaded as picked files are.
    ///
    /// A lone bundle replaces the pile, so once its header shows it is one, it
    /// supersedes the running job, as an example does, rather than waiting behind
    /// data it replaces.
    /// A drop needs no picker, so the header is read while the load still queues.
    pub fn open_dropped_files(&self, files: Vec<web_sys::File>) -> Submission {
        let lone_file = match files.as_slice() {
            [file] => Some(file.clone()),
            _ => None,
        };
        let submission = self.append_browser_files(
            Operation::OpenSelectedFiles,
            "dropped files",
            js_open_dropped_files(files),
            "open_dropped_files",
            "reading dropped files",
        );
        if let Submission::Accepted(handle) = submission
            && let Some(file) = lone_file
        {
            let inner = self.inner.clone();
            #[expect(
                clippy::disallowed_methods,
                reason = "the accepted load's handle owns this check, which acts only while it queues"
            )]
            spawn_local(async move {
                // A file that cannot be read fails in the load itself, with its reason.
                let is_bundle = js_is_loadable_bundle(file).await.unwrap_or(false);
                let is_queued = matches!(
                    inner.borrow().activity.get(handle).map(JobRecord::state),
                    Some(JobState::Queued)
                );
                if is_bundle && is_queued {
                    cancel_superseded_jobs(&inner, handle);
                }
            });
        }
        submission
    }

    /// Recursively load every waveform file under a picked directory
    /// (Chromium File System Access); appends them to the pile.
    pub fn open_directory(&self) -> Submission {
        self.append_browser_files(
            Operation::OpenDirectory,
            "selected directory",
            js_open_directory(),
            "open_directory",
            "opening a directory",
        )
    }

    /// Appends the files whose first page `first_page` resolves to, as one ledger flow.
    ///
    /// Asking counts as picking the pile's source even before `first_page` runs, since a
    /// picker only opens once the job lane reaches it, behind a boot example that must not
    /// replace these files.
    fn append_browser_files(
        &self,
        operation: Operation,
        detail: &str,
        first_page: impl Future<Output = Result<JsValue, JsValue>> + 'static,
        field: &'static str,
        action: &'static str,
    ) -> Submission {
        let fence = {
            let mut state = self.inner.borrow_mut();
            state.choose_source();
            state.live_session_fence()
        };
        let inner = self.inner.clone();
        submit_flow_with_outcome(
            self.inner.clone(),
            self.repaint.clone(),
            operation,
            Some(detail.to_owned()),
            Vec::new(),
            move |flow| async move {
                let page = decode_browser_file_page(first_page.await, field, action)?;
                run_file_load(inner, flow, page, SourceLoadMode::Append, fence).await
            },
        )
    }

    /// Re-read any opened files whose on-disk mtime changed and replace their
    /// traces (snuffler's "r").
    ///
    /// Successful sources are installed even when another source in the same
    /// batch fails.
    /// Those failures remain visible through the recoverable diagnostic slot.
    pub fn reload_files(&self) -> Submission {
        let fence = {
            let mut state = self.inner.borrow_mut();
            state.clear_file_load_diagnostic();
            state.live_session_fence()
        };
        let inner = self.inner.clone();
        submit_flow_with_outcome(
            self.inner.clone(),
            self.repaint.clone(),
            Operation::ReloadOpenFiles,
            Some("modified files".to_owned()),
            Vec::new(),
            move |flow| async move {
                let page = decode_browser_file_page(
                    js_reload_files().await,
                    "reload_files",
                    "reloading files",
                )?;
                run_file_load(inner, flow, page, SourceLoadMode::Replace, fence).await
            },
        )
    }

    /// Polls watched files without showing a loading status.
    ///
    /// Successful changes install immediately; source failures still surface
    /// because otherwise their earlier batch peers would change invisibly.
    pub fn poll_watched_files(&self) -> Submission {
        let fence = self.inner.borrow().live_session_fence();
        let inner = self.inner.clone();
        submit_flow_with_outcome(
            self.inner.clone(),
            self.repaint.clone(),
            Operation::PollWatchedFiles,
            None,
            Vec::new(),
            move |flow| async move {
                let page = decode_browser_file_page(
                    js_reload_files().await,
                    "poll_watched_files",
                    "watching files",
                )?;
                run_file_load(inner, flow, page, SourceLoadMode::Replace, fence).await
            },
        )
    }
}
