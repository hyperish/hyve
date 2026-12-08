//! Run `hyve test` to exercise the notes backend on an in-memory SQLite database.
#![cfg(feature = "server")]

use orbic::{Cache, Db, TestClient};
use notes::*;

async fn fixture_with_limit(limit: u32) -> (Db, TestClient) {
    let db = Db::in_memory().await;
    let client = TestClient::new(backend(db.clone(), Cache::in_memory(), limit));
    (db, client)
}

async fn fixture() -> (Db, TestClient) {
    fixture_with_limit(1000).await
}

#[hyve::test]
async fn creating_a_note_persists_its_id_and_title() {
    let (db, client) = fixture().await;
    let created = client
        .post("/v1/notes")
        .json(&NewNote { title: "first".into() })
        .send()
        .await;
    assert_eq!(created.status(), 200);
    let saved: Note = created.json();
    assert_eq!(saved.title, "first");
    assert!(!saved.id.to_string().is_empty());
    assert_eq!(db.query::<Note>().fetch_all().await.unwrap(), [saved]);
}

#[hyve::test]
async fn a_title_of_120_code_points_is_accepted() {
    let (_, client) = fixture().await;
    let title = "😀".repeat(120);
    let created = client
        .post("/v1/notes")
        .json(&NewNote { title: title.clone() })
        .send()
        .await;
    assert_eq!(created.status(), 200);
    assert_eq!(created.json::<Note>().title, title);
}

#[hyve::test]
async fn invalid_notes_are_rejected_without_writing_a_row() {
    let (db, client) = fixture().await;
    for title in [String::new(), "x".repeat(121), "😀".repeat(121)] {
        let response = client.post("/v1/notes").json(&NewNote { title }).send().await;
        assert_eq!(response.status(), 400);
        assert_eq!(response.error().code(), "invalid_request");
    }
    assert!(db.query::<Note>().fetch_all().await.unwrap().is_empty());
}

#[hyve::test]
async fn notes_are_created_and_listed_in_creation_order() {
    let (_, client) = fixture().await;
    let initial = client.get("/v1/notes").send().await;
    assert_eq!(initial.status(), 200);
    assert!(initial.json::<Vec<Note>>().is_empty());
    let mut expected = Vec::new();
    for title in ["first", "second", "third"] {
        let created = client
            .post("/v1/notes")
            .json(&NewNote { title: title.into() })
            .send()
            .await;
        assert_eq!(created.status(), 200);
        expected.push(created.json::<Note>());
    }
    let listed = client.get("/v1/notes").send().await;
    assert_eq!(listed.status(), 200);
    assert_eq!(listed.json::<Vec<Note>>(), expected);
}

#[hyve::test]
async fn creating_past_the_limit_is_refused_and_reads_are_not_limited() {
    let (db, client) = fixture_with_limit(2).await;
    for title in ["a", "b"] {
        let created = client
            .post("/v1/notes")
            .json(&NewNote { title: title.into() })
            .send()
            .await;
        assert_eq!(created.status(), 200);
    }
    let refused = client
        .post("/v1/notes")
        .json(&NewNote { title: "c".into() })
        .send()
        .await;
    assert_eq!(refused.status(), 429);
    assert_eq!(refused.error().code(), "rate_limited");
    assert_eq!(db.query::<Note>().fetch_all().await.unwrap().len(), 2);
    for _ in 0..5 {
        assert_eq!(client.get("/v1/notes").send().await.status(), 200);
    }
}

#[hyve::test]
async fn info_names_the_api() {
    let (_, client) = fixture().await;
    let response = client.get("/v1/info").send().await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Info>().message, "notes api v1");
}
