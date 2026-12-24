//! Forms with a file (ARCHITECTURE section 7, rule 7).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::MethodRouter;
use buhin_core::home::Home;
use buhin_core::{Error, normalize};
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use crate::app::{App, MAX_BODY};
use crate::page::{Failure, Incoming, PageRequest, Values, has_csrf, respond};
use crate::problem;
use crate::temp::TempFile;

/// How long a client may send nothing.
const STALL: Duration = Duration::from_secs(60);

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

impl From<MultipartError> for Stop {
    fn from(error: MultipartError) -> Self {
        Self::Refused(error.status())
    }
}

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
    axum::routing::post(
        move |State(app), params: Result<_, _>, request: Request| async move {
            let Some(incoming) = Incoming::new(app, &params, &request) else {
                return problem::no_page(StatusCode::NOT_FOUND);
            };
            let body = match Multipart::from_request(request, &()).await {
                Ok(body) => body,
                Err(_) => return problem::refused(StatusCode::UNSUPPORTED_MEDIA_TYPE),
            };
            let mut values = Values::default();
            let received = match receive(incoming.app(), body, max_bytes, &mut values).await {
                Ok(upload) => Ok(upload),
                Err(Stop::Failed(failure)) => Err(failure),
                Err(Stop::Refused(status)) => return problem::refused(status),
            };
            respond(incoming, None, move |request| {
                received
                    .and_then(|upload| submit(request, &values, &upload))
                    .or_else(|failure| again(request, &values, &failure))
            })
            .await
        },
    )
    // The limits below take the place of the one for other bodies.
    .layer(DefaultBodyLimit::disable())
}

/// Reads the whole form. What arrived before an error is in `values`.
async fn receive(
    app: &App,
    mut body: Multipart,
    max_bytes: u64,
    values: &mut Values,
) -> Result<Upload, Stop> {
    let mut upload = None;
    let mut text_left = MAX_BODY;
    while let Some(field) = in_time(body.next_field()).await?? {
        let name = field.name().unwrap_or_default().to_owned();
        match field.file_name() {
            None => {
                let text = read_text(field, &mut text_left).await?;
                values.push(name, &text);
            }
            // The browser sends this when no file was chosen.
            Some("") => {}
            Some(_) if upload.is_some() => return Err(Stop::Refused(StatusCode::BAD_REQUEST)),
            Some(_) if !has_csrf(values, app.csrf()) => return Err(Stop::Failed(Failure::Csrf)),
            Some(filename) => {
                let filename = normalize::safe_filename(filename);
                let temp = save(app.home(), field, max_bytes).await?;
                upload = Some(Upload { temp, filename });
            }
        }
    }
    if !has_csrf(values, app.csrf()) {
        return Err(Stop::Failed(Failure::Csrf));
    }
    upload.ok_or_else(|| {
        let missing = Error::invalid_input("path", "choose a file.");
        Stop::Failed(Failure::Invalid(vec![missing]))
    })
}

async fn in_time<T>(future: impl Future<Output = T>) -> Result<T, Stop> {
    let stalled = |_| Stop::Refused(StatusCode::REQUEST_TIMEOUT);
    timeout(STALL, future).await.map_err(stalled)
}

async fn read_text(mut field: Field<'_>, left: &mut usize) -> Result<String, Stop> {
    let mut text = Vec::new();
    while let Some(chunk) = in_time(field.chunk()).await?? {
        *left = left
            .checked_sub(chunk.len())
            .ok_or(Stop::Refused(StatusCode::PAYLOAD_TOO_LARGE))?;
        text.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// Writes a file as it arrives. Dropping the future, because the client went away, removes it.
async fn save(home: &Home, mut field: Field<'_>, max_bytes: u64) -> Result<TempFile, Stop> {
    let home = home.clone();
    let mut open = blocking(move || {
        let temp = TempFile::new(&home)?;
        let mut new = OpenOptions::new();
        let file = new.write(true).create_new(true).open(temp.path());
        Ok(OpenFile {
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
            discard(field, max_bytes).await?;
            return Err(Stop::Failed(Failure::TooLarge(max_bytes)));
        }
        open = blocking(move || {
            open.file.write_all(&chunk).map_err(cannot_write)?;
            Ok(open)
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

/// A browser shows the answer only after it has sent the form, so the rest is read for a while.
async fn discard(mut field: Field<'_>, mut left: u64) -> Result<(), Stop> {
    while let Some(chunk) = in_time(field.chunk()).await?? {
        left = match left.checked_sub(chunk.len() as u64) {
            Some(left) => left,
            None => break,
        };
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Stop> {
    spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(Error::internal("the upload stopped because of a bug")))
        .map_err(|error| Stop::Failed(error.into()))
}

fn cannot_write(error: std::io::Error) -> Error {
    Error::io(format!("cannot save the uploaded file: {error}"))
}
