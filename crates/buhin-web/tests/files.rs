//! Static files, uploads and downloads.
#![cfg(test)]

mod support;

use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{JoinHandle, sleep};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Method, Request, StatusCode};
use axum::middleware::map_response;
use axum::response::Response;
use buhin_core::home::Home;
use buhin_core::model::AttachmentKind;
use buhin_core::ops::attachments::{
    AttachmentAdd, AttachmentAddInput, AttachmentExport, AttachmentExportInput,
};
use buhin_core::{Error, ErrorCode};
use buhin_web::page::{Failure, Notice, get, html, redirect};
use buhin_web::problem::{Answer as Shown, ControlPlace, FormPlace, answer};
use buhin_web::temp::TempFile;
use buhin_web::ui::form::Prefix;
use buhin_web::upload::upload;
use buhin_web::{App, Config, protect};
use http_body_util::channel::Channel;
use maud::html as markup;
use serde_json::json;
use support::forms::{Part, multipart};
use support::http::{Answer, Site, set};
use tokio::sync::oneshot;

#[test]
fn static_files_are_checked_on_each_use() {
    let site = Site::new();
    for (path, media_type, start) in [
        ("/static/buhin.css", "text/css; charset=utf-8", ":root"),
        (
            "/static/htmx.min.js",
            "text/javascript; charset=utf-8",
            "var htmx",
        ),
        ("/static/logo.svg", "image/svg+xml", "<svg "),
    ] {
        let file = site.get(path);
        assert_eq!(file.status, 200);
        assert_eq!(file.header("content-type"), media_type);
        assert_eq!(file.header("cache-control"), "no-cache");
        assert!(file.text().contains(start), "{path}");
        let tag = file.header("etag");
        let known = |tags: &str| {
            let mut request = site.request(Method::GET, path);
            set(&mut request, "if-none-match", tags);
            site.send(request)
        };
        for tags in [tag, &format!("\"other\", {tag}")] {
            let answer = known(tags);
            assert_eq!(answer.status, 304);
            assert_eq!(answer.body, b"");
            assert_eq!(answer.header("etag"), tag);
        }
        assert_eq!(known("\"other\"").status, 200);
    }
    let tags = ["/static/buhin.css", "/static/logo.svg"].map(|path| site.get(path));
    assert_ne!(tags[0].header("etag"), tags[1].header("etag"));
}

const CAP: u64 = 4 * 1024 * 1024;
const ACTION: &str = "/parts/0193f1c0-0000-7000-8000-000000000001/attachments";

/// What the page got: path, name, content and the field `notes`.
type Received = Arc<Mutex<Vec<(PathBuf, String, Vec<u8>, String)>>>;

/// A form with a file. A file with the content `fail` is refused.
fn upload_pages(received: &Received) -> Router<App> {
    const CONTROLS: &[ControlPlace<'_>] = &[ControlPlace {
        path: Some("path"),
        is_file: true,
        ..ControlPlace::new(Prefix::File, "file", "File")
    }];
    let received = Arc::clone(received);
    let submit =
        move |_: &_, values: &buhin_web::page::Values, upload: &buhin_web::upload::Upload| {
            let content = fs::read(upload.path()).unwrap();
            let refused = content == b"fail";
            received.lock().unwrap().push((
                upload.path().to_owned(),
                upload.filename().to_owned(),
                content,
                values.get("notes").to_owned(),
            ));
            if refused {
                return Err(Error::invalid_input("path", "refused").into());
            }
            Ok(redirect("/parts", Notice::Saved)?)
        };
    let page = get(|request| {
        let csrf = request.csrf();
        Ok(html(
            200.try_into().unwrap(),
            markup! { input type="hidden" name="csrf" value=(csrf); },
        ))
    });
    Router::new().route("/parts", page).route(
        ACTION,
        upload(CAP, submit, |request, values, failure| {
            let form = FormPlace {
                not_done: "the file was not added",
                controls: CONTROLS,
                ..FormPlace::default()
            };
            let Shown::Form(problem) = answer(request, failure, &form) else {
                panic!("the form again");
            };
            let page = markup! {
                (problem.alert)
                p { (values.get("notes")) }
                @if let Some(error) = problem.error("file") { em { (error) } }
            };
            Ok(html(problem.status, page))
        }),
    )
}

/// Where `text` starts in a form.
fn find(body: &[u8], text: &[u8]) -> usize {
    let mut windows = body.windows(text.len());
    windows.position(|window| window == text).unwrap()
}

struct Uploads {
    site: Site,
    received: Received,
    csrf: String,
}

impl Uploads {
    fn new() -> Self {
        let received = Received::default();
        let site = Site::with(upload_pages(&received));
        let csrf = site.get("/parts").hidden("csrf");
        Self {
            site,
            received,
            csrf,
        }
    }

    fn request(&self, body: Vec<u8>) -> Request<Body> {
        let mut request = self.site.request(Method::POST, ACTION);
        set(
            &mut request,
            "content-type",
            "multipart/form-data; boundary=xx",
        );
        *request.body_mut() = Body::from(body);
        request
    }

    #[track_caller]
    fn send(&self, parts: &[Part<'_>]) -> Answer {
        let answer = self.site.send(self.request(multipart(parts)));
        assert_eq!(temp_files(self.site.home()), [] as [PathBuf; 0]);
        answer
    }

    fn csrf(&self) -> Part<'_> {
        ("csrf", None, self.csrf.as_bytes())
    }

    fn received(&self) -> usize {
        self.received.lock().unwrap().len()
    }
}

fn temp_files(home: &Home) -> Vec<PathBuf> {
    let entries = fs::read_dir(home.tmp()).unwrap();
    entries.map(|entry| entry.unwrap().path()).collect()
}

#[test]
fn a_file_exists_while_its_page_works_on_it() {
    let uploads = Uploads::new();
    // More than the limit that axum has when nobody sets one.
    let content = vec![7; 3 * 1024 * 1024];
    let answer = uploads.send(&[
        uploads.csrf(),
        ("notes", None, b"a\r\nb"),
        ("file", Some("reel.png"), &content),
    ]);
    assert_eq!(answer.status, 303);
    let received = uploads.received.lock().unwrap();
    let (path, filename, found, notes) = &received[0];
    assert_eq!(path.parent().unwrap(), uploads.site.home().tmp());
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("upload-"), "{name}");
    assert_eq!(filename, "reel.png");
    assert!(*found == content);
    assert_eq!(notes, "a\nb");
}

#[test]
fn a_text_that_is_no_utf_8_is_kept_as_far_as_it_is() {
    let uploads = Uploads::new();
    let answer = uploads.send(&[
        uploads.csrf(),
        ("notes", None, b"a\xffb"),
        ("file", Some("x"), b"x"),
    ]);
    assert_eq!(answer.status, 303);
    assert_eq!(uploads.received.lock().unwrap()[0].3, "a\u{fffd}b");
}

#[test]
fn a_panic_after_an_upload_is_an_error_page() {
    let uploads = Uploads::new();
    let route = upload(CAP, |_, _, _| panic!("a bug"), |_, _, _| unreachable!());
    let site = Site::with(upload_pages(&uploads.received).route("/parts/x", route));
    let csrf = site.get("/parts").hidden("csrf");
    let parts = [("csrf", None, csrf.as_bytes()), ("file", Some("x"), b"x")];
    let answer = site.send(site.multipart_request("/parts/x", &parts));
    assert_eq!(answer.status, 500);
    assert_eq!(
        answer.texts(".alert-title"),
        ["Error: the request stopped because of a bug."]
    );
    assert_eq!(temp_files(site.home()), [] as [PathBuf; 0]);
}

/// The path of the store stays on this machine, also when an operation puts it in its message.
#[test]
fn a_file_error_of_an_operation_shows_no_path() {
    fn leaks(error: Error, path: &Path) -> Failure {
        assert_eq!(error.code(), ErrorCode::Io);
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(error.message().contains(name), "{}", error.message());
        error.into()
    }
    let add = upload(
        CAP,
        |request, _, upload| {
            fs::remove_file(upload.path()).unwrap();
            let input = AttachmentAddInput {
                part_id: request.id("id", "part")?,
                path: upload.path().to_str().unwrap().to_owned(),
                filename: Some("a.txt".to_owned()),
                kind: AttachmentKind::Other,
                media_type: None,
                notes: String::new(),
            };
            let result = request.run::<AttachmentAdd>(input);
            Err(leaks(result.unwrap_err(), upload.path()))
        },
        |_, _, failure| Err(failure.clone()),
    );
    let export = get(|request| {
        let missing = request
            .home()
            .root()
            .with_extension("nowhere")
            .join("a.txt");
        let input = AttachmentExportInput {
            attachment_id: request.id("attachment_id", "attachment")?,
            dest: missing.to_str().unwrap().to_owned(),
            overwrite: false,
        };
        let result = request.run::<AttachmentExport>(input);
        Err(leaks(result.unwrap_err(), missing.parent().unwrap()))
    });
    let site = Site::with(
        upload_pages(&Received::default())
            .route("/parts/{id}/add", add)
            .route("/files/{attachment_id}", export),
    );
    let buhin = buhin_core::Buhin::open(site.home()).unwrap();
    let call = |op, input| buhin.call(op, input, &Default::default()).unwrap();
    let part = json!({ "name": "a", "category": "other", "idempotency_key": "part" });
    let part = call("part_create", part)["part"]["id"].take();
    let source = site.home().tmp().join("a.txt");
    fs::write(&source, "a").unwrap();
    let file = json!({ "part_id": part, "path": source });
    let file = call("attachment_add", file)["attachment"]["id"].take();
    fs::remove_file(source).unwrap();

    let csrf = site.get("/parts").hidden("csrf");
    let parts = [("csrf", None, csrf.as_bytes()), ("file", Some("x"), b"x")];
    let action = format!("/parts/{}/add", part.as_str().unwrap());
    let added = site.send(site.multipart_request(&action, &parts));
    let exported = site.get(&format!("/files/{}", file.as_str().unwrap()));
    for answer in [added, exported] {
        assert_eq!(answer.status, 500);
        assert_eq!(
            answer.texts(".alert-title"),
            [
                "Error: a file could not be read or written. Check the disk of the computer that \
                 runs Buhin, then try again."
            ]
        );
        assert!(!answer.text().contains("tmp"), "{}", answer.text());
    }
    site.assert_consistent();
}

#[test]
fn a_file_is_removed_after_an_error() {
    let uploads = Uploads::new();
    let answer = uploads.send(&[
        uploads.csrf(),
        ("notes", None, b"kept"),
        ("file", Some("x"), b"fail"),
    ]);
    assert_eq!(answer.status, 422);
    assert_eq!(answer.texts("em"), ["refused."]);
    assert_eq!(answer.texts("p:not([class])"), ["kept"]);
    assert_eq!(uploads.received(), 1);
}

#[test]
fn a_file_over_the_limit_is_refused_and_leaves_nothing() {
    let uploads = Uploads::new();
    let limit = usize::try_from(CAP).unwrap();
    let fits = vec![0; limit];
    let answer = uploads.send(&[uploads.csrf(), ("file", Some("x"), &fits)]);
    assert_eq!(answer.status, 303);
    for size in [limit + 1, 2 * limit] {
        let content = vec![0; size];
        let answer = uploads.send(&[
            uploads.csrf(),
            ("notes", None, b"kept"),
            ("file", Some("x"), &content),
        ]);
        assert_eq!(answer.status, 413);
        assert_eq!(answer.texts("p:not([class])"), ["kept"]);
        let error = "the file is larger than 4 MiB. Choose a smaller file.";
        assert_eq!(answer.texts("em"), [error]);
        let title = answer.texts(".alert-title").concat();
        assert!(title.ends_with("Choose the file again."), "{title}");
    }
    assert_eq!(uploads.received(), 1);
}

#[test]
fn the_texts_of_an_upload_have_a_limit() {
    let uploads = Uploads::new();
    let half = vec![b'x'; 4 * 1024 * 1024];
    let long_name = "n".repeat(half.len());
    let empty_fields = vec![("a", None, &b""[..]); 1001];
    for parts in [
        &[("a", None, &half[..]), ("b", None, &half), ("c", None, b"")][..],
        &[
            ("a", None, &half),
            (&long_name, None, b""),
            ("c", None, b""),
        ],
        &empty_fields,
        &empty_fields
            .iter()
            .map(|_| ("a", Some(""), &b""[..]))
            .collect::<Vec<_>>(),
    ] {
        assert_eq!(uploads.send(parts).status, 413);
    }
    // The token and the file are two of the thousand.
    let mut parts = vec![uploads.csrf()];
    parts.extend(&empty_fields[..998]);
    parts.push(("file", Some("x"), b"x"));
    assert_eq!(uploads.send(&parts).status, 303);
    assert_eq!(uploads.received(), 1);
}

/// The limit of the whole body ends this one, after that of the file.
#[test]
fn a_file_without_an_end_is_refused_with_its_form() {
    let uploads = Uploads::new();
    let mut start = multipart(&[
        uploads.csrf(),
        ("notes", None, b"kept"),
        ("file", Some("x"), b""),
    ]);
    start.truncate(start.len() - "\r\n--xx--\r\n".len());
    let (mut sender, body) = Channel::<Bytes, io::Error>::new(1);
    let request = uploads.request(Vec::new()).map(|_| Body::new(body));
    let (answer, accepted) = uploads.site.runtime.block_on(async {
        let sending = tokio::spawn(async move {
            let mut accepted = 0;
            let mut piece = Bytes::from(start);
            while sender.send_data(piece).await.is_ok() {
                piece = Bytes::from(vec![b'x'; 1024 * 1024]);
                accepted += 1;
            }
            accepted
        });
        let answer = support::http::answer(uploads.site.router.clone(), request).await;
        (answer, sending.await.unwrap())
    });
    // In MiB: 4 for the file and 8 for the rest of the form, and what waits in the channel.
    assert!((12..=14).contains(&accepted), "{accepted}");
    assert_eq!(answer.status, 413);
    assert_eq!(answer.texts("p:not([class])"), ["kept"]);
    assert_eq!(temp_files(uploads.site.home()), [] as [PathBuf; 0]);
}

#[test]
fn an_upload_that_stalls_is_cut_off_and_leaves_nothing() {
    type End = fn(&[u8]) -> usize;
    let ends: [(&str, End); 5] = [
        ("nothing", |_| 0),
        ("a part header", |_| b"--xx\r\nContent-Disp".len()),
        ("a text field", |body| find(body, b"kept") + 2),
        ("half of the file", |body| body.len() / 2),
        ("all but four bytes", |body| body.len() - 4),
    ];
    for (what, end) in ends {
        let uploads = Uploads::new();
        let mut body = multipart(&[
            uploads.csrf(),
            ("notes", None, b"kept"),
            ("file", Some("x"), &[0; 200_000]),
        ]);
        body.truncate(end(&body));
        let request = uploads.request(Vec::new());
        let (answer, time) = uploads.site.send_and_stall(request, body);
        assert_eq!(answer.status, 408, "{what}");
        assert_eq!(time.as_secs(), 60, "{what}");
        assert_eq!(temp_files(uploads.site.home()), [] as [PathBuf; 0]);
        assert_eq!(uploads.received(), 0, "{what}");
    }
}

/// Each part header has a limit of its own, wherever the network cuts the form.
#[test]
fn a_part_header_in_two_pieces_may_follow_a_long_text() {
    let uploads = Uploads::new();
    let notes = [b'n'; 70_000];
    let mut start = multipart(&[
        uploads.csrf(),
        ("notes", None, &notes),
        ("file", Some("reel.png"), b"content"),
    ]);
    let rest = start.split_off(find(&start, b"filename="));
    // The second piece has no room before the server took the first one.
    let (mut sender, body) = Channel::<Bytes, io::Error>::new(1);
    let request = uploads.request(Vec::new()).map(|_| Body::new(body));
    let answer = uploads.site.runtime.block_on(async {
        tokio::spawn(async move {
            for piece in [start, rest] {
                // An error means that the server refused the form, which its answer says.
                let _ = sender.send_data(piece.into()).await;
            }
        });
        support::http::answer(uploads.site.router.clone(), request).await
    });
    assert_eq!(answer.status, 303);
    let received = uploads.received.lock().unwrap();
    let (_, filename, content, found) = &received[0];
    assert_eq!(
        (filename.as_str(), &content[..]),
        ("reel.png", &b"content"[..])
    );
    assert_eq!(found.as_bytes(), notes);
}

#[test]
fn a_hostile_file_name_is_only_a_name() {
    let uploads = Uploads::new();
    for (sent, safe) in [
        ("../../../evil.txt", "evil.txt"),
        ("C:\\\\Windows\\\\evil.txt", "evil.txt"),
        ("CON", "_CON"),
        ("a<b>:|?*.png", "a_b_____.png"),
        ("...", "file"),
        ("ñ.png", "ñ.png"),
    ] {
        let answer = uploads.send(&[uploads.csrf(), ("file", Some(sent), b"x")]);
        assert_eq!(answer.status, 303, "{sent}");
        let received = uploads.received.lock().unwrap();
        let (path, filename, ..) = received.last().unwrap();
        assert_eq!(filename, safe);
        assert_eq!(path.parent().unwrap(), uploads.site.home().tmp());
    }
}

#[test]
fn a_file_needs_the_token_before_it() {
    let uploads = Uploads::new();
    let file = ("file", Some("x"), &b"x"[..]);
    for parts in [
        &[file][..],
        &[("csrf", None, b"\xff"), file],
        &[file, uploads.csrf()],
        &[("csrf", None, b"wrong"), file],
        &[("csrf", None, b"wrong")],
    ] {
        let answer = uploads.send(parts);
        assert_eq!(answer.status, 403);
        let title = answer.texts(".alert-title").concat();
        assert!(title.ends_with("Submit it again. Choose the file again."));
    }
    assert_eq!(uploads.received(), 0);
}

#[test]
fn a_form_has_one_file() {
    let uploads = Uploads::new();
    for parts in [
        &[uploads.csrf()][..],
        &[uploads.csrf(), ("file", Some(""), b"")],
    ] {
        let answer = uploads.send(parts);
        assert_eq!(answer.status, 422);
        assert_eq!(answer.texts("em"), ["choose a file."]);
    }
    let file = ("file", Some("x"), &b"x"[..]);
    assert_eq!(uploads.send(&[uploads.csrf(), file, file]).status, 400);
    assert_eq!(uploads.received(), 0);
}

#[test]
fn a_body_that_is_no_form_is_refused() {
    let uploads = Uploads::new();
    let status = |media_type: &str, body: &[u8]| {
        let mut request = uploads.request(body.to_vec());
        set(&mut request, "content-type", media_type);
        uploads.site.send(request).status
    };
    let form = "multipart/form-data; boundary=xx";
    assert_eq!(status("application/x-www-form-urlencoded", b"a=b"), 415);
    assert_eq!(status("multipart/form-data", b"--xx--"), 415);
    assert_eq!(status(form, b"nothing"), 400);
    let whole = multipart(&[uploads.csrf(), ("file", Some("x"), b"x")]);
    assert_eq!(status(form, &whole[..whole.len() - 12]), 400);
    assert_eq!(temp_files(uploads.site.home()), [] as [PathBuf; 0]);
    assert_eq!(uploads.received(), 0);
}

/// Waits for something that another thread does.
#[track_caller]
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        sleep(Duration::from_millis(10));
    }
}

/// The upload pages behind a real socket.
struct Server {
    home: buhin_core::testkit::TestHome,
    received: Received,
    bound: SocketAddr,
    csrf: String,
    /// The status of each answer. A client that still sends when the connection is closed may lose
    /// the answer, so it is taken here.
    answers: mpsc::Receiver<StatusCode>,
    /// Dropping the sender ends the thread.
    running: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.running.take() {
            drop(stop);
            let ended = thread.join();
            assert!(ended.is_ok() || std::thread::panicking());
        }
    }
}

impl Server {
    fn new() -> Self {
        let home = buhin_core::testkit::TestHome::new();
        home.open();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let received = Received::default();
        let listen = tokio::net::TcpListener::bind("127.0.0.1:0");
        let listener = runtime.block_on(listen).unwrap();
        let bound = listener.local_addr().unwrap();
        let config = Config {
            home: home.home().clone(),
            bind: bound,
            public_origin: None,
            token: None,
        };
        let app = App::new(&config, bound).unwrap();
        let (answered, answers) = mpsc::channel();
        let router =
            protect(upload_pages(&received), app).layer(map_response(move |answer: Response| {
                answered.send(answer.status()).unwrap();
                std::future::ready(answer)
            }));
        let (stop, stopped) = oneshot::channel();
        let thread = std::thread::spawn(move || {
            runtime.block_on(async {
                tokio::spawn(axum::serve(listener, router).into_future());
                let _ = stopped.await;
            });
        });

        let mut page = TcpStream::connect(bound).unwrap();
        write!(
            page,
            "GET /parts HTTP/1.1\r\nHost: {bound}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut text = String::new();
        page.read_to_string(&mut text).unwrap();
        let csrf = text.split("value=\"").nth(1).unwrap();
        let csrf = csrf.split('"').next().unwrap().to_owned();
        let server = Self {
            home,
            received,
            bound,
            csrf,
            answers,
            running: Some((stop, thread)),
        };
        assert_eq!(server.status(), 200);
        server
    }

    /// The status of the next answer.
    fn status(&self) -> StatusCode {
        self.answers.recv_timeout(Duration::from_secs(60)).unwrap()
    }

    /// Sends the head of an upload with a body of this length.
    fn upload(&self, length: usize) -> TcpStream {
        let mut connection = TcpStream::connect(self.bound).unwrap();
        write!(
            connection,
            "POST {ACTION} HTTP/1.1\r\nHost: {}\r\nContent-Length: {length}\r\n\
             Content-Type: multipart/form-data; boundary=xx\r\n\r\n",
            self.bound
        )
        .unwrap();
        connection
    }
}

#[test]
fn an_upload_without_an_end_is_refused_early() {
    const MOST: usize = 8 * 1024 * 1024;
    let server = Server::new();
    let form = multipart(&[("csrf", None, server.csrf.as_bytes())]);
    let after_csrf = [&form[..form.len() - "--xx--\r\n".len()], b"--xx\r\nX: "].concat();
    for start in [&b""[..], b"--xx\r\nX-Endless: ", &after_csrf] {
        let mut connection = server.upload(1024 * 1024 * 1024);
        connection.write_all(start).unwrap();
        let mut accepted = 0;
        let piece = [b'x'; 64 * 1024];
        // Without a pause, until the server closes the connection.
        while accepted <= MOST {
            match connection.write(&piece) {
                Ok(size) => accepted += size,
                Err(_) => break,
            }
        }
        assert!(accepted <= MOST, "{}", start.escape_ascii());
        assert_eq!(server.status(), 413);
    }
    assert_eq!(server.received.lock().unwrap().len(), 0);
}

#[test]
fn an_upload_that_is_sent_without_a_pause_is_accepted() {
    let server = Server::new();
    let largest = vec![7; usize::try_from(CAP).unwrap()];
    let csrf = ("csrf", None, server.csrf.as_bytes());
    let file = ("file", Some("x"), &largest[..]);
    let notes = [b'n'; 10_000];
    for (parts, sent_notes) in [
        (&[csrf, file][..], ""),
        (
            &[
                csrf,
                ("title", None, b"Reel"),
                ("notes", None, &notes),
                file,
            ],
            std::str::from_utf8(&notes).unwrap(),
        ),
    ] {
        let body = multipart(parts);
        let mut connection = server.upload(body.len());
        connection.write_all(&body).unwrap();
        assert_eq!(server.status(), 303);
        let (_, _, content, found_notes) = server.received.lock().unwrap().pop().unwrap();
        assert!(content == largest);
        assert_eq!(found_notes, sent_notes);
    }
}

#[test]
fn a_connection_that_drops_leaves_no_file() {
    let server = Server::new();
    let body = multipart(&[
        ("csrf", None, server.csrf.as_bytes()),
        ("file", Some("x"), &[0; 200_000]),
    ]);
    let mut connection = server.upload(body.len());
    connection.write_all(&body[..body.len() / 2]).unwrap();
    let home = server.home.home();
    wait_until("the upload starts", || temp_files(home).len() == 1);
    drop(connection);
    wait_until("the file is removed", || temp_files(home).is_empty());
    assert!(server.received.lock().unwrap().is_empty());
}

/// A site that sends this content as a file.
fn download_site(content: Vec<u8>, filename: &'static str, media_type: &'static str) -> Site {
    Site::with(Router::new().route(
        "/sharing/export",
        get(move |request| {
            let temp = TempFile::new(request.home())?;
            fs::write(temp.path(), &content).unwrap();
            Ok(buhin_web::download::download_file(
                temp, filename, media_type,
            )?)
        }),
    ))
}

#[test]
fn a_download_is_the_file_and_never_a_page() {
    // Not a multiple of the size of a piece.
    let content: Vec<u8> = (0..300_001_u32).map(|n| (n % 251) as u8).collect();
    let site = download_site(content.clone(), "../Größe.svg", "image/svg+xml");
    let answer = site.get("/sharing/export");
    assert_eq!(answer.status, 200);
    assert!(answer.body == content);
    assert_eq!(answer.header("content-length"), "300001");
    assert_eq!(answer.header("content-type"), "application/octet-stream");
    assert_eq!(
        answer.header("content-disposition"),
        "attachment; filename=\"Gr__e.svg\"; filename*=UTF-8''Gr%C3%B6%C3%9Fe.svg"
    );
    assert_eq!(
        answer.header("content-security-policy"),
        "sandbox; default-src 'none'"
    );
    assert_eq!(answer.header("x-content-type-options"), "nosniff");
    assert_eq!(answer.header("referrer-policy"), "same-origin");
    // The file is closed and removed after the last piece was taken.
    wait_until("the file is removed", || {
        site.runtime.block_on(tokio::task::yield_now());
        temp_files(site.home()).is_empty()
    });
}

#[test]
fn only_pictures_keep_their_type() {
    for (media_type, sent) in [
        ("image/png", "image/png"),
        ("image/jpeg", "image/jpeg"),
        ("image/gif", "image/gif"),
        ("image/webp", "image/webp"),
        ("image/svg+xml", "application/octet-stream"),
        ("text/html", "application/octet-stream"),
        ("image/png; x=\r\ny", "application/octet-stream"),
        ("", "application/octet-stream"),
    ] {
        let answer = download_site(Vec::new(), "x", media_type).get("/sharing/export");
        assert_eq!(answer.header("content-type"), sent);
        assert_eq!(answer.body, b"");
    }
}

#[test]
fn a_download_that_nobody_reads_is_removed() {
    let site = download_site(vec![0; 1_000_000], "x", "");
    let request = site.request(Method::GET, "/sharing/export");
    let router = site.router.clone();
    let response = site
        .runtime
        .block_on(tower::ServiceExt::oneshot(router, request))
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(temp_files(site.home()).len(), 1);
    drop(response);
    wait_until("the file is removed", || {
        site.runtime.block_on(tokio::task::yield_now());
        temp_files(site.home()).is_empty()
    });
}

#[test]
fn a_file_that_is_missing_is_an_error() {
    let site = Site::with(Router::new().route(
        "/sharing/export",
        get(|request| {
            let temp = TempFile::new(request.home())?;
            Ok(buhin_web::download::download_file(temp, "x", "")?)
        }),
    ));
    assert_eq!(site.get("/sharing/export").status, 500);
}

#[test]
fn text_in_memory_can_be_downloaded() {
    let site = Site::with(Router::new().route(
        "/projects/{slug}/bom/export",
        get(|_| {
            Ok(buhin_web::download::download(
                "a,b\n", "bom.csv", "text/csv",
            )?)
        }),
    ));
    let answer = site.get("/projects/lamp/bom/export");
    assert_eq!(answer.body, b"a,b\n");
    assert_eq!(answer.header("content-type"), "application/octet-stream");
}
