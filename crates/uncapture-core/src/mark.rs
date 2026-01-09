//! Mark and Gate: the layers that work before anyone reads a word.
//!
//! * **Mark** files tell crawlers (and, under EU Directive 2019/790 Art. 4(3),
//!   courts) that text and data mining is reserved, in the machine-readable
//!   forms they look for: robots.txt groups for AI crawlers plus the IETF AIPREF
//!   `Content-Usage` rule (a draft), W3C TDMRep (`/.well-known/tdmrep.json`, a
//!   `<meta>` tag, an HTTP header) and an RSL 1.0 licence.
//! * **Gate** is a Cloudflare Worker (`gate/gate-worker.js`) that turns declared
//!   AI crawlers away, lets search engines in after a reverse + forward DNS
//!   check, shows link-preview bots the page `<head>` only, and asks everyone
//!   else for a one-second proof-of-work check. Readers and search engines see
//!   normal text, so search, screen readers and translation keep working.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};

use crate::{Error, Result, Rng};

/// The visible rights statement used under web embeds and on PDF pages.
pub const RIGHTS_TEXT: &str =
    "Text and data mining reserved (EU Directive 2019/790, Art. 4(3)). No AI training or AI use without permission.";

/// Crawlers that collect content for model training (robots.txt product tokens / user agents).
pub const AI_TRAINING_AGENTS: &[&str] = &[
    "GPTBot", "ClaudeBot", "anthropic-ai", "CCBot", "Google-Extended", "Applebot-Extended", "Bytespider", "Amazonbot",
    "meta-externalagent", "FacebookBot", "cohere-training-data-crawler", "cohere-ai", "Diffbot", "Omgilibot", "Timpibot",
    "ImagesiftBot", "AI2Bot", "Ai2Bot-Dolma", "PanguBot", "Webzio-Extended", "img2dataset",
];

/// Fetchers that read pages for AI assistants, AI answers or AI search.
pub const AI_ASSISTANT_AGENTS: &[&str] = &[
    "ChatGPT-User", "OAI-SearchBot", "Claude-User", "Claude-SearchBot", "PerplexityBot", "Perplexity-User",
    "Meta-ExternalFetcher", "DuckAssistBot", "MistralAI-User", "YouBot",
];

/// Search crawlers the gate lets through after reverse + forward DNS checks
/// (engines that only publish IP lists are left out).
pub const SEARCH_ENGINES: &[(&str, &[&str])] = &[
    ("Googlebot", &["googlebot.com", "google.com"]),
    ("bingbot", &["search.msn.com"]),
    ("Applebot", &["applebot.apple.com"]),
    ("YandexBot", &["yandex.ru", "yandex.net", "yandex.com"]),
    ("Baiduspider", &["baidu.com", "baidu.jp"]),
];

/// Link-preview fetchers: shown the page `<head>` only, so share cards keep working.
pub const PREVIEW_AGENTS: &[&str] = &[
    "facebookexternalhit", "Facebot", "Twitterbot", "LinkedInBot", "Slackbot", "Discordbot", "TelegramBot", "WhatsApp",
    "Pinterestbot", "redditbot", "Mastodon", "Bluesky", "Iframely", "Embedly", "SkypeUriPreview",
];

const GATE_TEMPLATE: &str = include_str!("../gate/gate-worker.js");
const CONFIG_START: &str = "/*UNCAPTURE_CONFIG_START*/";
const CONFIG_END: &str = "/*UNCAPTURE_CONFIG_END*/";

/// What the user chose on the "Your site" page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteSettings {
    pub site: String,
    pub holder: String,
    pub block_training: bool,
    pub block_assistants: bool,
    pub allow_search: bool,
    pub challenge: bool,
    pub previews: bool,
    /// Paths that skip the browser check, e.g. `/feed`.
    pub open_paths: Vec<String>,
}

impl Default for SiteSettings {
    fn default() -> Self {
        Self {
            site: String::new(),
            holder: String::new(),
            block_training: true,
            block_assistants: true,
            allow_search: true,
            challenge: true,
            previews: true,
            open_paths: Vec::new(),
        }
    }
}

/// Validated settings.
#[derive(Clone, Debug)]
pub struct Site {
    pub settings: SiteSettings,
    pub origin: String,
    pub host: String,
    pub license_path: String,
    pub license_url: String,
}

const LICENSE_PATH: &str = "/license.xml";
const DIFFICULTY: u8 = 14;
const COOKIE_DAYS: u8 = 7;

impl Site {
    pub fn new(settings: &SiteSettings) -> Result<Self> {
        let bad = || Error::Input("Enter your site address, like https://example.com".into());
        let raw = settings.site.trim();
        let (scheme, rest) = match raw.split_once("://") {
            Some((s, r)) => (s.to_ascii_lowercase(), r),
            None => ("https".to_string(), raw),
        };
        if scheme != "https" && scheme != "http" {
            return Err(bad());
        }
        let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
        let (name, port) = host.split_once(':').map_or((host.as_str(), None), |(n, p)| (n, Some(p)));
        let name_ok = !name.is_empty()
            && name.len() <= 253
            && name.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        let port_ok = port.map_or(true, |p| !p.is_empty() && p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()));
        if !name_ok || !port_ok || !name.contains('.') && name != "localhost" {
            return Err(bad());
        }
        let origin = format!("{scheme}://{host}");
        let mut settings = settings.clone();
        settings.site = origin.clone();
        settings.holder = settings.holder.trim().chars().take(120).collect();
        settings.open_paths = settings
            .open_paths
            .iter()
            .flat_map(|p| p.split([' ', ',', '\n']))
            .map(str::trim)
            .filter(|p| p.starts_with('/') && p.len() <= 200 && !p.contains(['"', '\\', '<', '>']))
            .map(String::from)
            .collect();
        Ok(Self { license_url: format!("{origin}{LICENSE_PATH}"), license_path: LICENSE_PATH.into(), origin, host, settings })
    }

    /// AIPREF preference string (draft-ietf-aipref-vocab: train-ai, ai-use, search; values y/n).
    pub fn content_usage(&self) -> String {
        let s = &self.settings;
        let mut parts = Vec::new();
        if s.block_training {
            parts.push("train-ai=n");
        }
        if s.block_assistants {
            parts.push("ai-use=n");
        }
        if s.allow_search {
            parts.push("search=y");
        }
        parts.join(", ")
    }

    pub fn rights(&self) -> String {
        if self.settings.holder.is_empty() {
            RIGHTS_TEXT.into()
        } else {
            format!("\u{00A9} {}. {RIGHTS_TEXT}", self.settings.holder)
        }
    }

    pub fn robots_txt(&self) -> String {
        let s = &self.settings;
        let mut lines = vec!["# Generated by UnCapture. Text and data mining reserved (EU Directive 2019/790, Art. 4(3)).".to_string(), String::new()];
        let blocked: Vec<&str> = s
            .block_training
            .then_some(AI_TRAINING_AGENTS)
            .into_iter()
            .chain(s.block_assistants.then_some(AI_ASSISTANT_AGENTS))
            .flatten()
            .copied()
            .collect();
        if !blocked.is_empty() {
            lines.extend(blocked.iter().map(|a| format!("User-agent: {a}")));
            lines.push("Disallow: /".into());
            lines.push(String::new());
        }
        lines.push("User-agent: *".into());
        lines.push("Allow: /".into());
        let usage = self.content_usage();
        if !usage.is_empty() {
            lines.push(format!("Content-Usage: {usage}"));
        }
        lines.push(format!("License: {}", self.license_url));
        lines.push(String::new());
        lines.join("\n")
    }

    pub fn tdmrep_json(&self) -> String {
        "[\n  {\n    \"location\": \"/\",\n    \"tdm-reservation\": 1\n  }\n]\n".into()
    }

    pub fn head_tags(&self) -> String {
        format!(
            "<meta name=\"tdm-reservation\" content=\"1\">\n<link rel=\"license\" type=\"application/rsl+xml\" href=\"{}\">\n",
            escape_xml(&self.license_url)
        )
    }

    pub fn rsl_license(&self) -> String {
        let s = &self.settings;
        let prohibited = if s.block_assistants { Some("ai-all") } else if s.block_training { Some("ai-train") } else { None };
        let mut lines = vec!["<?xml version=\"1.0\" encoding=\"UTF-8\"?>".to_string()];
        if !s.holder.is_empty() {
            lines.push(format!("<!-- Rights holder: {} -->", escape_xml(&s.holder).replace("--", "- -")));
        }
        lines.push("<rsl xmlns=\"https://rslstandard.org/rsl\">".into());
        lines.push("  <content url=\"/\">".into());
        lines.push("    <license>".into());
        if s.allow_search {
            lines.push("      <permits type=\"usage\">search</permits>".into());
        }
        if let Some(p) = prohibited {
            lines.push(format!("      <prohibits type=\"usage\">{p}</prohibits>"));
        }
        lines.extend(["    </license>", "  </content>", "</rsl>", ""].map(String::from));
        lines.join("\n")
    }

    pub fn http_headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("tdm-reservation".to_string(), "1".to_string()),
            ("Link".to_string(), format!("<{}>; rel=\"license\"; type=\"application/rsl+xml\"", self.license_url)),
        ];
        let usage = self.content_usage();
        if !usage.is_empty() {
            headers.push(("Content-Usage".into(), usage));
        }
        headers
    }

    /// A Netlify / Cloudflare Pages style `_headers` file.
    pub fn headers_file(&self) -> String {
        let mut out = String::from("/*\n");
        for (name, value) in self.http_headers() {
            out.push_str(&format!("  {name}: {value}\n"));
        }
        out
    }

    /// The CONFIG object the gate worker reads.
    pub fn gate_config(&self, secret: &str) -> Result<serde_json::Value> {
        if secret.len() < 32 {
            return Err(Error::Input("The gate needs a random secret of at least 32 characters.".into()));
        }
        let s = &self.settings;
        let headers: serde_json::Map<String, serde_json::Value> =
            self.http_headers().into_iter().map(|(k, v)| (k, serde_json::Value::String(v))).collect();
        Ok(serde_json::json!({
            "secret": secret,
            "origin": self.origin,
            "licensePath": self.license_path,
            "licenseUrl": self.license_url,
            "headers": headers,
            "blockTraining": s.block_training,
            "blockAssistants": s.block_assistants,
            "trainingAgents": AI_TRAINING_AGENTS,
            "assistantAgents": AI_ASSISTANT_AGENTS,
            "searchEngines": if s.allow_search {
                SEARCH_ENGINES.iter().map(|(token, domains)| serde_json::json!({ "token": token, "domains": domains })).collect::<Vec<_>>()
            } else {
                Vec::new()
            },
            "previewAgents": if s.previews { PREVIEW_AGENTS } else { &[] },
            "challenge": s.challenge,
            "difficulty": DIFFICULTY,
            "aiStatus": 403,
            "openPaths": s.open_paths,
            "cookieDays": COOKIE_DAYS,
            "rights": self.rights(),
        }))
    }

    /// The gate worker with this site's CONFIG filled in.
    pub fn gate_worker(&self, secret: &str) -> Result<String> {
        let config = serde_json::to_string_pretty(&self.gate_config(secret)?).map_err(|e| Error::Input(e.to_string()))?;
        fill_template(GATE_TEMPLATE, &config)
    }

    /// Commands to check the deployment.
    pub fn checks(&self) -> String {
        let site = &self.origin;
        [
            "# AI crawler: expect 403".to_string(),
            format!("curl -s -o /dev/null -w \"%{{http_code}}\\n\" -A \"GPTBot/1.2\" {site}/"),
            "# Unknown script: expect 403 (the browser check page)".into(),
            format!("curl -s -o /dev/null -w \"%{{http_code}}\\n\" -A \"python-requests/2.32\" {site}/"),
            "# Opt-out files and headers".into(),
            format!("curl -s {site}/.well-known/tdmrep.json"),
            format!("curl -sI -A \"Mozilla/5.0\" {site}/robots.txt"),
            format!("# In a browser: {} shows a one-second check once, then your page.", self.host),
        ]
        .join("\n")
    }

    pub fn files(&self, secret: &str) -> Result<Vec<SiteFile>> {
        let site = &self.origin;
        Ok(vec![
            SiteFile::new("robots.txt", "Mark", format!("Goes at {site}/robots.txt. Already have one? Add these lines to it and keep your own Sitemap line."), self.robots_txt()),
            SiteFile::new(".well-known/tdmrep.json", "Mark", format!("Goes at {site}/.well-known/tdmrep.json (W3C TDMRep: the EU text-and-data-mining opt-out)."), self.tdmrep_json()),
            SiteFile::new("license.xml", "Mark", format!("Goes at {}. An RSL 1.0 licence: search allowed, AI use not.", self.license_url), self.rsl_license()),
            SiteFile::new("head-tags.html", "Mark", "Paste inside <head> on every page (WordPress: your theme's header or a header-code plugin; Squarespace or Wix: code injection).".into(), self.head_tags()),
            SiteFile::new("_headers", "Mark", "Netlify or Cloudflare Pages only: put this file in your published folder to send the same signals as HTTP headers.".into(), self.headers_file()),
            SiteFile::new(
                "uncapture-gate-worker.js",
                "Gate",
                format!(
                    "Cloudflare: Workers & Pages > Create > Worker > paste this file > Deploy, then Settings > Domains & Routes > add the route {}/*. Keep it private: it contains your gate secret (or move the secret to a Worker secret named UNCAPTURE_SECRET).",
                    self.host
                ),
                self.gate_worker(secret)?,
            ),
        ])
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteFile {
    pub name: String,
    pub layer: String,
    pub location: String,
    pub body: String,
}

impl SiteFile {
    fn new(name: &str, layer: &str, location: String, body: String) -> Self {
        Self { name: name.into(), layer: layer.into(), location, body }
    }
}

fn fill_template(source: &str, config: &str) -> Result<String> {
    let start = source.find(CONFIG_START).ok_or_else(|| Error::Input("The gate template is missing its config markers.".into()))?;
    let end = source[start..].find(CONFIG_END).map(|e| start + e).ok_or_else(|| Error::Input("The gate template is missing its config markers.".into()))?;
    Ok(format!("{}{CONFIG_START} {config} {}", &source[..start], &source[end..]))
}

/// A random gate secret: 256 bits, base64url.
pub fn new_secret(rng: &mut Rng) -> String {
    let mut bytes = [0u8; 32];
    rng.fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn escape_xml(text: &str) -> String {
    crate::web::escape_html(text)
}

/// The visible rights line placed under a web embed. Plain text, meant for machines too.
pub fn rights_line_html(text: &str) -> String {
    format!(
        "<p class=\"uncapture-rights\" style=\"margin:.5em 0 0;font:12px/1.4 system-ui,-apple-system,'Segoe UI',sans-serif;color:#6b6b6b\">{}</p>",
        crate::web::escape_html(text)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str) -> Site {
        Site::new(&SiteSettings { site: url.into(), holder: "A. Writer".into(), ..Default::default() }).unwrap()
    }

    #[test]
    fn site_addresses_are_normalised_and_validated() {
        assert_eq!(site("https://Writer.Example/blog/post?x=1").origin, "https://writer.example");
        assert_eq!(site("writer.example").origin, "https://writer.example");
        assert_eq!(site("http://localhost:8080").origin, "http://localhost:8080");
        for bad in ["", "ftp://writer.example", "https://", "https://bad host.example", "https://x.example:99999999", "javascript:alert(1)", "nodot"] {
            assert!(Site::new(&SiteSettings { site: bad.into(), ..Default::default() }).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn robots_txt_blocks_ai_crawlers_and_states_preferences() {
        let robots = site("https://writer.example").robots_txt();
        for agent in AI_TRAINING_AGENTS.iter().chain(AI_ASSISTANT_AGENTS) {
            assert!(robots.contains(&format!("\nUser-agent: {agent}\n")), "{agent}");
        }
        assert!(robots.contains("User-agent: *\nAllow: /\nContent-Usage: train-ai=n, ai-use=n, search=y\nLicense: https://writer.example/license.xml\n"));
        for line in robots.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let field = line.split(':').next().unwrap();
            assert!(["User-agent", "Allow", "Disallow", "Content-Usage", "License"].contains(&field), "{line}");
        }
        let open = Site::new(&SiteSettings { site: "writer.example".into(), block_training: false, block_assistants: false, ..Default::default() }).unwrap();
        assert!(!open.robots_txt().contains("Disallow"));
        assert_eq!(open.content_usage(), "search=y");
    }

    #[test]
    fn tdmrep_rsl_and_headers() {
        let s = site("https://writer.example");
        let json: serde_json::Value = serde_json::from_str(&s.tdmrep_json()).unwrap();
        assert_eq!(json, serde_json::json!([{ "location": "/", "tdm-reservation": 1 }]));
        let rsl = s.rsl_license();
        assert!(rsl.contains("<rsl xmlns=\"https://rslstandard.org/rsl\">"));
        assert!(rsl.contains("<permits type=\"usage\">search</permits>") && rsl.contains("<prohibits type=\"usage\">ai-all</prohibits>"));
        assert!(s.head_tags().contains("<meta name=\"tdm-reservation\" content=\"1\">"));
        assert!(s.headers_file().starts_with("/*\n  tdm-reservation: 1\n"));
        let evil = Site::new(&SiteSettings { site: "writer.example".into(), holder: "Evil -- <x>".into(), ..Default::default() }).unwrap();
        assert!(evil.rsl_license().contains("<!-- Rights holder: Evil - - &lt;x&gt; -->"));
    }

    #[test]
    fn gate_worker_is_filled_with_a_valid_config() {
        let s = site("https://writer.example");
        let secret = new_secret(&mut Rng::secure());
        assert_eq!(secret.len(), 43);
        let worker = s.gate_worker(&secret).unwrap();
        let start = worker.find(CONFIG_START).unwrap() + CONFIG_START.len();
        let end = worker.find(CONFIG_END).unwrap();
        let config: serde_json::Value = serde_json::from_str(worker[start..end].trim()).unwrap();
        assert_eq!(config["origin"], "https://writer.example");
        assert_eq!(config["secret"], secret.as_str());
        assert_eq!(config["headers"]["Content-Usage"], "train-ai=n, ai-use=n, search=y");
        assert!(worker.contains("export default"));
        assert!(s.gate_worker("short").is_err());
        assert_eq!(s.files(&secret).unwrap().len(), 6);
    }

    #[test]
    fn open_paths_are_cleaned() {
        let s = Site::new(&SiteSettings { site: "writer.example".into(), open_paths: vec!["/feed, /rss.xml bad \"/x".into()], ..Default::default() }).unwrap();
        assert_eq!(s.settings.open_paths, vec!["/feed", "/rss.xml"]);
    }
}
