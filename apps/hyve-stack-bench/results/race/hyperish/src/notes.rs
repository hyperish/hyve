//! Notes: the model and `#[server]` functions the UI and the backend share,
//! and the screen that uses them.

use hyve::prelude::*;
use orbic::prelude::*;
use serge::prelude::*;

/// The longest title, in Unicode code points.
pub const TITLE_MAX: usize = 120;

/// `POST /v1/notes` requests allowed per client address per minute, unless
/// `NOTES_CREATE_LIMIT` says otherwise.
pub const DEFAULT_CREATE_LIMIT: u32 = 30;

#[model]
#[table("notes")]
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    #[pk]
    pub id: Id<Note>,
    pub title: String,
}

#[model]
pub struct NewNote {
    #[validate(len = 1..=120)]
    pub title: String,
}

#[model]
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub message: String,
}

/// Every note, oldest first (ids are ULIDs, so they sort by creation).
#[server(GET "/notes")]
pub async fn list_notes(#[server_ctx] db: Ctx<Db>) -> HyveResult<Vec<Note>> {
    // `Select::order_by` takes an `Order` that orbic 0.1.2 does not export,
    // so the rows are sorted here.
    let mut notes = db.query::<Note>().fetch_all().await?;
    notes.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(notes)
}

#[server(POST "/notes")]
pub async fn create_note(#[server_ctx] db: Ctx<Db>, input: Valid<NewNote>) -> HyveResult<Note> {
    db.insert(Note {
        id: Id::new(),
        title: input.into_inner().title,
    })
    .await
}

#[server(GET "/info")]
pub async fn info() -> HyveResult<Info> {
    Ok(Info {
        message: "notes api v1".into(),
    })
}

/// `NOTES_CREATE_LIMIT` from the environment, or the default.
#[cfg(feature = "server")]
pub fn create_limit_from_env() -> u32 {
    std::env::var("NOTES_CREATE_LIMIT")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_CREATE_LIMIT)
}

/// The backend: the `#[server]` functions under `/v1`. Creating is limited
/// to `create_limit` requests per minute per client address; reads are not.
/// The provided cache keeps the limit's counters and remembers
/// `Idempotency-Key` replies of `POST` calls.
#[cfg(feature = "server")]
pub fn backend(db: Db, cache: Cache, create_limit: u32) -> OrbicApp {
    OrbicApp::new().provide(db).provide(cache).mount(
        "/v1",
        component().handle(list_notes).handle(info).mount(
            "/",
            component()
                .wrap(RateLimit::per_minute(create_limit))
                .handle(create_note),
        ),
    )
}

/// What the page says when the server refuses a create.
fn refusal(code: &str, message: &str) -> String {
    match code {
        "invalid_request" => {
            format!("The title must be 1 to {TITLE_MAX} characters long.")
        }
        "rate_limited" => format!("Too many notes at once: {message}"),
        _ => format!("The server refused: {message}"),
    }
}

#[component]
pub fn Notes() -> Element {
    let notes = signal(Vec::<Note>::new());
    let draft = signal(String::new());
    let status = signal(String::from("Loading…"));
    let error = signal(String::new());

    spawn(async move {
        match list_notes().await {
            Ok(v) => {
                status.set(String::new());
                notes.set(v);
            }
            Err(e) => status.set(format!("Could not load the notes: {}", e.message())),
        }
    });
    let save = move || {
        spawn(async move {
            match create_note(NewNote {
                title: draft.get_untracked(),
            })
            .await
            {
                Ok(note) => {
                    draft.set(String::new());
                    error.set(String::new());
                    notes.update(|v| v.push(note));
                }
                Err(e) => error.set(refusal(e.code(), e.message())),
            }
        })
    };

    ui! {
        Card { padding: 16px, gap: 10px,
            Text { font_size: 24px, font_weight: 700, "Notes" }
            Stack { layout: h_stack, gap: 8px,
                Input {
                    grow: 1.0,
                    value: draft(),
                    placeholder: "Title",
                    changed(t) => { draft.set(t); },
                    submitted => { save(); }
                }
                Button { text: "Add", clicked => { save(); } }
            }
            if !error().is_empty() {
                Text { "{error()}" }
            }
            if !status().is_empty() {
                Text { "{status()}" }
            }
            for note in notes() {
                key: note.id,
                Text { "{note.title}" }
            }
        }
    }
}
