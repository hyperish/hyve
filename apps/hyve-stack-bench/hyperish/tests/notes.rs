//! Run `hyve test` to exercise the notes backend on an in-memory SQLite database.
#![cfg(feature = "server")]

use notes::*;
use orbic::{Cache, Db, TestClient};

async fn fixture() -> (Db, TestClient) {
    let db = Db::in_memory().await;
    let client = TestClient::new(backend(db.clone(), Cache::in_memory()));
    (db, client)
}

#[hyve::test]
async fn creating_a_note_persists_its_id_and_title() {
    let (db, client) = fixture().await;
    let created = client
        .post("/v1/notes")
        .json(&NewNote {
            title: "first".into(),
        })
        .send()
        .await;
    assert!(created.status().is_success(), "{}", created.status());
    let saved: Note = created.json();
    assert_eq!(saved.title, "first");
    assert_eq!(db.query::<Note>().fetch_all().await.unwrap(), [saved]);
}

#[hyve::test]
async fn invalid_notes_are_rejected_without_writing_a_row() {
    let (db, client) = fixture().await;
    for body in [String::new(), "x".repeat(121)] {
        let response = client
            .post("/v1/notes")
            .json(&NewNote { title: body })
            .send()
            .await;
        assert_eq!(response.status(), 400);
        assert_eq!(response.error().code(), "invalid_request");
    }
    assert!(db.query::<Note>().fetch_all().await.unwrap().is_empty());
}

#[hyve::test]
async fn notes_are_created_and_listed() {
    let (_, client) = fixture().await;
    let initial = client.get("/v1/notes").send().await;
    assert_eq!(initial.status(), 200);
    assert!(initial.json::<Vec<Note>>().is_empty());
    let mut expected = Vec::new();
    for body in ["first", "second"] {
        let created = client
            .post("/v1/notes")
            .json(&NewNote { title: body.into() })
            .send()
            .await;
        assert!(created.status().is_success());
        expected.push(created.json::<Note>());
    }
    let listed = client.get("/v1/notes").send().await;
    assert_eq!(listed.status(), 200);
    let rows = listed.json::<Vec<Note>>();
    assert_eq!(rows.len(), expected.len());
    assert!(expected.iter().all(|saved| rows.contains(saved)));
}
