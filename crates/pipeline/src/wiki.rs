//! MediaWiki API client with an on-disk cache and a polite rate limit.
//!
//! * One HTTP GET per batch of up to 50 titles
//!   (`action=query&prop=revisions&rvprop=content|timestamp&rvslots=main`).
//! * At most ~1 request per second (injectable [`Clock`] so tests don't sleep).
//! * Every page is cached as `cache/wiki/<sanitised title>.json` with its
//!   `retrieved_at`; a cache hit makes no request (unless `refresh`).
//! * Each page's main picture (`prop=pageimages`, a 64 px thumbnail) is cached
//!   as `cache/wiki/images/<sanitised title>.png`, also at ~1 request/second.
//! * Generic User-Agent, no personal information.

use crate::util::{page_url, percent_encode, rfc3339_utc, sanitize_title, write_file};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub const USER_AGENT: &str = "overlay-anything-pipeline/0.1 (+open-source data tool)";
pub const DEFAULT_API: &str = "https://stardewvalleywiki.com/mediawiki/api.php";
pub const DEFAULT_WIKI_BASE: &str = "https://stardewvalleywiki.com/";
/// MediaWiki's limit for `titles=` for normal clients.
pub const MAX_BATCH: usize = 50;

#[derive(Debug)]
pub enum WikiError {
    Http(String),
    Json(String),
    Io(String),
    Api(String),
}

impl std::fmt::Display for WikiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(m) => write!(f, "http: {m}"),
            Self::Json(m) => write!(f, "json: {m}"),
            Self::Io(m) => write!(f, "io: {m}"),
            Self::Api(m) => write!(f, "api: {m}"),
        }
    }
}
impl std::error::Error for WikiError {}

/// Minimal HTTP transport so tests can substitute a fake.
pub trait HttpGet {
    /// GET `url`, return the body of a 2xx response.
    fn get(&self, url: &str) -> Result<String, WikiError>;
    /// GET `url` as raw bytes (pictures).
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, WikiError> {
        self.get(url).map(String::into_bytes)
    }
}

/// Real transport: runs `curl` (built into Windows 10+, Linux and macOS).
/// The Stardew wiki's Cloudflare answers 403 to HTTP/1.1 clients, and curl
/// speaks HTTP/2.
#[derive(Default)]
pub struct CurlHttp;

impl CurlHttp {
    pub fn new() -> Self {
        CurlHttp
    }
}

impl HttpGet for CurlHttp {
    fn get(&self, url: &str) -> Result<String, WikiError> {
        String::from_utf8(self.get_bytes(url)?).map_err(|e| WikiError::Http(e.to_string()))
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, WikiError> {
        // URLs include picture links the wiki returned: only plain https.
        if !url.starts_with("https://") {
            return Err(WikiError::Http(format!("refusing non-https URL {url}")));
        }
        let out = std::process::Command::new("curl")
            .args(["--silent", "--show-error", "--fail", "--location"])
            .args(["--max-time", "60", "--max-filesize", "67108864"])
            .args(["--user-agent", USER_AGENT, "--", url])
            .output()
            .map_err(|e| WikiError::Http(format!("could not run curl: {e}")))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(WikiError::Http(format!("{} ({url})", err.trim())));
        }
        Ok(out.stdout)
    }
}

/// Time source; injectable so rate limiting is testable without sleeping.
pub trait Clock {
    /// Monotonic time since an arbitrary origin.
    fn monotonic(&self) -> Duration;
    fn sleep(&self, d: Duration);
    fn wall(&self) -> SystemTime;
}

pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        SystemClock {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn monotonic(&self) -> Duration {
        self.origin.elapsed()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d)
    }
    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Enforces a minimum interval between requests.
pub struct RateLimiter {
    pub min_interval: Duration,
    last: Option<Duration>,
}

impl RateLimiter {
    pub fn new(min_interval: Duration) -> Self {
        RateLimiter {
            min_interval,
            last: None,
        }
    }
    /// Block (via `clock.sleep`) until a request may be sent, then record it.
    pub fn wait(&mut self, clock: &dyn Clock) {
        if let Some(last) = self.last {
            let elapsed = clock.monotonic().saturating_sub(last);
            if elapsed < self.min_interval {
                clock.sleep(self.min_interval - elapsed);
            }
        }
        self.last = Some(clock.monotonic());
    }
}

/// One cached page (the JSON stored in `cache/wiki/<title>.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedPage {
    /// Title as requested (scope file spelling).
    pub title: String,
    /// Title after MediaWiki normalisation / redirects.
    pub resolved_title: String,
    /// Page URL used as `source_url` for extracted facts.
    pub source_url: String,
    /// When we fetched it (RFC 3339 UTC).
    pub retrieved_at: String,
    /// Timestamp of the revision we got.
    #[serde(default)]
    pub revision_timestamp: Option<String>,
    pub wikitext: String,
}

/// Result of a fetch run.
#[derive(Debug, Default)]
pub struct FetchReport {
    pub cache_hits: Vec<String>,
    pub fetched: Vec<String>,
    pub missing: Vec<String>,
    pub requests: usize,
}

pub struct WikiClient<'a> {
    pub http: &'a dyn HttpGet,
    pub clock: &'a dyn Clock,
    pub api_url: String,
    pub wiki_base: String,
    pub cache_dir: PathBuf,
    pub refresh: bool,
    pub limiter: RateLimiter,
}

impl<'a> WikiClient<'a> {
    pub fn new(http: &'a dyn HttpGet, clock: &'a dyn Clock, cache_dir: PathBuf) -> Self {
        WikiClient {
            http,
            clock,
            api_url: DEFAULT_API.into(),
            wiki_base: DEFAULT_WIKI_BASE.into(),
            cache_dir,
            refresh: false,
            limiter: RateLimiter::new(Duration::from_secs(1)),
        }
    }

    pub fn cache_path(&self, title: &str) -> PathBuf {
        cache_path(&self.cache_dir, title)
    }

    /// Fetch the main picture of every title that has one (cache first).
    /// Pages without a picture, or whose picture won't decode, are listed in
    /// `missing`; they are asked about again on the next run.
    pub fn fetch_images(&mut self, titles: &[String]) -> Result<FetchReport, WikiError> {
        let mut report = FetchReport::default();
        let mut todo: Vec<String> = Vec::new();
        for t in titles {
            if !self.refresh && image_cache_path(&self.cache_dir, t).is_file() {
                report.cache_hits.push(t.clone());
            } else if !todo.contains(t) {
                todo.push(t.clone());
            }
        }
        for batch in todo.chunks(MAX_BATCH) {
            self.limiter.wait(self.clock);
            let joined = batch
                .iter()
                .map(|t| t.replace('_', " "))
                .collect::<Vec<_>>()
                .join("|");
            let url = format!(
                "{}?action=query&prop=pageimages&piprop=thumbnail&pithumbsize={}&pilicense=any&pilimit=max&redirects=1&format=json&formatversion=2&titles={}",
                self.api_url,
                crate::util::THUMB_SIZE,
                percent_encode(&joined)
            );
            let body = self.http.get(&url)?;
            report.requests += 1;
            let v: Value =
                serde_json::from_str(&body).map_err(|e| WikiError::Json(e.to_string()))?;
            if let Some(err) = v.get("error") {
                return Err(WikiError::Api(err.to_string()));
            }
            let q = v.get("query").cloned().unwrap_or(Value::Null);
            let aliases = title_aliases(&q);
            let thumbs: HashMap<&str, &str> = q
                .get("pages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    Some((
                        p["title"].as_str()?,
                        p.pointer("/thumbnail/source")?.as_str()?,
                    ))
                })
                .collect();
            for t in batch {
                let Some(src) = thumbs.get(resolve_title(&aliases, t).as_str()) else {
                    report.missing.push(t.clone());
                    continue;
                };
                self.limiter.wait(self.clock);
                let bytes = self.http.get_bytes(src)?;
                report.requests += 1;
                match crate::util::thumbnail_png(&bytes) {
                    Ok(png) => {
                        let path = image_cache_path(&self.cache_dir, t);
                        if let Some(dir) = path.parent() {
                            std::fs::create_dir_all(dir)
                                .map_err(|e| WikiError::Io(e.to_string()))?;
                        }
                        std::fs::write(&path, png).map_err(|e| WikiError::Io(e.to_string()))?;
                        report.fetched.push(t.clone());
                    }
                    Err(_) => report.missing.push(t.clone()),
                }
            }
        }
        Ok(report)
    }

    /// Fetch every title (cache first), writing new pages to the cache.
    pub fn fetch_pages(&mut self, titles: &[String]) -> Result<FetchReport, WikiError> {
        let mut report = FetchReport::default();
        let mut todo: Vec<String> = Vec::new();
        for t in titles {
            if !self.refresh && read_cached(&self.cache_dir, t).is_some() {
                report.cache_hits.push(t.clone());
            } else if !todo.contains(t) {
                todo.push(t.clone());
            }
        }
        for batch in todo.chunks(MAX_BATCH) {
            let pages = self.query_batch(batch, &mut report.requests)?;
            for t in batch {
                match pages.get(t) {
                    Some(p) => {
                        let json = serde_json::to_string_pretty(p)
                            .map_err(|e| WikiError::Json(e.to_string()))?;
                        write_file(&self.cache_path(t), &json)
                            .map_err(|e| WikiError::Io(e.to_string()))?;
                        report.fetched.push(t.clone());
                    }
                    None => report.missing.push(t.clone()),
                }
            }
        }
        Ok(report)
    }

    fn build_url(&self, titles: &[String], cont: &[(String, String)]) -> String {
        let joined = titles
            .iter()
            .map(|t| t.replace('_', " "))
            .collect::<Vec<_>>()
            .join("|");
        let mut url = format!(
            "{}?action=query&prop=revisions&rvprop=content%7Ctimestamp&rvslots=main&redirects=1&format=json&formatversion=2&titles={}",
            self.api_url,
            percent_encode(&joined)
        );
        for (k, v) in cont {
            url.push_str(&format!("&{}={}", percent_encode(k), percent_encode(v)));
        }
        url
    }

    /// One logical query for a batch (follows `continue` if the API splits it).
    /// Returns pages keyed by the *requested* title.
    fn query_batch(
        &mut self,
        titles: &[String],
        requests: &mut usize,
    ) -> Result<HashMap<String, CachedPage>, WikiError> {
        let mut by_resolved: HashMap<String, (Option<String>, String)> = HashMap::new();
        let mut aliases: HashMap<String, String> = HashMap::new(); // from -> to
        let mut cont: Vec<(String, String)> = Vec::new();
        let mut retrieved_at: String;
        loop {
            self.limiter.wait(self.clock);
            let url = self.build_url(titles, &cont);
            let body = self.http.get(&url)?;
            *requests += 1;
            retrieved_at = rfc3339_utc(self.clock.wall());
            let v: Value =
                serde_json::from_str(&body).map_err(|e| WikiError::Json(e.to_string()))?;
            if let Some(err) = v.get("error") {
                return Err(WikiError::Api(err.to_string()));
            }
            let q = v.get("query").cloned().unwrap_or(Value::Null);
            aliases.extend(title_aliases(&q));
            for p in q
                .get("pages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if p.get("missing").is_some() || p.get("invalid").is_some() {
                    continue;
                }
                let Some(title) = p["title"].as_str() else {
                    continue;
                };
                let Some(rev) = p.get("revisions").and_then(|r| r.get(0)) else {
                    continue;
                };
                let content = rev
                    .pointer("/slots/main/content")
                    .or_else(|| rev.get("content"))
                    .and_then(Value::as_str);
                if let Some(c) = content {
                    let ts = rev["timestamp"].as_str().map(str::to_owned);
                    by_resolved.insert(title.to_string(), (ts, c.to_string()));
                }
            }
            match v.get("continue").and_then(Value::as_object) {
                Some(c) if !c.is_empty() => {
                    cont = c
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                v.as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| v.to_string()),
                            )
                        })
                        .collect();
                }
                _ => break,
            }
        }
        let mut out = HashMap::new();
        for t in titles {
            let resolved = resolve_title(&aliases, t);
            if let Some((ts, text)) = by_resolved.get(&resolved) {
                out.insert(
                    t.clone(),
                    CachedPage {
                        title: t.clone(),
                        resolved_title: resolved.clone(),
                        source_url: page_url(&self.wiki_base, &resolved),
                        retrieved_at: retrieved_at.clone(),
                        revision_timestamp: ts.clone(),
                        wikitext: text.clone(),
                    },
                );
            }
        }
        Ok(out)
    }
}

/// MediaWiki's `normalized` and `redirects` lists as from -> to.
fn title_aliases(query: &Value) -> HashMap<String, String> {
    let mut aliases = HashMap::new();
    for key in ["normalized", "redirects"] {
        for m in query
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(f), Some(t)) = (m["from"].as_str(), m["to"].as_str()) {
                aliases.insert(f.to_string(), t.to_string());
            }
        }
    }
    aliases
}

/// The title MediaWiki answered for a requested title.
fn resolve_title(aliases: &HashMap<String, String>, title: &str) -> String {
    let mut resolved = title.replace('_', " ");
    for _ in 0..4 {
        match aliases.get(&resolved) {
            Some(n) => resolved = n.clone(),
            None => break,
        }
    }
    resolved
}

/// Where a page's picture is cached.
pub fn image_cache_path(cache_dir: &Path, title: &str) -> PathBuf {
    cache_dir
        .join("images")
        .join(format!("{}.png", sanitize_title(title)))
}

pub fn cache_path(cache_dir: &Path, title: &str) -> PathBuf {
    cache_dir.join(format!("{}.json", sanitize_title(title)))
}

/// Read a cached page, if present and well-formed.
pub fn read_cached(cache_dir: &Path, title: &str) -> Option<CachedPage> {
    let text = std::fs::read_to_string(cache_path(cache_dir, title)).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_sleeps_only_when_needed() {
        struct C(std::cell::Cell<Duration>, std::cell::RefCell<Vec<Duration>>);
        impl Clock for C {
            fn monotonic(&self) -> Duration {
                self.0.get()
            }
            fn sleep(&self, d: Duration) {
                self.1.borrow_mut().push(d);
                self.0.set(self.0.get() + d);
            }
            fn wall(&self) -> SystemTime {
                SystemTime::UNIX_EPOCH
            }
        }
        let c = C(Default::default(), Default::default());
        let mut rl = RateLimiter::new(Duration::from_secs(1));
        rl.wait(&c);
        c.0.set(c.0.get() + Duration::from_millis(300));
        rl.wait(&c);
        c.0.set(c.0.get() + Duration::from_secs(5));
        rl.wait(&c);
        assert_eq!(*c.1.borrow(), vec![Duration::from_millis(700)]);
    }
}
