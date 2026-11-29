//! Owned typed decoding. Shuffle each object's fields independently before timing.
use hyve::prelude::*;
use std::{fmt::Write, hint::black_box, time::Instant};

#[model]
#[derive(Debug, PartialEq, serde::Deserialize)]
struct Item {
    id: u64,
    title: String,
    tags: Vec<String>,
    done: bool,
    score: f64,
}
#[model]
#[derive(Debug, PartialEq, serde::Deserialize)]
struct Page {
    items: Vec<Item>,
    cursor: Option<String>,
}

fn fixture(mut state: u32) -> (String, Page) {
    let cursor_first = state % 2 == 0;
    let mut items = Vec::new();
    let mut json = String::from(if cursor_first {
        r#"{"cursor":"next","items":["#
    } else {
        r#"{"items":["#
    });
    for id in 0..100 {
        let item = Item {
            id,
            title: format!("project number {id} with a longer title"),
            tags: vec!["alpha".into(), format!("tag-{}", id % 7), "omega".into()],
            done: id % 3 == 0,
            score: id as f64 * 1.25,
        };
        let mut fields = [
            format!("\"id\":{id}"),
            format!("\"title\":{}", serde_json::to_string(&item.title).unwrap()),
            format!("\"tags\":{}", serde_json::to_string(&item.tags).unwrap()),
            format!("\"done\":{}", item.done),
            format!("\"score\":{}", item.score),
        ];
        for i in (1..fields.len()).rev() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            fields.swap(i, ((u64::from(state) * (i + 1) as u64) >> 32) as usize);
        }
        if id != 0 {
            json.push(',');
        }
        write!(json, "{{{}}}", fields.join(",")).unwrap();
        items.push(item);
    }
    json.push_str(if cursor_first {
        "]}"
    } else {
        r#"],"cursor":"next"}"#
    });
    (
        json,
        Page {
            items,
            cursor: Some("next".into()),
        },
    )
}

fn main() {
    let pages: Vec<_> = (0..8).map(|i| fixture(1234567 + i * 7919)).collect();
    let decoders: [fn(&str) -> Page; 3] = [
        |s| hyve::serde::from_json(s).unwrap(),
        |s| serde_json::from_str(s).unwrap(),
        |s| sonic_rs::from_str(s).unwrap(),
    ];
    let mut times: [Vec<f64>; 3] = Default::default();
    for decoder in decoders {
        for (input, expected) in &pages {
            assert_eq!(&decoder(input), expected);
        }
    }
    for round in 0..22 {
        for offset in 0..3 {
            let i = (round + offset) % 3;
            let start = Instant::now();
            for n in 0..1000 {
                let (input, _) = &pages[n % pages.len()];
                black_box(decoders[i](black_box(input)));
            }
            if round != 0 {
                times[i].push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
    let medians = times.map(|mut samples| {
        samples.sort_by(f64::total_cmp);
        samples[10]
    });
    for (name, median) in ["Hyve", "serde_json", "sonic-rs"].into_iter().zip(medians) {
        println!("{name}: {median:.3} us/page (21 samples)");
    }
    if std::env::args().any(|arg| arg == "--require-lead") {
        assert!(
            medians[0] < medians[1] && medians[0] < medians[2],
            "Hyve must decode this workload faster than both reference decoders"
        );
    }
}
