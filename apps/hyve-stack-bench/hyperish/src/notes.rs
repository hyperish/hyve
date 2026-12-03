//! Notes: the model and `#[server]` functions the UI and the backend share,
//! and the screen that uses them.

use hyve::prelude::*;
use orbic::prelude::*;
use serge::prelude::*;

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

#[server(GET "/notes")]
pub async fn list_notes(#[server_ctx] db: Ctx<Db>) -> HyveResult<Vec<Note>> {
    db.query::<Note>().fetch_all().await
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

/// The backend: the `#[server]` functions under `/v1`. Creating a note is
/// limited to `NOTES_CREATE_LIMIT` requests per minute per client (default
/// 30). The provided cache keeps the limit's counters and remembers
/// `Idempotency-Key` replies of `POST` calls.
#[cfg(feature = "server")]
pub fn backend(db: Db, cache: Cache) -> OrbicApp {
    let limit = std::env::var("NOTES_CREATE_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    OrbicApp::new()
        .provide(db)
        .provide(cache)
        .mount("/v1", component().handle(list_notes).handle(info))
        .mount(
            "/v1",
            component()
                .wrap(RateLimit::per_minute(limit))
                .handle(create_note),
        )
}

#[component]
pub fn Notes() -> Element {
    let notes = signal(Vec::<Note>::new());
    let draft = signal(String::new());
    let status = signal(String::from("Loading…"));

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
                    notes.update(|v| v.push(note));
                    draft.set(String::new());
                    status.set(String::new());
                }
                Err(e) => status.set(format!("The server refused: {}", e.message())),
            }
        })
    };

    ui! {
        Card { padding: 16px, gap: 10px,
            Text { font_size: 20px, font_weight: 700, "Notes" }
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
