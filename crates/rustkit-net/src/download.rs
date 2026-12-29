//! Files a page saves: `<a download>` and responses that are not shown (an attachment, an archive).
//!
//! Everything about a download but its bytes is chosen by a page or a server, so: the name goes through
//! [`crate::download_name`], a file that exists is never opened or replaced, the bytes go to a
//! `.hwdownload` file that takes the name only when all of them have arrived, and the finished file
//! carries macOS's quarantine mark, so Gatekeeper checks it before it is opened.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{HeaderMap, StatusCode};
use rustkit_http::BodySink;
use tokio::sync::{oneshot, Notify};
use tracing::{info, warn};
use url::Url;

use crate::document_type::DocumentType;
use crate::download_name::{self, NameHints};
use crate::{NetError, Request, RequestId, ResourceLoader, Response};

/// What the partial file's name ends with until the download is whole.
pub const PARTIAL_SUFFIX: &str = ".hwdownload";

/// How often a running download reports its progress.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A download, in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DownloadId(u64);

impl DownloadId {
    fn next() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        Self(COUNTER.fetch_add(1, Ordering::Relaxed))
    }

    pub fn raw(self) -> u64 {
        self.0
    }
}

/// Where a download's bytes come from.
#[derive(Debug, Clone)]
pub enum DownloadSource {
    /// Asked of the network.
    Fetch(Box<Request>),
    /// Already here: a `blob:` or `data:` URL's bytes, or a response's body.
    Bytes(Bytes),
    /// A navigation's response, open and waiting at its headers ([`fetch_document`]).
    Open(OpenResponse),
    /// There is nothing to save (a revoked `blob:` URL), and why.
    Nothing(&'static str),
}

/// A download to start.
#[derive(Debug, Clone)]
pub struct DownloadJob {
    pub url: Url,
    /// The link's `download` attribute.
    pub attribute: Option<String>,
    /// The attribute counts for this origin only: a redirect to another one is not asked here. The page
    /// follows it as it would the plain link ([`DownloadEvent::Elsewhere`]), so it is asked once (Chrome 148).
    pub only_from: Option<url::Origin>,
    /// The response's headers when its body is already here; a fetch uses its own.
    pub headers: HeaderMap,
    pub source: DownloadSource,
}

/// What became of a download. Its thread sends `Started` (unless it failed before it had a name),
/// some `Progress`, and then one of the last three.
#[derive(Debug, Clone, PartialEq)]
pub enum DownloadEvent {
    /// The name is taken and bytes are arriving. `path` is where the whole file will be.
    Started { id: DownloadId, url: Url, path: PathBuf },
    Progress { id: DownloadId, received: u64, total: Option<u64> },
    Completed { id: DownloadId, path: PathBuf },
    /// `name`: what it would have been called, for one that never started.
    Failed { id: DownloadId, url: Url, name: String, error: String },
    Cancelled { id: DownloadId },
    /// The link led to another origin: nothing was saved, and the page goes to `url`.
    Elsewhere { id: DownloadId, url: Url },
}

/// A response whose connection waits, on the thread that asked for it, to be told where its body goes.
/// Dropping every copy ends the request.
#[derive(Debug, Clone)]
pub struct OpenResponse(mpsc::Sender<Adoption>);

struct Adoption {
    id: DownloadId,
    job: DownloadJob,
    dir: PathBuf,
    stop: Arc<Notify>,
    on_event: OnDownloadEvent,
}

/// Whether a `Content-Type` is a media type the page can play.
pub type Plays = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// What a navigation was answered with.
#[derive(Debug)]
pub enum Fetched {
    Response(Box<Result<Response, NetError>>),
    /// A file to save, from the one request the navigation made.
    File(DownloadJob),
}

pub type OnDownloadEvent = Arc<dyn Fn(DownloadEvent) + Send + Sync>;

/// The running downloads' stop signals.
static RUNNING: LazyLock<Mutex<HashMap<DownloadId, Arc<Notify>>>> = LazyLock::new(Mutex::default);

fn running() -> std::sync::MutexGuard<'static, HashMap<DownloadId, Arc<Notify>>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Stop a running download and remove what it wrote. False when it is not running.
pub fn cancel(id: u64) -> bool {
    let stop = running().get(&DownloadId(id)).cloned();
    stop.inspect(|stop| stop.notify_one()).is_some()
}

/// The app is closing: stop every running download, which removes what each had written. Waits for that
/// at most a second; what is left then is removed at the next start ([`remove_partial`]).
pub fn stop_all() {
    for stop in running().values() {
        stop.notify_one();
    }
    let end = Instant::now() + Duration::from_secs(1);
    while !running().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Save `job` into `dir` on a thread of its own, so it outlives the page and the tab that asked.
/// `on_event` is called on that thread.
pub fn start(loader: Arc<ResourceLoader>, job: DownloadJob, dir: PathBuf, on_event: OnDownloadEvent) -> DownloadId {
    let id = DownloadId::next();
    let stop = Arc::new(Notify::new());
    running().insert(id, Arc::clone(&stop));
    let (url, report) = (job.url.clone(), Arc::clone(&on_event));
    if let DownloadSource::Open(open) = &job.source {
        let open = open.clone();
        let adoption = Adoption { id, job: DownloadJob { source: DownloadSource::Nothing("adopted"), ..job }, dir, stop, on_event };
        if open.0.send(adoption).is_err() {
            running().remove(&id);
            report(DownloadEvent::Failed { id, url, name: "download".into(), error: "the connection was lost".into() });
        }
        return id;
    }
    let spawned = std::thread::Builder::new().name("download".into()).spawn(move || {
        let outcome = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(NetError::from)
            .and_then(|runtime| runtime.block_on(run(id, &loader, &job, &dir, &stop, &on_event)));
        conclude(id, job, &on_event, outcome);
    });
    if let Err(e) = spawned {
        running().remove(&id);
        report(DownloadEvent::Failed { id, url, name: "download".into(), error: e.to_string() });
    }
    id
}

/// Download `id` is over: say how.
fn conclude(id: DownloadId, job: DownloadJob, on_event: &OnDownloadEvent, outcome: Result<Outcome, NetError>) {
    running().remove(&id);
    on_event(match outcome {
            Ok(Outcome::Elsewhere(url)) => DownloadEvent::Elsewhere { id, url },
            Ok(Outcome::Saved(path)) => {
                info!(id = id.raw(), url = %crate::origin_for_log(&job.url), "Download completed");
                DownloadEvent::Completed { id, path }
            }
            Err(NetError::Cancelled) => DownloadEvent::Cancelled { id },
            Err(e) => {
                warn!(id = id.raw(), url = %crate::origin_for_log(&job.url), error = %e, "Download failed");
                DownloadEvent::Failed { id, name: name_of(&job, &job.url, &job.headers), url: job.url, error: e.to_string() }
            }
    });
}

/// Shared process-wide Tokio runtime for document navigations and adopted file downloads,
/// eliminating per-navigation OS thread + Tokio runtime creation.
fn document_runtime() -> Option<&'static tokio::runtime::Handle> {
    static DOC_RT: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    DOC_RT
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("document-net")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
        .map(tokio::runtime::Runtime::handle)
}

/// Fetch a navigation's document. One request, whatever it is answered with: at the response's headers
/// it is a page, read whole and returned, or a file, whose open response waits for [`start`]. A URL that
/// works once, or an order that must not be sent twice, is asked for once.
///
/// `plays`: the media types the page can play. Such a response ends at its headers with an empty body: the
/// player asks for the ranges it needs, as Chrome's does, and a film is not read into memory first.
///
/// The request runs on the shared document runtime, so a file's connection outlives the page without
/// spawning an OS thread and Tokio runtime per navigation. Dropping this future ends it. A panic there
/// before the answer goes on here: the page that asked has failed, and is replaced as for a panic of its
/// own (PAGE-RECOVERY).
pub async fn fetch_document(loader: Arc<ResourceLoader>, request: Request, plays: Plays) -> Fetched {
    let failed = |e: std::io::Error| Fetched::Response(Box::new(Err(e.into())));
    let Some(runtime) = document_runtime() else {
        return failed(std::io::Error::other("document network runtime unavailable"));
    };
    let (answer, answered) = oneshot::channel();
    let mut left = Leaving { page: Arc::new(Notify::new()), answered: false };
    let page_left = Arc::clone(&left.page);
    let replayed = loader.replay_proxy_address_policy().is_some();
    let handle = runtime.spawn(async move {
        let gate = Arc::new(Gate { request: request.id, plays, hops: Mutex::default(), asked: request.url.clone(), replayed, answer: Mutex::new(Some(answer)), file: OnceLock::new(), adopted: Notify::new() });
        let stopped = async {
            gate.adopted.notified().await;
            match gate.file.get() {
                Some((_, stop)) => stop.notified().await,
                None => std::future::pending().await,
            }
        };
        let response = {
            tokio::select! {
                _ = page_left.notified() => None,
                _ = stopped => Some(Err(NetError::Cancelled)),
                response = loader.fetch_to_sink(request, Arc::clone(&gate) as Arc<dyn BodySink>) => Some(response),
            }
        };
        let Some(response) = response else { return };
        if let Some((sink, _)) = gate.file.get() {
            let outcome = response.and_then(|_| match sink.refusal() {
                Some(e) => Err(e),
                None => Ok(Outcome::Saved(sink.finish()?)),
            });
            sink.discard();
            return conclude(sink.id, sink.job.clone(), &sink.on_event, outcome);
        }
        let answer = gate.answer().take();
        if let Some(answer) = answer {
            let _ = answer.send(Fetched::Response(Box::new(response)));
        }
    });
    let fetched = match answered.await {
        Ok(fetched) => fetched,
        Err(_) => match handle.await {
            Err(err) if err.is_panic() => std::panic::resume_unwind(err.into_panic()),
            _ => failed(std::io::Error::other("the document's request ended")),
        },
    };
    // Answered: from here a file is stopped by its own signal.
    left.answered = true;
    fetched
}

/// Tells a document's thread that the page no longer waits for it.
struct Leaving {
    page: Arc<Notify>,
    answered: bool,
}

impl Drop for Leaving {
    fn drop(&mut self) {
        if !self.answered {
            self.page.notify_one();
        }
    }
}

/// Decides at a navigation's response headers whether it is a page or a file.
struct Gate {
    request: RequestId,
    plays: Plays,
    /// The redirects so far, for a response that is handed over at its headers.
    hops: Mutex<Vec<(Url, StatusCode, HeaderMap)>>,
    asked: Url,
    replayed: bool,
    answer: Mutex<Option<oneshot::Sender<Fetched>>>,
    file: OnceLock<(FileSink, Arc<Notify>)>,
    adopted: Notify,
}

impl Gate {
    fn answer(&self) -> std::sync::MutexGuard<'_, Option<oneshot::Sender<Fetched>>> {
        self.answer.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl BodySink for Gate {
    fn begin(&self, url: &Url, status: StatusCode, headers: &HeaderMap) -> bool {
        if status.is_redirection() {
            self.hops.lock().unwrap_or_else(|e| e.into_inner()).push((url.clone(), status, headers.clone()));
            return false;
        }
        if !status.is_success() || matches!(status, StatusCode::NO_CONTENT | StatusCode::RESET_CONTENT) {
            return false;
        }
        let shown = DocumentType::from_headers(headers, |t| (self.plays)(t));
        if shown == Some(DocumentType::Media) {
            let Some(answer) = self.answer().take() else { return false };
            let hops = std::mem::take(&mut *self.hops.lock().unwrap_or_else(|e| e.into_inner()));
            let (redirect_chain, redirect_headers) = hops.into_iter().map(|(url, status, headers)| ((url, status), headers)).unzip();
            let _ = answer.send(Fetched::Response(Box::new(Ok(Response {
                request_id: self.request,
                url: url.clone(),
                status,
                content_type: headers.get(http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()),
                content_length: None,
                headers: headers.clone(),
                from_cache: false,
                encoded_body_size: None,
                over_http2: false,
                redirect_chain,
                redirect_headers,
                body: crate::ResponseBody::Empty,
            }))));
            // Taken, with no file set: the first byte ends the request.
            return true;
        }
        // A type the headers do not tell is read whole, and decided by the page.
        if shown != Some(DocumentType::File) {
            return false;
        }
        let Some(answer) = self.answer().take() else { return false };
        let (adopt, adopted) = mpsc::channel();
        // Under replay the request went to the loopback proxy: the file is the asked URL's.
        let url = if self.replayed && self.asked.path() == url.path() { &self.asked } else { url };
        let job = DownloadJob {
            url: url.clone(),
            attribute: None,
            only_from: None,
            headers: headers.clone(),
            source: DownloadSource::Open(OpenResponse(adopt)),
        };
        // Taking the body with no file set makes the first write end the request.
        if answer.send(Fetched::File(job)).is_err() {
            return true;
        }
        // Block in place so Tokio's multi-threaded document runtime keeps serving other navigations
        // while this download waits to be adopted.
        let Ok(Adoption { id, job, dir, stop, on_event }) = tokio::task::block_in_place(|| adopted.recv()) else {
            return true;
        };
        let sink = FileSink { id, job, dir, on_event, file: Mutex::default() };
        sink.begin(url, status, headers);
        let _ = self.file.set((sink, stop));
        self.adopted.notify_one();
        true
    }

    fn write(&self, chunk: &[u8]) -> std::io::Result<()> {
        match self.file.get() {
            Some((sink, _)) => sink.write(chunk),
            None => Err(std::io::Error::other("nobody saves this file")),
        }
    }
}

fn name_of(job: &DownloadJob, url: &Url, headers: &HeaderMap) -> String {
    let header = |name| headers.get(name).map(http::HeaderValue::as_bytes);
    download_name::file_name(&NameHints {
        url,
        disposition: header(http::header::CONTENT_DISPOSITION),
        attribute: job.attribute.as_deref(),
        content_type: header(http::header::CONTENT_TYPE).and_then(|v| std::str::from_utf8(v).ok()),
    })
}

enum Outcome {
    Saved(PathBuf),
    Elsewhere(Url),
}

async fn run(
    id: DownloadId,
    loader: &ResourceLoader,
    job: &DownloadJob,
    dir: &Path,
    stop: &Notify,
    on_event: &OnDownloadEvent,
) -> Result<Outcome, NetError> {
    info!(id = id.raw(), url = %crate::origin_for_log(&job.url), "Download started");
    let mut job = job.clone();
    if loader.replay_proxy_address_policy().is_some() {
        // Every request goes to the replay proxy: its origin says nothing.
        job.only_from = None;
    }
    let sink = Arc::new(FileSink { id, job, dir: dir.to_path_buf(), on_event: Arc::clone(on_event), file: Mutex::default() });
    let job = &sink.job;
    match &job.source {
        DownloadSource::Open(_) => return Err(NetError::RequestFailed("a response is open in its own thread".into())),
        DownloadSource::Nothing(why) => return Err(NetError::RequestFailed((*why).to_string())),
        DownloadSource::Bytes(bytes) => {
            sink.open(&job.url, &job.headers, Some(bytes.len() as u64))?;
            sink.write(bytes)?;
        }
        DownloadSource::Fetch(request) => {
            let fetch = loader.fetch_to_sink((**request).clone(), Arc::clone(&sink) as Arc<dyn BodySink>);
            let response = tokio::select! {
                _ = stop.notified() => return Err(NetError::Cancelled),
                response = fetch => response,
            };
            if let Some(url) = sink.elsewhere() {
                return Ok(Outcome::Elsewhere(url));
            }
            let response = response?;
            if sink.leads_elsewhere(&response.url) {
                return Ok(Outcome::Elsewhere(response.url));
            }
            if !response.status.is_success() || response.status == StatusCode::NO_CONTENT {
                return Err(NetError::RequestFailed(format!("the server answered {}", response.status)));
            }
            // A body the sink was not offered (a content encoding) or refused.
            if let Some(error) = sink.refusal() {
                return Err(error);
            }
            if !sink.is_open() {
                let (url, headers) = (response.url.clone(), response.headers.clone());
                let body = response.bytes().await?;
                sink.open(&url, &headers, Some(body.len() as u64))?;
                sink.write(&body)?;
            }
        }
    }
    Ok(Outcome::Saved(sink.finish()?))
}

/// The file a download is written to.
struct FileSink {
    id: DownloadId,
    job: DownloadJob,
    dir: PathBuf,
    on_event: OnDownloadEvent,
    file: Mutex<Slot>,
}

#[derive(Default)]
enum Slot {
    #[default]
    Waiting,
    Open(Partial),
    /// The file could not be made.
    Refused(std::io::Error),
    /// The response is another origin's ([`DownloadJob::only_from`]).
    Elsewhere(Url),
    Done,
}

impl FileSink {
    fn slot(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_open(&self) -> bool {
        matches!(*self.slot(), Slot::Open(_))
    }

    fn leads_elsewhere(&self, url: &Url) -> bool {
        self.job.only_from.as_ref().is_some_and(|origin| *origin != url.origin())
    }

    fn elsewhere(&self) -> Option<Url> {
        match &*self.slot() {
            Slot::Elsewhere(url) => Some(url.clone()),
            _ => None,
        }
    }

    fn refusal(&self) -> Option<NetError> {
        let mut slot = self.slot();
        match std::mem::take(&mut *slot) {
            Slot::Refused(e) => Some(e.into()),
            other => {
                *slot = other;
                None
            }
        }
    }

    fn open(&self, url: &Url, headers: &HeaderMap, total: Option<u64>) -> std::io::Result<()> {
        let partial = Partial::create(&self.dir, &name_of(&self.job, url, headers), total)?;
        let path = partial.path.clone();
        *self.slot() = Slot::Open(partial);
        (self.on_event)(DownloadEvent::Started { id: self.id, url: self.job.url.clone(), path });
        Ok(())
    }

    /// Remove what was written, unless it was finished.
    fn discard(&self) {
        drop(std::mem::replace(&mut *self.slot(), Slot::Done));
    }

    fn finish(&self) -> std::io::Result<PathBuf> {
        match std::mem::replace(&mut *self.slot(), Slot::Done) {
            Slot::Open(partial) => partial.finish(),
            Slot::Refused(e) => Err(e),
            Slot::Waiting | Slot::Elsewhere(_) | Slot::Done => Err(std::io::Error::other("nothing was received")),
        }
    }
}

impl BodySink for FileSink {
    fn follows(&self, to: &Url) -> bool {
        let elsewhere = self.leads_elsewhere(to);
        if elsewhere {
            *self.slot() = Slot::Elsewhere(to.clone());
        }
        !elsewhere
    }

    fn begin(&self, url: &Url, status: StatusCode, headers: &HeaderMap) -> bool {
        if !status.is_success() || status == StatusCode::NO_CONTENT {
            return false;
        }
        if self.leads_elsewhere(url) {
            *self.slot() = Slot::Elsewhere(url.clone());
            return true;
        }
        let total = headers.get(http::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        // Under replay the request went to the loopback proxy: the name is the asked URL's.
        let url = if self.job.url.path() == url.path() { &self.job.url } else { url };
        if let Err(e) = self.open(url, headers, total) {
            *self.slot() = Slot::Refused(e);
        }
        true
    }

    fn write(&self, chunk: &[u8]) -> std::io::Result<()> {
        let progress = match &mut *self.slot() {
            Slot::Open(partial) => partial.write(chunk)?,
            Slot::Refused(e) => return Err(std::io::Error::new(e.kind(), e.to_string())),
            Slot::Waiting | Slot::Elsewhere(_) | Slot::Done => return Err(std::io::Error::other("no file is open")),
        };
        if let Some((received, total)) = progress {
            (self.on_event)(DownloadEvent::Progress { id: self.id, received, total });
        }
        Ok(())
    }
}

/// A file still arriving: its name, held by an empty file, and the bytes so far beside it. Dropped
/// unfinished, both go.
struct Partial {
    path: PathBuf,
    partial: PathBuf,
    file: File,
    received: u64,
    total: Option<u64>,
    reported: Instant,
    finished: bool,
}

impl Partial {
    fn create(dir: &Path, name: &str, total: Option<u64>) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = download_name::claim(dir, name)?;
        let mut partial = path.clone().into_os_string();
        partial.push(PARTIAL_SUFFIX);
        let partial = PathBuf::from(partial);
        // Never a file or a link that is there already: `create_new` follows none.
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        // Until it is whole, for this user only.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = match options.open(&partial) {
            Ok(file) => file,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        let made = Self { path, partial, file, received: 0, total, reported: Instant::now(), finished: false };
        // A file that cannot be marked is not saved.
        quarantine(&made.partial)?;
        Ok(made)
    }

    /// The new count and the total, when it is time to report them.
    fn write(&mut self, chunk: &[u8]) -> std::io::Result<Option<(u64, Option<u64>)>> {
        self.file.write_all(chunk)?;
        self.received += chunk.len() as u64;
        if self.reported.elapsed() < PROGRESS_EVERY {
            return Ok(None);
        }
        self.reported = Instant::now();
        Ok(Some((self.received, self.total)))
    }

    fn finish(mut self) -> std::io::Result<PathBuf> {
        self.file.flush()?;
        // The name is held by an empty file this download made. If something else is there now, it
        // stays, and this file takes the next name.
        let held = std::fs::symlink_metadata(&self.path);
        if !held.as_ref().is_ok_and(|m| m.is_file() && m.len() == 0) {
            let (Some(dir), Some(name)) = (self.path.parent(), self.path.file_name().and_then(|n| n.to_str())) else {
                return Err(std::io::Error::other("the download folder is gone"));
            };
            self.path = download_name::claim(dir, name)?;
        }
        // The permissions the held name was made with: this user's usual ones.
        self.file.set_permissions(std::fs::metadata(&self.path)?.permissions())?;
        std::fs::rename(&self.partial, &self.path)?;
        self.finished = true;
        Ok(self.path.clone())
    }
}

/// Remove what an interrupted download to `path` left: its partial file, and the empty file that held
/// its name. True when nothing was left because the file is whole: it ended as the app did.
pub fn remove_partial(path: &Path) -> bool {
    let mut partial = path.as_os_str().to_owned();
    partial.push(PARTIAL_SUFFIX);
    if std::fs::symlink_metadata(&partial).is_err() {
        return path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0);
    }
    if std::fs::remove_file(PathBuf::from(partial)).is_ok() && path.metadata().is_ok_and(|m| m.is_file() && m.len() == 0) {
        let _ = std::fs::remove_file(path);
    }
    false
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::fs::remove_file(&self.partial);
            if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == 0) {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

/// Mark a file as come from the web, as browsers on macOS do: Gatekeeper checks an app or a script
/// that carries the mark before it runs. The mark names HiWave and not the URL.
#[cfg(target_os = "macos")]
fn quarantine(path: &Path) -> std::io::Result<()> {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, position: u32, options: c_int) -> c_int;
    }
    let file = CString::new(path.as_os_str().as_bytes())?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let value = format!("0081;{now:08x};HiWave;");
    // SAFETY: both strings are NUL-terminated and live across the call; `value` is `value.len()` readable bytes.
    let failed = unsafe {
        setxattr(file.as_ptr(), c"com.apple.quarantine".as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) != 0
    };
    if failed {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn quarantine(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
