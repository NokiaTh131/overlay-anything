//! A small wikitext parser and deterministic extractors for Stardew wiki pages.
//!
//! The parser understands just enough MediaWiki syntax for infoboxes and lists:
//! nested `{{templates|positional|name=value}}`, `[[links|text]]`, headings,
//! and strips comments, `<ref>`s and simple HTML. It never fails: unbalanced
//! markup falls back to plain text.
//!
//! IMPORTANT: the extractors were written against fixtures modelled on the
//! wiki's template style from memory (stardewvalleywiki.com was not reachable
//! from the build environment). They must be re-verified against live wikitext
//! (see `docs/pipeline.md`).

use crate::stardew::{category_from_wiki, Birthday, ItemCategory, ItemExt, NpcExt};
use crate::util::slugify;
use oa_core::{Season, Weather, Weekday};
use serde_json::{json, Map, Value};

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Text(String),
    Template(Template),
    Link(Link),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    /// Name as written, trimmed (e.g. `Infobox villager`).
    pub name: String,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    /// `Some` for `name=value`, `None` for positional.
    pub name: Option<String>,
    pub value: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// Target page as written (may include a namespace or `#anchor`).
    pub target: String,
    /// Display text (last `|` part) if any.
    pub text: Option<Vec<Node>>,
}

impl Template {
    /// Normalised name: lower-case, `_` -> space, collapsed whitespace.
    pub fn key(&self) -> String {
        norm_name(&self.name)
    }
    pub fn named(&self, name: &str) -> Option<&[Node]> {
        let want = norm_name(name);
        self.params
            .iter()
            .find(|p| p.name.as_deref().map(norm_name).as_deref() == Some(want.as_str()))
            .map(|p| p.value.as_slice())
    }
    /// First of several aliases that is present and non-empty.
    pub fn named_any(&self, names: &[&str]) -> Option<&[Node]> {
        names
            .iter()
            .filter_map(|n| self.named(n))
            .find(|v| !plain_text(v).trim().is_empty())
    }
    pub fn positional(&self, i: usize) -> Option<&[Node]> {
        self.params
            .iter()
            .filter(|p| p.name.is_none())
            .nth(i)
            .map(|p| p.value.as_slice())
    }
}

impl Link {
    pub fn namespace(&self) -> Option<String> {
        let t = self.target.trim_start_matches(':');
        t.split_once(':')
            .map(|(ns, _)| ns.trim().to_ascii_lowercase())
    }
    /// Main-namespace article link (not File:, Category:, interwiki...).
    pub fn is_article(&self) -> bool {
        self.namespace().is_none()
            && !self.target.trim().is_empty()
            && !self.target.starts_with('#')
    }
    /// Target without `#anchor`, spaces normalised.
    pub fn page(&self) -> String {
        let t = self.target.split('#').next().unwrap_or("");
        t.trim().replace('_', " ")
    }
}

fn norm_name(s: &str) -> String {
    s.replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Parse wikitext into nodes.
pub fn parse(src: &str) -> Vec<Node> {
    let cleaned = preprocess(src);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut p = Parser { s: &chars, pos: 0 };
    p.nodes(Ctx::Top)
}

/// Strip comments, `<ref>`s, `<noinclude>`-style wrappers; `<br>` -> newline.
pub fn preprocess(src: &str) -> String {
    let mut s = remove_between(src, "<!--", "-->");
    s = remove_refs(&s);
    for tag in [
        "<noinclude>",
        "</noinclude>",
        "<includeonly>",
        "</includeonly>",
        "<onlyinclude>",
        "</onlyinclude>",
    ] {
        s = s.replace(tag, "");
    }
    replace_br(&param_defaults(&s))
}

/// Template parameters with a default (`{{{1|Infobox cooking}}}`) -> the default,
/// as the page renders when viewed directly.
fn param_defaults(s: &str) -> String {
    let mut s = s.to_string();
    // Innermost first: the last `{{{` before the first `}}}`.
    while let Some(end) = s.find("}}}") {
        let Some(start) = s[..end].rfind("{{{") else {
            break;
        };
        let inner = &s[start + 3..end];
        let default = inner.split_once('|').map_or("", |(_, d)| d).to_string();
        s.replace_range(start..end + 3, &default);
    }
    s
}

fn remove_between(s: &str, open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(open) {
        out.push_str(&rest[..i]);
        match rest[i..].find(close) {
            Some(j) => rest = &rest[i + j + close.len()..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn remove_refs(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(i) = lower.find("<ref") else { break };
        // Must be `<ref>` or `<ref ` / `<ref/`, not `<references`.
        let after = lower[i + 4..].chars().next();
        if !matches!(after, Some('>') | Some(' ') | Some('/')) {
            out.push_str(&rest[..i + 4]);
            rest = &rest[i + 4..];
            continue;
        }
        out.push_str(&rest[..i]);
        let Some(gt) = lower[i..].find('>') else {
            rest = "";
            break;
        };
        let tag_end = i + gt;
        if lower[..tag_end].ends_with('/') {
            rest = &rest[tag_end + 1..];
            continue;
        }
        match lower[tag_end..].find("</ref>") {
            Some(j) => rest = &rest[tag_end + j + 6..],
            None => rest = &rest[tag_end + 1..],
        }
    }
    out.push_str(rest);
    out
}

fn replace_br(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(i) = lower.find("<br") else { break };
        let Some(j) = lower[i..].find('>') else { break };
        let inner = &lower[i + 3..i + j];
        if inner.chars().all(|c| c == ' ' || c == '/') {
            out.push_str(&rest[..i]);
            out.push('\n');
        } else {
            out.push_str(&rest[..i + j + 1]);
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Ctx {
    Top,
    /// Inside a template: stop at `|` or `}}`.
    Template,
    /// Inside a link: stop at `|` or `]]`.
    Link,
}

struct Parser<'a> {
    s: &'a [char],
    pos: usize,
}

impl Parser<'_> {
    fn at(&self, lit: &str) -> bool {
        lit.chars()
            .enumerate()
            .all(|(k, c)| self.s.get(self.pos + k) == Some(&c))
    }

    fn nodes(&mut self, ctx: Ctx) -> Vec<Node> {
        let mut out: Vec<Node> = Vec::new();
        let mut text = String::new();
        while self.pos < self.s.len() {
            match ctx {
                Ctx::Template if self.at("|") || self.at("}}") => break,
                Ctx::Link if self.at("|") || self.at("]]") => break,
                _ => {}
            }
            if self.at("{{") && !self.at("{{{") {
                let save = self.pos;
                if let Some(t) = self.template() {
                    flush(&mut text, &mut out);
                    out.push(Node::Template(t));
                    continue;
                }
                self.pos = save;
                text.push_str("{{");
                self.pos += 2;
                continue;
            }
            if self.at("[[") {
                let save = self.pos;
                if let Some(l) = self.link() {
                    flush(&mut text, &mut out);
                    out.push(Node::Link(l));
                    continue;
                }
                self.pos = save;
                text.push_str("[[");
                self.pos += 2;
                continue;
            }
            text.push(self.s[self.pos]);
            self.pos += 1;
        }
        flush(&mut text, &mut out);
        out
    }

    fn template(&mut self) -> Option<Template> {
        self.pos += 2;
        let name_nodes = self.nodes(Ctx::Template);
        let name = plain_text(&name_nodes).trim().to_string();
        let mut params = Vec::new();
        loop {
            if self.pos >= self.s.len() {
                return None;
            }
            if self.at("}}") {
                self.pos += 2;
                return Some(Template { name, params });
            }
            // at '|'
            self.pos += 1;
            let mut value = self.nodes(Ctx::Template);
            let mut pname = None;
            if let Some(Node::Text(first)) = value.first() {
                if let Some(eq) = first.find('=') {
                    let n = first[..eq].trim().to_string();
                    let rest = first[eq + 1..].to_string();
                    pname = Some(n);
                    if rest.is_empty() {
                        value.remove(0);
                    } else {
                        value[0] = Node::Text(rest);
                    }
                }
            }
            if pname.is_some() {
                trim_nodes(&mut value);
            }
            params.push(Param { name: pname, value });
        }
    }

    fn link(&mut self) -> Option<Link> {
        self.pos += 2;
        let target_nodes = self.nodes(Ctx::Link);
        let target = plain_text(&target_nodes).trim().to_string();
        let mut text = None;
        loop {
            if self.pos >= self.s.len() {
                return None;
            }
            if self.at("]]") {
                self.pos += 2;
                return Some(Link { target, text });
            }
            self.pos += 1;
            let part = self.nodes(Ctx::Link);
            text = Some(part);
        }
    }
}

fn flush(text: &mut String, out: &mut Vec<Node>) {
    if !text.is_empty() {
        out.push(Node::Text(std::mem::take(text)));
    }
}

fn trim_nodes(v: &mut Vec<Node>) {
    if let Some(Node::Text(t)) = v.first_mut() {
        *t = t.trim_start().to_string();
    }
    if let Some(Node::Text(t)) = v.last_mut() {
        *t = t.trim_end().to_string();
    }
    v.retain(|n| !matches!(n, Node::Text(t) if t.is_empty()));
}

/// Templates that render as (one of) their positional arguments.
fn inline_template_text(t: &Template) -> Option<String> {
    let k = t.key();
    let first = || t.positional(0).map(plain_text);
    match k.as_str() {
        // Icon+link templates: {{name|Amethyst}}, {{Season|Spring}}, {{Price|35}}...
        "name" | "season" | "seasons" | "price" | "prices" | "money" | "gold" | "itemlink"
        | "item" | "villager" | "npc" | "link" | "nowrap" | "tooltip" => {
            // {{name|Amethyst|link text}} uses the second arg as text when given.
            if k == "name" {
                if let Some(v) = t
                    .positional(1)
                    .map(plain_text)
                    .filter(|s| !s.trim().is_empty())
                {
                    if !v.trim().chars().all(|c| c.is_ascii_digit()) {
                        return Some(v);
                    }
                }
            }
            // {{Season|Fall|13}} is a date: keep the day.
            if k == "season" {
                if let Some(day) = t.positional(1).map(plain_text) {
                    return first().map(|s| format!("{s} {day}"));
                }
            }
            first()
        }
        "!" => Some("|".into()),
        "=" => Some("=".into()),
        _ => None,
    }
}

/// Render nodes as plain text (links -> their text, inline templates -> their
/// argument, other templates dropped, bold/italic quotes removed, HTML tags removed).
pub fn plain_text(nodes: &[Node]) -> String {
    let mut out = String::new();
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Link(l) => {
                if l.is_article() || l.target.starts_with(':') {
                    match &l.text {
                        Some(t) => out.push_str(&plain_text(t)),
                        None => out.push_str(&l.page()),
                    }
                }
            }
            Node::Template(t) => {
                if let Some(s) = inline_template_text(t) {
                    out.push_str(&s);
                }
            }
        }
    }
    strip_html(&out.replace("'''", "").replace("''", ""))
}

fn strip_html(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == '<'
            && chars
                .get(i + 1)
                .is_some_and(|n| n.is_ascii_alphabetic() || *n == '/')
        {
            in_tag = true;
            continue;
        }
        if in_tag {
            if c == '>' {
                in_tag = false;
            }
            continue;
        }
        out.push(c);
    }
    out.replace("&nbsp;", " ").replace("&amp;", "&")
}

/// Depth-first walk over every template (including nested ones).
/// Names of the first distinct templates on a page, for parse-failure messages.
pub fn seen_templates(nodes: &[Node]) -> String {
    let mut names: Vec<String> = Vec::new();
    for t in templates(nodes) {
        let n = t.name.trim().to_string();
        if !n.is_empty() && !names.contains(&n) {
            names.push(n);
        }
        if names.len() >= 12 {
            break;
        }
    }
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

pub fn templates(nodes: &[Node]) -> Vec<&Template> {
    let mut out = Vec::new();
    walk_templates(nodes, &mut out);
    out
}

fn walk_templates<'a>(nodes: &'a [Node], out: &mut Vec<&'a Template>) {
    for n in nodes {
        match n {
            Node::Template(t) => {
                out.push(t);
                for p in &t.params {
                    walk_templates(&p.value, out);
                }
            }
            Node::Link(l) => {
                if let Some(t) = &l.text {
                    walk_templates(t, out);
                }
            }
            Node::Text(_) => {}
        }
    }
}

/// Every link in document order (including inside templates).
pub fn links(nodes: &[Node]) -> Vec<&Link> {
    let mut out = Vec::new();
    walk_links(nodes, &mut out);
    out
}

fn walk_links<'a>(nodes: &'a [Node], out: &mut Vec<&'a Link>) {
    for n in nodes {
        match n {
            Node::Link(l) => {
                out.push(l);
                if let Some(t) = &l.text {
                    walk_links(t, out);
                }
            }
            Node::Template(t) => {
                for p in &t.params {
                    walk_links(&p.value, out);
                }
            }
            Node::Text(_) => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

/// A heading section of a page: `level` 2 for `==X==`, body until the next
/// heading of the same or higher level (sub-sections included in `body`).
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub level: usize,
    pub title: String,
    pub body: String,
}

fn heading(line: &str) -> Option<(usize, String)> {
    let t = line.trim();
    if !t.starts_with("==") || !t.ends_with("==") || t.len() < 5 {
        return None;
    }
    let lead = t.chars().take_while(|&c| c == '=').count();
    let trail = t.chars().rev().take_while(|&c| c == '=').count();
    let level = lead.min(trail);
    if level < 2 || t.len() <= 2 * level {
        return None;
    }
    let inner = &t[level..t.len() - level];
    Some((level, plain_text(&parse(inner)).trim().to_string()))
}

/// All sections (any level), in document order.
pub fn sections(src: &str) -> Vec<Section> {
    let src = preprocess(src);
    let lines: Vec<&str> = src.lines().collect();
    let heads: Vec<(usize, usize, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| heading(l).map(|(lv, t)| (i, lv, t)))
        .collect();
    let mut out = Vec::new();
    for (k, (i, lv, title)) in heads.iter().enumerate() {
        let end = heads[k + 1..]
            .iter()
            .find(|(_, l2, _)| l2 <= lv)
            .map(|(j, _, _)| *j)
            .unwrap_or(lines.len());
        out.push(Section {
            level: *lv,
            title: title.clone(),
            body: lines[i + 1..end].join("\n"),
        });
    }
    out
}

/// Text before the first sub-heading of a section body.
fn own_text(body: &str) -> String {
    body.lines()
        .take_while(|l| heading(l).is_none())
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Extracted facts (candidates without provenance; the build adds provenance)
// ---------------------------------------------------------------------------

/// Output of the deterministic extractors for one page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extracted {
    pub entities: Vec<Value>,
    pub relations: Vec<Value>,
    pub schedules: Vec<Value>,
    /// Schedule prose that needs the LLM extractor (unstructured tables/paragraphs).
    pub schedule_prose: Option<String>,
    /// Human-readable notes for the review report.
    pub notes: Vec<String>,
}

fn find_infobox<'a>(nodes: &'a [Node], prefixes: &[&str]) -> Option<&'a Template> {
    templates(nodes).into_iter().find(|t| {
        let k = t.key();
        prefixes
            .iter()
            .any(|p| k == *p || k.starts_with(&format!("{p} ")))
    })
}

/// Parse a birthday like `Fall 13`, `13 Fall`, `{{Season|Fall}} 13`.
pub fn parse_birthday(text: &str) -> Option<Birthday> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    let season = words.iter().find_map(|w| Season::parse(w))?;
    let day = words
        .iter()
        .find_map(|w| w.parse::<u8>().ok().filter(|d| (1..=28).contains(d)))?;
    Some(Birthday { season, day })
}

/// Seasons mentioned in text, in calendar order, deduplicated. "All seasons" -> all four.
pub fn parse_seasons(text: &str) -> Vec<Season> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("all seasons") || lower.trim() == "all" || lower.contains("any season") {
        return Season::ALL.to_vec();
    }
    let mut found: Vec<Season> = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter_map(Season::parse)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// First integer in text (digits with optional `,` thousands separators).
pub fn first_int(text: &str) -> Option<i64> {
    let mut digits = String::new();
    let mut started = false;
    let mut neg = false;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_digit() {
            if !started && i > 0 && chars[i - 1] == '-' {
                neg = true;
            }
            started = true;
            digits.push(c);
        } else if started && c == ',' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) {
            continue;
        } else if started {
            break;
        }
    }
    let v: i64 = digits.parse().ok()?;
    Some(if neg { -v } else { v })
}

/// Lines of a list value: `<br>`-, newline- or comma-separated, plain text.
fn list_items(nodes: &[Node]) -> Vec<String> {
    // `{{NPC|Pierre|Father}}{{NPC|Caroline|Mother}}`: one item per template.
    let only_templates = nodes.iter().all(|n| match n {
        Node::Template(_) => true,
        Node::Text(t) => t.trim().is_empty(),
        Node::Link(_) => false,
    });
    if only_templates && nodes.iter().any(|n| matches!(n, Node::Template(_))) {
        return nodes
            .iter()
            .filter_map(|n| match n {
                Node::Template(t) => t.positional(0).map(|v| plain_text(v).trim().to_string()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect();
    }
    plain_text(nodes)
        .split(['\n', '•'])
        .flat_map(|l| l.split(", "))
        .map(|s| s.trim().trim_start_matches(['*', '#']).trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// `{{Infobox villager}}` -> npc entity candidate.
pub fn extract_villager(page_title: &str, wikitext: &str) -> Extracted {
    let nodes = parse(wikitext);
    let mut out = Extracted::default();
    let Some(ib) = find_infobox(
        &nodes,
        &["infobox villager", "infobox npc", "villager infobox"],
    ) else {
        out.notes.push(format!(
            "{page_title}: no villager infobox found (looked for {{{{Infobox villager}}}}; templates on page: {})",
            seen_templates(&nodes)
        ));
        return out;
    };
    let name = ib
        .named("name")
        .map(plain_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| page_title.replace('_', " "));
    let id = format!("npc:{}", slugify(&name));

    let birthday = ib
        .named("birthday")
        .and_then(|v| parse_birthday(&plain_text(v)));
    if ib.named("birthday").is_some() && birthday.is_none() {
        out.notes
            .push(format!("{page_title}: could not parse birthday"));
    }
    let marriageable = ib
        .named_any(&["marriage", "marriageable", "romance"])
        .map(|v| plain_text(v).trim().to_ascii_lowercase().starts_with("yes"))
        .unwrap_or(false);
    let address_nodes = ib.named_any(&["address", "home"]);
    let address = address_nodes
        .map(|v| plain_text(v).trim().to_string())
        .filter(|s| !s.is_empty());
    // A linked address that is a building page -> `home` location id.
    let home = address_nodes.and_then(|v| {
        links(v)
            .into_iter()
            .find(|l| l.is_article())
            .map(|l| format!("location:{}", slugify(&l.page())))
    });
    let family: Vec<String> = ib.named("family").map(list_items).unwrap_or_default();
    let lives = ib
        .named("lives")
        .map(plain_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let ext = NpcExt {
        birthday,
        marriageable,
        home: home.filter(|h| h != "location:"),
        address: address.or(lives.clone()),
        occupation: None,
        family: (!family.is_empty()).then_some(family),
    };
    let mut ent = Map::new();
    ent.insert("id".into(), json!(id));
    ent.insert("kind".into(), json!("npc"));
    ent.insert("name".into(), json!(name));
    if let Some(l) = lives {
        ent.insert("summary".into(), json!(format!("Lives in {l}.")));
    }
    ent.insert("ext".into(), crate::util::canon(&ext));
    out.entities.push(Value::Object(ent));
    out
}

/// Gift-taste headings -> predicate.
fn gift_predicate(title: &str) -> Option<&'static str> {
    let t = title.trim().to_ascii_lowercase();
    if t.contains("universal") {
        return None;
    }
    match t.as_str() {
        "love" | "loves" | "loved" => Some("gift_loves"),
        "like" | "likes" | "liked" => Some("gift_likes"),
        "neutral" => Some("gift_neutral"),
        "dislike" | "dislikes" | "disliked" => Some("gift_dislikes"),
        "hate" | "hates" | "hated" => Some("gift_hates"),
        _ => None,
    }
}

/// Item names listed in a gift section: icon/link templates (`{{name|X}}`) and
/// article links, excluding headings' universal-taste references.
fn gift_items(body: &str) -> Vec<String> {
    // Current pages list gifts in a table: an image cell, then the item's name cell.
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let mut table_names: Vec<String> = Vec::new();
    for pair in lines.windows(2) {
        if pair[0].starts_with("|[[File:")
            && pair[1].starts_with('|')
            && !pair[1].contains("colspan")
        {
            if let Some(l) = links(&parse(&pair[1][1..]))
                .into_iter()
                .find(|l| l.is_article())
            {
                let name = l.page();
                if !table_names.contains(&name) {
                    table_names.push(name);
                }
            }
        }
    }
    if !table_names.is_empty() {
        return table_names;
    }
    // The "All universal ... (except X)" row (a colspan cell) names no gifts.
    let body: String = body
        .lines()
        .filter(|l| !l.contains("colspan"))
        .collect::<Vec<_>>()
        .join("\n");
    let nodes = parse(&body);
    let mut names: Vec<String> = Vec::new();
    let mut push = |s: String| {
        let s = s.trim().to_string();
        if !s.is_empty() && !names.contains(&s) {
            names.push(s);
        }
    };
    for n in &nodes {
        collect_gift_names(n, &mut push);
    }
    names
}

fn collect_gift_names(n: &Node, push: &mut impl FnMut(String)) {
    match n {
        Node::Template(t) => {
            let k = t.key();
            if matches!(
                k.as_str(),
                "name" | "itemlink" | "item" | "gift" | "giftitem"
            ) {
                if let Some(v) = t.positional(0) {
                    push(plain_text(v));
                }
            } else if k == "quote" || k.starts_with("universal") || k.starts_with("gifts intro") {
                // Quotes and universal-taste boilerplate are not items.
            } else {
                for p in &t.params {
                    for c in &p.value {
                        collect_gift_names(c, push);
                    }
                }
            }
        }
        Node::Link(l) => {
            if l.is_article() {
                let page = l.page();
                if !page.to_ascii_lowercase().contains("universal")
                    && !page.eq_ignore_ascii_case("friendship")
                {
                    push(page);
                }
            }
        }
        Node::Text(_) => {}
    }
}

/// Gift sections (`Love`/`Like`/`Neutral`/`Dislike`/`Hate`) -> relation candidates.
pub fn extract_gifts(npc_id: &str, wikitext: &str) -> Extracted {
    let mut out = Extracted::default();
    for s in sections(wikitext) {
        let Some(pred) = gift_predicate(&s.title) else {
            continue;
        };
        for item in gift_items(&own_text(&s.body)) {
            out.relations.push(json!({
                "subject": npc_id,
                "predicate": pred,
                "object": format!("item:{}", slugify(&item)),
            }));
        }
    }
    out
}

/// Item infobox -> item entity candidate.
pub fn extract_item(page_title: &str, wikitext: &str) -> Extracted {
    let nodes = parse(wikitext);
    let mut out = Extracted::default();
    let Some(ib) = find_infobox(
        &nodes,
        &["infobox", "infobox item", "infobox crop", "infobox object"],
    ) else {
        out.notes.push(format!(
            "{page_title}: no item infobox found (looked for {{{{Infobox}}}}; templates on page: {})",
            seen_templates(&nodes)
        ));
        return out;
    };
    let name = ib
        .named("name")
        .map(plain_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| page_title.replace('_', " "));
    let growth = ib
        .named_any(&["growth", "growtime", "growth time", "grow"])
        .map(plain_text);
    let grow_days = growth
        .as_deref()
        .and_then(first_int)
        .filter(|d| *d >= 1)
        .map(|d| d as u32);
    let regrowth = ib.named_any(&["regrowth", "regrow"]).map(plain_text);
    let is_crop = grow_days.is_some() || ib.named_any(&["seed", "seeds"]).is_some();
    let mut category_raw = ib
        .named_any(&["category", "type"])
        .map(plain_text)
        .unwrap_or_default();
    if category_raw.trim().is_empty() {
        // Current infoboxes have no category; the kind of infobox or the lead
        // sentence says it ("Infobox cooking"; "The Parsnip is a vegetable crop").
        category_raw = if ib.key().contains("cooking") {
            "cooking".into()
        } else {
            lead_sentence(wikitext)
        };
    }
    let category = category_from_wiki(&category_raw, is_crop);
    let seasons = ib
        .named_any(&["season", "seasons"])
        .map(|v| parse_seasons(&plain_text(v)))
        .filter(|s| !s.is_empty());
    let sell_price = ib
        .named_any(&["sellprice", "sell price", "sell", "price"])
        .and_then(|v| {
            // Prefer a numeric first argument of a price template, else the first int in the text.
            templates(v)
                .into_iter()
                .find_map(|t| t.positional(0).and_then(|p| first_int(&plain_text(p))))
                .or_else(|| first_int(&plain_text(v)))
                .filter(|p| *p >= 0)
                .map(|p| p as u32)
        });
    let energy = ib
        .named_any(&["energy", "edibility"])
        .and_then(|v| first_int(&plain_text(v)))
        .map(|e| e as i32);
    let regrows = match (&regrowth, &growth) {
        (Some(r), _) if first_int(r).is_some() => Some(true),
        (_, Some(g)) if g.to_ascii_lowercase().contains("regrow") => Some(true),
        _ => None,
    };
    let ext = ItemExt {
        category,
        sell_price,
        seasons,
        grow_days,
        regrows,
        energy,
        universal_taste: None,
    };
    out.entities.push(json!({
        "id": format!("item:{}", slugify(&name)),
        "kind": "item",
        "name": name,
        "ext": crate::util::canon(&ext),
    }));
    if category == ItemCategory::Other {
        out.notes.push(format!(
            "{page_title}: no category found; used {}",
            category.as_str()
        ));
    }
    out
}

/// First sentence of the article text after the infobox, as plain text.
fn lead_sentence(wikitext: &str) -> String {
    let body: Vec<Node> = parse(wikitext)
        .into_iter()
        .skip_while(|n| !matches!(n, Node::Template(_)))
        .skip(1)
        .collect();
    let text = plain_text(&body);
    let text = text.trim_start();
    text.split(". ").next().unwrap_or("").to_string()
}

// ---------------------------------------------------------------------------
// Schedules
// ---------------------------------------------------------------------------

/// Parse `9:00 AM`, `6pm`, `12:30 PM`, `1:00 AM` (after midnight -> 2500).
pub fn parse_time(text: &str) -> Option<u16> {
    let t = text.trim().to_ascii_lowercase().replace('.', "");
    let (num, pm, am) = if let Some(n) = t.strip_suffix("pm") {
        (n.trim().to_string(), true, false)
    } else if let Some(n) = t.strip_suffix("am") {
        (n.trim().to_string(), false, true)
    } else {
        (t.clone(), false, false)
    };
    let (h, m) = match num.split_once(':') {
        Some((h, m)) => (h.trim().parse::<u16>().ok()?, m.trim().parse::<u16>().ok()?),
        None => (num.trim().parse::<u16>().ok()?, 0),
    };
    if h > 26 || m > 59 {
        return None;
    }
    let h24 = match (am, pm) {
        (true, _) if h == 12 => 24,   // 12:xx AM = midnight
        (true, _) if h < 6 => h + 24, // 1-5 AM are after midnight in Stardew's day
        (true, _) => h,
        (_, true) if h == 12 => 12,
        (_, true) => h + 12,
        _ => h,
    };
    let v = h24 * 100 + m;
    (v <= 2600).then_some(v)
}

/// Heading text -> (game-style key, priority, conditions JSON), per the tiers in
/// `docs/seed-format.md`. `None` if the heading names no recognisable rule.
pub fn schedule_key(heading_path: &[String]) -> Option<(String, u32, Value)> {
    let joined = heading_path.join(" ").to_ascii_lowercase();
    let words: Vec<&str> = joined
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let season = words.iter().find_map(|w| Season::parse(w));
    let weekday = words.iter().find_map(|w| weekday_word(w));
    let rain = words
        .iter()
        .any(|w| *w == "rain" || *w == "rainy" || *w == "raining");
    let mut cond = Map::new();
    if rain {
        cond.insert("weather".into(), json!([Weather::Rain.as_str()]));
        return Some(("rain".into(), 50, Value::Object(cond)));
    }
    match (season, weekday) {
        (Some(s), Some(d)) => {
            cond.insert("season".into(), json!([s.as_str()]));
            cond.insert("weekday".into(), json!([d.as_str()]));
            Some((
                format!("{}_{}", s.as_str(), cap(d.as_str())),
                70,
                Value::Object(cond),
            ))
        }
        (None, Some(d)) => {
            cond.insert("weekday".into(), json!([d.as_str()]));
            Some((cap(d.as_str()), 90, Value::Object(cond)))
        }
        (Some(s), None) => {
            cond.insert("season".into(), json!([s.as_str()]));
            Some((s.as_str().to_string(), 100, Value::Object(cond)))
        }
        (None, None)
            if words
                .iter()
                .any(|w| matches!(*w, "regular" | "default" | "normal")) =>
        {
            Some(("default".into(), 130, Value::Object(cond)))
        }
        _ => None,
    }
}

fn weekday_word(w: &str) -> Option<Weekday> {
    let w = w.to_ascii_lowercase();
    let pre = w.get(..3)?;
    let d = Weekday::ALL.into_iter().find(|d| d.as_str() == pre)?;
    let full = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    (w.len() == 3 || full.contains(&w.as_str()) || (w.len() > 6 && w.ends_with("days")))
        .then_some(d)
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// One wikitable row: (time text, description nodes).
fn table_rows(body: &str) -> Vec<(String, Vec<Node>)> {
    let mut rows = Vec::new();
    for line in body.lines() {
        let l = line.trim();
        if !l.starts_with('|') || l.starts_with("|-") || l.starts_with("|}") || l.starts_with("|+")
        {
            continue;
        }
        let cells: Vec<&str> = l[1..].split("||").collect();
        if cells.len() < 2 {
            continue;
        }
        rows.push((
            cells[0].trim().to_string(),
            parse(cells[1..].join(" ").trim()),
        ));
    }
    rows
}

/// The `Schedule` section of a villager page. Sub-sections whose wikitable rows
/// all have a parseable time and a linked location become rules (deterministic,
/// wiki_api). Everything else in the section is returned as prose for the LLM.
pub fn extract_schedules(npc_id: &str, page_title: &str, wikitext: &str) -> Extracted {
    let mut out = Extracted::default();
    let all = sections(wikitext);
    let Some(top_idx) = all
        .iter()
        .position(|s| s.title.eq_ignore_ascii_case("schedule"))
    else {
        return out;
    };
    let top_level = all[top_idx].level;
    let mut prose = Vec::new();
    let mut path: Vec<(usize, String)> = Vec::new();
    for s in all[top_idx + 1..]
        .iter()
        .take_while(|s| s.level > top_level)
    {
        while path.last().is_some_and(|(lv, _)| *lv >= s.level) {
            path.pop();
        }
        path.push((s.level, s.title.clone()));
        let text = own_text(&s.body);
        let rows = table_rows(&text);
        if rows.is_empty() {
            if !plain_text(&parse(&text)).trim().is_empty() {
                prose.push(format!("== {} ==\n{}", s.title, text.trim()));
            }
            continue;
        }
        let titles: Vec<String> = path.iter().map(|(_, t)| t.clone()).collect();
        let key = schedule_key(&titles);
        let mut entries = Vec::new();
        let mut structured = key.is_some();
        for (time, desc) in &rows {
            let t = parse_time(&plain_text(&parse(time)));
            let loc = links(desc)
                .into_iter()
                .find(|l| l.is_article())
                .map(|l| format!("location:{}", slugify(&l.page())));
            match (t, loc) {
                (Some(t), Some(loc)) => {
                    let note = plain_text(desc).trim().to_string();
                    let mut e = json!({ "time": t, "location": loc });
                    if !note.is_empty() {
                        e["note"] = json!(note);
                    }
                    entries.push(e);
                }
                _ => structured = false,
            }
        }
        match (structured, key) {
            (true, Some((key, priority, conditions))) => {
                entries.sort_by_key(|e| e["time"].as_u64());
                let mut rule = json!({
                    "id": format!("{npc_id}/{}", key.to_ascii_lowercase()),
                    "npc": npc_id,
                    "priority": priority,
                    "label": key,
                    "entries": entries,
                });
                if conditions.as_object().is_some_and(|m| !m.is_empty()) {
                    rule["conditions"] = conditions;
                }
                out.schedules.push(rule);
            }
            _ => prose.push(format!("== {} ==\n{}", titles.join(" / "), text.trim())),
        }
    }
    // Text directly under the Schedule heading (before sub-headings).
    let intro = own_text(&all[top_idx].body);
    let intro_plain = plain_text(&parse(&intro));
    if !table_rows(&intro).is_empty() || intro_plain.split_whitespace().count() > 12 {
        prose.insert(0, intro.trim().to_string());
    }
    if !prose.is_empty() {
        out.schedule_prose = Some(prose.join("\n\n"));
        out.notes.push(format!(
            "{page_title}: schedule has unstructured parts (needs LLM extraction)"
        ));
    }
    out
}

/// Run every villager extractor on one page.
pub fn extract_villager_page(page_title: &str, wikitext: &str) -> Extracted {
    let mut out = extract_villager(page_title, wikitext);
    let npc_id = out
        .entities
        .first()
        .and_then(|e| e["id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("npc:{}", slugify(page_title)));
    let gifts = extract_gifts(&npc_id, wikitext);
    let sched = extract_schedules(&npc_id, page_title, wikitext);
    out.relations.extend(gifts.relations);
    out.notes.extend(gifts.notes);
    out.schedules.extend(sched.schedules);
    out.schedule_prose = sched.schedule_prose;
    out.notes.extend(sched.notes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_templates_and_params() {
        let n = parse("a {{Outer|x|key = {{Inner|1|2}} tail|[[Page|Text]]}} b");
        assert_eq!(n.len(), 3);
        let Node::Template(t) = &n[1] else { panic!() };
        assert_eq!(t.name, "Outer");
        assert_eq!(plain_text(t.positional(0).unwrap()), "x");
        let v = t.named("key").unwrap();
        assert!(matches!(&v[0], Node::Template(i) if i.name == "Inner" && i.params.len() == 2));
        assert_eq!(plain_text(t.positional(1).unwrap()), "Text");
        assert_eq!(templates(&n).len(), 2);
    }

    #[test]
    fn unbalanced_is_text() {
        let n = parse("{{broken|x and [[no close");
        assert_eq!(plain_text(&n), "{{broken|x and [[no close");
    }

    #[test]
    fn links_and_namespaces() {
        let n = parse("[[File:A.png|24px|link=B]] [[Pierre's General Store]] [[Category:X]]");
        let ls = links(&n);
        assert_eq!(ls.len(), 3);
        assert!(!ls[0].is_article());
        assert!(ls[1].is_article());
        assert_eq!(plain_text(&n).trim(), "Pierre's General Store");
    }

    #[test]
    fn strips_comments_refs_br() {
        let n = parse("A<!-- hidden -->B<ref name=x>cite</ref>C<ref name=y/>D<br />E");
        assert_eq!(plain_text(&n), "ABCD\nE");
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("9:00 AM"), Some(900));
        assert_eq!(parse_time("12:30 PM"), Some(1230));
        assert_eq!(parse_time("6pm"), Some(1800));
        assert_eq!(parse_time("1:00 AM"), Some(2500));
        assert_eq!(parse_time("12:00 AM"), Some(2400));
        assert_eq!(parse_time("later"), None);
    }

    #[test]
    fn birthdays_and_seasons() {
        assert_eq!(
            parse_birthday("Fall 13"),
            Some(Birthday {
                season: Season::Fall,
                day: 13
            })
        );
        assert_eq!(
            parse_birthday("13 Winter"),
            Some(Birthday {
                season: Season::Winter,
                day: 13
            })
        );
        assert_eq!(
            parse_seasons("Summer • Fall"),
            vec![Season::Summer, Season::Fall]
        );
        assert_eq!(first_int("1,250g"), Some(1250));
        assert_eq!(first_int("-20 energy"), Some(-20));
    }

    #[test]
    fn schedule_keys() {
        let k = |s: &[&str]| {
            schedule_key(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>())
                .map(|(k, p, _)| (k, p))
        };
        assert_eq!(k(&["Spring", "Monday"]), Some(("spring_Mon".into(), 70)));
        assert_eq!(k(&["Tuesday"]), Some(("Tue".into(), 90)));
        assert_eq!(k(&["Summer"]), Some(("summer".into(), 100)));
        assert_eq!(k(&["Rain"]), Some(("rain".into(), 50)));
        assert_eq!(k(&["Regular Schedule"]), Some(("default".into(), 130)));
        assert_eq!(k(&["Marriage"]), None);
    }
}
