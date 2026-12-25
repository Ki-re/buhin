//! Forms with a file (ARCHITECTURE section 7, rule 7).

use std::fs::{File, OpenOptions};
use std::future::poll_fn;
use std::io::Write;
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;

use axum::body::{Body, Bytes};
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::MethodRouter;
use buhin_core::home::Home;
use buhin_core::{Error, normalize};
use http_body_util::BodyExt;

use crate::app::{App, MAX_BODY, blocking, same_secret};
use crate::page::{Failure, Incoming, MAX_FIELDS, PageRequest, Values, in_time, respond};
use crate::problem;
use crate::temp::TempFile;

/// How much of a body may arrive while the next part is looked for. The parser keeps these bytes
/// until the headers of the part are complete, and has no limit of its own.
const MAX_PART_HEAD: usize = 64 * 1024;

/// A file that a form sent. It is removed on drop.
#[derive(Debug)]
pub struct Upload {
    temp: TempFile,
    filename: String,
}

impl Upload {
    /// Where the content is. The path is absolute when that of the store is.
    pub fn path(&self) -> &Path {
        self.temp.path()
    }

    /// The name that the client gave it, made safe.
    pub fn filename(&self) -> &str {
        &self.filename
    }
}

/// Why the rest of the body is not read.
enum Stop {
    /// No form of this server sends this.
    Refused(StatusCode),
    /// The form is shown again.
    Failed(Failure),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Failed(error.into())
    }
}

impl From<StatusCode> for Stop {
    fn from(status: StatusCode) -> Self {
        Self::Refused(status)
    }
}

impl From<MultipartError> for Stop {
    fn from(error: MultipartError) -> Self {
        Self::Refused(error.status())
    }
}

/// The names and the texts of a form as they arrived.
type Texts = Vec<(String, Vec<u8>)>;

/// The route of a form with a file of at most `max_bytes`. It works like
/// [`post`](crate::page::post), without an idempotency key. A form without a file is an error at
/// the input path `path`.
pub fn upload<S, A>(max_bytes: u64, submit: S, again: A) -> MethodRouter<App>
where
    S: Fn(&PageRequest, &Values, &Upload) -> Result<Response, Failure>
        + Clone
        + Send
        + Sync
        + 'static,
    A: Fn(&PageRequest, &Values, &Failure) -> Result<Response, Failure>
        + Clone
        + Send
        + Sync
        + 'static,
{
    // Room for the file and the other fields.
    let max_body = usize::try_from(max_bytes)
        .unwrap_or(usize::MAX)
        .saturating_add(MAX_BODY);
    axum::routing::post(
        move |State(app), params: Result<_, _>, request: Request| async move {
            let Some(incoming) = Incoming::new(app, &params, &request) else {
                return problem::no_page(StatusCode::NOT_FOUND);
            };
            let arrived = Arc::new(AtomicUsize::new(0));
            let request = count(request, Arc::clone(&arrived));
            let body = match Multipart::from_request(request, &()).await {
                Ok(body) => body,
                Err(_) => return problem::refused(StatusCode::UNSUPPORTED_MEDIA_TYPE),
            };
            let mut texts = Texts::new();
            let received =
                match receive(incoming.app(), body, &arrived, max_bytes, &mut texts).await {
                    Ok(upload) => Ok(upload),
                    Err(Stop::Failed(failure)) => Err(failure),
                    Err(Stop::Refused(status)) => return problem::refused(status),
                };
            respond(incoming, None, move |request| {
                // This takes long for a large form, and all requests share the thread of the
                // runtime.
                let texts = texts.into_iter();
                let values: Vec<_> = texts
                    .map(|(name, text)| (name, String::from_utf8_lossy(&text).into_owned()))
                    .collect();
                let values = Values::from(values);
                received
                    .and_then(|upload| submit(request, &values, &upload))
                    .or_else(|failure| again(request, &values, &failure))
            })
            .await
        },
    )
    .layer(DefaultBodyLimit::max(max_body))
}

/// Adds the size of each piece of the body to `arrived`.
fn count(request: Request, arrived: Arc<AtomicUsize>) -> Request {
    request.map(|body| {
        Body::new(body.map_frame(move |frame| {
            let size = frame.data_ref().map_or(0, Bytes::len);
            arrived.fetch_add(size, Ordering::Relaxed);
            frame
        }))
    })
}

/// The next part of the form, unless its headers do not end within [`MAX_PART_HEAD`].
async fn next_field<'a>(
    body: &'a mut Multipart,
    arrived: &AtomicUsize,
) -> Result<Option<Field<'a>>, Stop> {
    arrived.store(0, Ordering::Relaxed);
    let mut next = pin!(body.next_field());
    // Only while the headers are incomplete: a part that is found may have brought much of its
    // content with it.
    in_time(poll_fn(|context| match next.as_mut().poll(context) {
        Poll::Pending if arrived.load(Ordering::Relaxed) > MAX_PART_HEAD => {
            Poll::Ready(Err(Stop::Refused(StatusCode::PAYLOAD_TOO_LARGE)))
        }
        found => found.map_err(Stop::from),
    }))
    .await?
}

/// Reads the whole form. What arrived before an error is in `texts`.
async fn receive(
    app: &App,
    mut body: Multipart,
    arrived: &AtomicUsize,
    max_bytes: u64,
    texts: &mut Texts,
) -> Result<Upload, Stop> {
    let mut upload = None;
    let mut text_left = MAX_BODY;
    let mut fields = 0;
    while let Some(field) = next_field(&mut body, arrived).await? {
        fields += 1;
        if fields > MAX_FIELDS {
            return Err(Stop::Refused(StatusCode::PAYLOAD_TOO_LARGE));
        }
        let name = field.name().unwrap_or_default().to_owned();
        spend(&mut text_left, name.len())?;
        match field.file_name() {
            None => {
                let text = read_text(field, &mut text_left).await?;
                texts.push((name, text));
            }
            // The browser sends this when no file was chosen.
            Some("") => {}
            Some(_) if upload.is_some() => return Err(Stop::Refused(StatusCode::BAD_REQUEST)),
            Some(_) if !has_csrf(texts, app) => return Err(Stop::Failed(Failure::Csrf)),
            Some(filename) => {
                let filename = normalize::safe_filename(filename);
                let temp = save(app.home(), field, max_bytes).await?;
                upload = Some(Upload { temp, filename });
            }
        }
    }
    if !has_csrf(texts, app) {
        return Err(Stop::Failed(Failure::Csrf));
    }
    upload.ok_or_else(|| {
        let missing = Error::invalid_input("path", "choose a file.");
        Stop::Failed(Failure::Invalid(vec![missing]))
    })
}

/// Whether the form is one of this server.
fn has_csrf(texts: &Texts, app: &App) -> bool {
    let csrf = texts.iter().find(|(name, _)| name == "csrf");
    let csrf = csrf.and_then(|(_, text)| str::from_utf8(text).ok());
    same_secret(csrf.unwrap_or_default(), app.csrf())
}

/// Counts the names and texts of a form against their limit.
fn spend(left: &mut usize, bytes: usize) -> Result<(), Stop> {
    *left = left
        .checked_sub(bytes)
        .ok_or(Stop::Refused(StatusCode::PAYLOAD_TOO_LARGE))?;
    Ok(())
}

async fn read_text(mut field: Field<'_>, left: &mut usize) -> Result<Vec<u8>, Stop> {
    let mut text = Vec::new();
    while let Some(chunk) = in_time(field.chunk()).await?? {
        spend(left, chunk.len())?;
        text.extend_from_slice(&chunk);
    }
    Ok(text)
}

/// Writes a file as it arrives. Dropping the future, because the client went away, removes it.
async fn save(home: &Home, mut field: Field<'_>, max_bytes: u64) -> Result<TempFile, Stop> {
    let home = home.clone();
    let mut open = blocking(move || {
        let temp = TempFile::new(&home)?;
        let mut new = OpenOptions::new();
        let file = new.write(true).create_new(true).open(temp.path());
        Ok::<_, Error>(OpenFile {
            file: file.map_err(cannot_write)?,
            temp,
        })
    })
    .await?;
    let mut size = 0_u64;
    while let Some(chunk) = in_time(field.chunk()).await?? {
        size = size.saturating_add(chunk.len() as u64);
        if size > max_bytes {
            drop(open);
            discard(field).await?;
            return Err(Stop::Failed(Failure::TooLarge(max_bytes)));
        }
        open = blocking(move || {
            open.file.write_all(&chunk).map_err(cannot_write)?;
            Ok::<_, Error>(open)
        })
        .await?;
    }
    Ok(open.temp)
}

/// The file is closed before its path is removed, which Windows needs.
struct OpenFile {
    file: File,
    temp: TempFile,
}

/// A browser shows the answer only after it has sent the form, so the rest is read until the
/// limit of the body.
async fn discard(mut field: Field<'_>) -> Result<(), Stop> {
    while let Ok(Some(_)) = in_time(field.chunk()).await? {}
    Ok(())
}

fn cannot_write(error: std::io::Error) -> Error {
    Error::io(format!("cannot save the uploaded file: {error}"))
}
