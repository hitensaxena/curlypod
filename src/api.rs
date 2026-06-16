use crate::models::{Episode, Podcast};
use anyhow::{anyhow, Result};
use reqwest::header::HeaderMap;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::time::{SystemTime, UNIX_EPOCH};

const BASE: &str = "https://api.podcastindex.org/api/1.0";

/// Podcast Index API client. Auth is a SHA1 of (key + secret + unixtime),
/// sent alongside the key and timestamp on every request.
pub struct Client {
    http: reqwest::Client,
    key: String,
    secret: String,
}

impl Client {
    pub fn new(key: String, secret: String) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            // Podcast Index rejects generic/library UA strings (and, oddly, ones
            // containing a URL). A short descriptive product UA is accepted.
            .user_agent("Curlypod/0.1 (terminal podcast player)")
            .build()
            .unwrap_or_default();
        Self { http, key, secret }
    }

    fn auth_headers(&self) -> HeaderMap {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
            .to_string();
        let mut hasher = Sha1::new();
        hasher.update(format!("{}{}{}", self.key, self.secret, now).as_bytes());
        let auth = hex::encode(hasher.finalize());

        let mut h = HeaderMap::new();
        h.insert("X-Auth-Key", self.key.parse().unwrap());
        h.insert("X-Auth-Date", now.parse().unwrap());
        h.insert("Authorization", auth.parse().unwrap());
        h
    }

    async fn get_json(&self, url: &str) -> Result<Value> {
        let resp = self.http.get(url).headers(self.auth_headers()).send().await?;
        let status = resp.status();
        let body = resp.text().await?;
        let v: Value = serde_json::from_str(&body).map_err(|_| {
            anyhow!(
                "non-JSON response ({}): {}",
                status.as_u16(),
                body.chars().take(160).collect::<String>()
            )
        })?;
        if !status.is_success() {
            let msg = v
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("request failed");
            return Err(anyhow!("Podcast Index {}: {}", status.as_u16(), msg));
        }
        Ok(v)
    }

    /// Free-text search across podcast titles, authors, and descriptions.
    pub async fn search(&self, term: &str) -> Result<Vec<Podcast>> {
        let url = format!(
            "{BASE}/search/byterm?q={}&max=50",
            urlencoding::encode(term)
        );
        Ok(parse_feeds(&self.get_json(&url).await?))
    }

    /// Trending feeds, optionally filtered to a Podcast Index category name.
    pub async fn trending(&self, category: &str) -> Result<Vec<Podcast>> {
        let cat = if category.is_empty() {
            String::new()
        } else {
            format!("&cat={}", urlencoding::encode(category))
        };
        let url = format!("{BASE}/podcasts/trending?max=50{cat}");
        Ok(parse_feeds(&self.get_json(&url).await?))
    }

    /// All recent episodes for a feed, newest first.
    pub async fn episodes(&self, feed_id: i64) -> Result<Vec<Episode>> {
        let url = format!("{BASE}/episodes/byfeedid?id={feed_id}&max=300");
        Ok(parse_items(&self.get_json(&url).await?))
    }

    /// Resolve a raw RSS feed URL to its Podcast Index entry (used by OPML import).
    pub async fn by_feed_url(&self, feed_url: &str) -> Result<Option<Podcast>> {
        let url = format!(
            "{BASE}/podcasts/byfeedurl?url={}",
            urlencoding::encode(feed_url)
        );
        let v = self.get_json(&url).await?;
        Ok(v.get("feed").filter(|f| f.is_object()).map(parse_one))
    }
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn i(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(|x| x.as_i64()).unwrap_or(0)
}

fn parse_one(f: &Value) -> Podcast {
    let image = {
        let a = s(f, "artwork");
        if a.is_empty() { s(f, "image") } else { a }
    };
    let categories = f
        .get("categories")
        .and_then(|c| c.as_object())
        .map(|m| {
            m.values()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();
    Podcast {
        id: i(f, "id"),
        title: s(f, "title"),
        author: s(f, "author"),
        description: s(f, "description"),
        image,
        feed_url: s(f, "url"),
        episode_count: i(f, "episodeCount"),
        categories,
    }
}

fn parse_feeds(v: &Value) -> Vec<Podcast> {
    v.get("feeds")
        .and_then(|f| f.as_array())
        .map(|arr| arr.iter().map(parse_one).collect())
        .unwrap_or_default()
}

fn parse_items(v: &Value) -> Vec<Episode> {
    let mut out = Vec::new();
    let Some(items) = v.get("items").and_then(|f| f.as_array()) else {
        return out;
    };
    for it in items {
        let image = {
            let a = s(it, "image");
            if a.is_empty() { s(it, "feedImage") } else { a }
        };
        out.push(Episode {
            id: i(it, "id"),
            title: s(it, "title"),
            description: strip_html(&s(it, "description")),
            date_published: i(it, "datePublished"),
            enclosure_url: s(it, "enclosureUrl"),
            duration: i(it, "duration"),
            image,
            feed_id: i(it, "feedId"),
            feed_title: s(it, "feedTitle"),
            guid: s(it, "guid"),
            chapters_url: s(it, "chaptersUrl"),
        });
    }
    out
}

/// Very small HTML stripper so descriptions read cleanly in the terminal.
fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
