//! (c) Wiki client: cache hit/miss, batching and rate limiting with a fake transport.

mod common;

use common::{fixture, temp_dir};
use oa_pipeline::wiki::{read_cached, Clock, HttpGet, WikiClient, WikiError, USER_AGENT};
use std::cell::{Cell, RefCell};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct FakeHttp<'a> {
    body: String,
    urls: RefCell<Vec<String>>,
    clock: &'a FakeClock,
}

impl HttpGet for FakeHttp<'_> {
    fn get(&self, url: &str) -> Result<String, WikiError> {
        // Record when (in fake time) each request happened.
        let t = self.clock.monotonic();
        self.urls
            .borrow_mut()
            .push(format!("{}ms {url}", t.as_millis()));
        Ok(self.body.clone())
    }
}

#[derive(Default)]
struct FakeClock {
    now: Cell<Duration>,
    sleeps: RefCell<Vec<Duration>>,
}

impl Clock for FakeClock {
    fn monotonic(&self) -> Duration {
        self.now.get()
    }
    fn sleep(&self, d: Duration) {
        self.sleeps.borrow_mut().push(d);
        self.now.set(self.now.get() + d);
    }
    fn wall(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_797_638_400) + self.now.get()
    }
}

fn titles(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn cache_miss_then_hit_then_refresh() {
    let dir = temp_dir("wiki-cache");
    let clock = FakeClock::default();
    let http = FakeHttp {
        body: fixture("wiki/api-batch.json"),
        urls: RefCell::new(Vec::new()),
        clock: &clock,
    };
    let mut client = WikiClient::new(&http, &clock, dir.clone());

    // Miss: one batched request for all three titles.
    let r = client
        .fetch_pages(&titles(&["Abby", "Pierre's_General_Store", "No Such Page"]))
        .unwrap();
    assert_eq!(r.requests, 1);
    assert_eq!(r.fetched, titles(&["Abby", "Pierre's_General_Store"]));
    assert_eq!(r.missing, titles(&["No Such Page"]));
    let url = http.urls.borrow()[0].clone();
    assert!(url.contains("action=query&prop=revisions&rvprop=content%7Ctimestamp&rvslots=main"));
    assert!(url.contains("format=json&formatversion=2"));
    assert!(
        url.contains("titles=Abby%7CPierre%27s%20General%20Store%7CNo%20Such%20Page"),
        "{url}"
    );

    // The redirect was followed and the cache record carries retrieved_at.
    let abby = read_cached(&dir, "Abby").unwrap();
    assert_eq!(abby.resolved_title, "Abigail");
    assert_eq!(abby.source_url, "https://stardewvalleywiki.com/Abigail");
    assert_eq!(abby.retrieved_at, "2026-12-19T00:00:00Z");
    assert_eq!(
        abby.revision_timestamp.as_deref(),
        Some("2026-11-01T10:00:00Z")
    );
    assert!(abby.wikitext.contains("Infobox villager"));
    assert!(dir.join("Pierre~27s_General_Store.json").is_file());

    // Hit: no request at all.
    let r = client
        .fetch_pages(&titles(&["Abby", "Pierre's_General_Store"]))
        .unwrap();
    assert_eq!(r.requests, 0);
    assert_eq!(r.cache_hits.len(), 2);
    assert_eq!(http.urls.borrow().len(), 1);

    // --refresh bypasses the cache.
    client.refresh = true;
    let r = client.fetch_pages(&titles(&["Abby"])).unwrap();
    assert_eq!(r.requests, 1);
    assert_eq!(http.urls.borrow().len(), 2);
}

#[test]
fn batches_of_50_and_one_request_per_second() {
    let dir = temp_dir("wiki-rate");
    let clock = FakeClock::default();
    let http = FakeHttp {
        body: r#"{"batchcomplete": true, "query": {"pages": []}}"#.into(),
        urls: RefCell::new(Vec::new()),
        clock: &clock,
    };
    let mut client = WikiClient::new(&http, &clock, dir);
    let many: Vec<String> = (0..120).map(|i| format!("Page {i}")).collect();
    let r = client.fetch_pages(&many).unwrap();
    assert_eq!(r.requests, 3);
    assert_eq!(r.missing.len(), 120);
    let urls = http.urls.borrow();
    let per_req: Vec<usize> = urls
        .iter()
        .map(|u| u.matches("%7CPage").count() + 1)
        .collect();
    assert_eq!(per_req, vec![50, 50, 20]);
    // The limiter slept 1 s before the 2nd and 3rd request; requests were 1 s apart.
    assert_eq!(
        *clock.sleeps.borrow(),
        vec![Duration::from_secs(1), Duration::from_secs(1)]
    );
    let times: Vec<&str> = urls.iter().map(|u| u.split(' ').next().unwrap()).collect();
    assert_eq!(times, vec!["0ms", "1000ms", "2000ms"]);
}

#[test]
fn continuation_is_followed() {
    struct Seq(RefCell<Vec<String>>, RefCell<Vec<String>>);
    impl HttpGet for Seq {
        fn get(&self, url: &str) -> Result<String, WikiError> {
            self.1.borrow_mut().push(url.to_string());
            Ok(self.0.borrow_mut().remove(0))
        }
    }
    let first = r#"{"continue": {"rvcontinue": "123|456", "continue": "||"},
        "query": {"pages": [{"title": "A", "revisions": [{"timestamp": "t", "slots": {"main": {"content": "a"}}}]}, {"title": "B"}]}}"#;
    let second = r#"{"batchcomplete": true,
        "query": {"pages": [{"title": "A"}, {"title": "B", "revisions": [{"timestamp": "t", "slots": {"main": {"content": "b"}}}]}]}}"#;
    let http = Seq(
        RefCell::new(vec![first.into(), second.into()]),
        RefCell::new(Vec::new()),
    );
    let clock = FakeClock::default();
    let dir = temp_dir("wiki-continue");
    let mut client = WikiClient::new(&http, &clock, dir.clone());
    let r = client.fetch_pages(&titles(&["A", "B"])).unwrap();
    assert_eq!(r.requests, 2);
    assert_eq!(r.fetched.len(), 2);
    assert!(http.1.borrow()[1].contains("rvcontinue=123%7C456"));
    assert_eq!(read_cached(&dir, "B").unwrap().wikitext, "b");
}

#[test]
fn api_error_is_reported() {
    let clock = FakeClock::default();
    let http = FakeHttp {
        body: r#"{"error": {"code": "ratelimited", "info": "slow down"}}"#.into(),
        urls: RefCell::new(Vec::new()),
        clock: &clock,
    };
    let mut client = WikiClient::new(&http, &clock, temp_dir("wiki-err"));
    assert!(matches!(
        client.fetch_pages(&titles(&["A"])),
        Err(WikiError::Api(_))
    ));
}

#[test]
fn user_agent_is_generic() {
    assert_eq!(
        USER_AGENT,
        "overlay-anything-pipeline/0.1 (+open-source data tool)"
    );
}

#[test]
fn page_pictures_are_fetched_shrunk_and_cached() {
    struct Pics(RefCell<Vec<String>>);
    impl HttpGet for Pics {
        fn get(&self, url: &str) -> Result<String, WikiError> {
            self.0.borrow_mut().push(url.to_string());
            Ok(
                r#"{"query":{"normalized":[{"from":"parsnip","to":"Parsnip"}],"pages":[
                {"title":"Parsnip","thumbnail":{"source":"https://img.test/Parsnip.png"}},
                {"title":"Abigail"}]}}"#
                    .into(),
            )
        }
        fn get_bytes(&self, url: &str) -> Result<Vec<u8>, WikiError> {
            self.0.borrow_mut().push(url.to_string());
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(96, 96)
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            Ok(out.into_inner())
        }
    }
    let dir = temp_dir("wiki-pics");
    let clock = FakeClock::default();
    let http = Pics(RefCell::new(Vec::new()));
    let mut client = WikiClient::new(&http, &clock, dir.clone());
    let r = client
        .fetch_images(&titles(&["parsnip", "Abigail"]))
        .unwrap();
    assert_eq!(r.fetched, titles(&["parsnip"]));
    assert_eq!(r.missing, titles(&["Abigail"]));
    assert!(http.0.borrow()[0].contains("prop=pageimages"));
    let png = std::fs::read(oa_pipeline::wiki::image_cache_path(&dir, "parsnip")).unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().width(), 64);
    // Second run: the cached picture needs no request; the page without one is asked again.
    http.0.borrow_mut().clear();
    let r = client
        .fetch_images(&titles(&["parsnip", "Abigail"]))
        .unwrap();
    assert_eq!(r.cache_hits, titles(&["parsnip"]));
    assert_eq!(http.0.borrow().len(), 1);
}
