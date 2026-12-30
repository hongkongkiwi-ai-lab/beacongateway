//! Discovery hints only. Matches are evaluated after the caller's grants.
//! Keep broad provider aliases tied to relevant operation names.
const RULES: &[(&str, &[&str], &[&str])] = &[
    (
        "subscription revenue",
        &["revenuecat", "stripe", "paddle", "paypal", "square"],
        &[
            "revenue",
            "subscription",
            "metrics",
            "balance",
            "transaction",
            "chart",
            "mrr",
            "payment",
            "invoice",
        ],
    ),
    (
        "customer entitlements",
        &["revenuecat"],
        &["entitlement", "customer"],
    ),
    (
        "product analytics",
        &[
            "posthog",
            "google-analytics",
            "amplitude",
            "google-bigquery",
        ],
        &[
            "insight",
            "query",
            "report",
            "funnel",
            "retention",
            "cohort",
        ],
    ),
    (
        "web traffic",
        &["google-analytics", "posthog", "amplitude"],
        &["report", "insight", "query"],
    ),
    ("feature flags", &["posthog"], &["flag"]),
    (
        "search performance",
        &["search-console"],
        &["search", "analytics"],
    ),
    (
        "build failures",
        &[
            "github",
            "github-mcp-repos",
            "github-actions",
            "gitlab",
            "vercel",
            "render",
            "expo",
        ],
        &[
            "workflow", "action", "run", "job", "build", "logs", "deploy",
        ],
    ),
    (
        "error monitoring",
        &["sentry", "datadog"],
        &["error", "issue", "crash", "trace", "metric", "alert", "log"],
    ),
    (
        "mobile releases",
        &["app-store-connect", "google-play", "expo"],
        &[
            "build", "version", "release", "review", "track", "update", "submit",
        ],
    ),
    (
        "team messages",
        &["slack", "whatsapp", "google-chat", "intercom"],
        &[
            "message",
            "conversation",
            "search",
            "template",
            "channel",
            "thread",
        ],
    ),
    (
        "email",
        &["google-gmail", "gmail"],
        &[
            "mail", "email", "message", "thread", "draft", "label", "inbox",
        ],
    ),
    (
        "calendar",
        &["google-calendar", "calendar"],
        &["event", "calendar", "schedule", "meeting", "availability"],
    ),
    (
        "documents",
        &[
            "google-docs",
            "google-drive",
            "google-slides",
            "notion",
            "lumen",
            "drive-google-local",
            "box",
            "atlassian",
        ],
        &[
            "doc", "note", "page", "file", "search", "drive", "slide", "wiki",
        ],
    ),
    (
        "spreadsheets",
        &["google-sheets", "airtable"],
        &["sheet", "range", "cell", "table", "record", "base"],
    ),
    (
        "location search",
        &["google-maps", "hk-powerbank", "hk-property"],
        &["search", "nearby", "place", "station", "address"],
    ),
    (
        "web search",
        &[
            "brave-search",
            "tavily",
            "exa",
            "firecrawl",
            "parallel-search",
            "omnisearch",
            "web-search-prime",
            "ddg-search",
        ],
        &["search", "extract", "crawl", "scrape"],
    ),
    (
        "book search",
        &["audible", "open-library", "hardcover", "goodreads"],
        &["search"],
    ),
    (
        "shopping",
        &["amazon", "iherb", "hktvmall", "carousell", "shopify-dev"],
        &["search", "product", "listing", "order", "catalog"],
    ),
    (
        "issues",
        &[
            "linear",
            "atlassian",
            "github",
            "gitlab",
            "rustrak",
            "github-mcp-repos",
            "asana",
            "monday",
            "google-tasks",
        ],
        &[
            "issue", "error", "ticket", "task", "project", "sprint", "board",
        ],
    ),
    (
        "database",
        &[
            "supabase",
            "neon",
            "planetscale",
            "google-bigquery",
            "cloudflare-bindings",
        ],
        &[
            "database", "table", "schema", "sql", "query", "branch", "dataset",
        ],
    ),
    (
        "cloud sandboxes",
        &[
            "instabox",
            "digitalocean",
            "cloudflare-bindings",
            "vercel",
            "render",
        ],
        &[
            "box", "sandbox", "vm", "exec", "snapshot", "deploy", "droplet", "worker",
        ],
    ),
    (
        "design",
        &["figma", "miro"],
        &["design", "frame", "component", "token", "board", "diagram"],
    ),
    (
        "documentation",
        &[
            "context7",
            "deepwiki",
            "cloudflare-docs",
            "google-developer-knowledge",
            "postman",
        ],
        &["doc", "docs", "library", "api", "wiki", "reference", "spec"],
    ),
    (
        "crm",
        &["hubspot", "intercom", "google-contacts"],
        &["contact", "deal", "company", "ticket", "customer"],
    ),
    (
        "browser automation",
        &["playwright"],
        &[
            "navigate",
            "click",
            "screenshot",
            "snapshot",
            "browser",
            "page",
        ],
    ),
    (
        "video research",
        &["youtube"],
        &["search", "video", "channel"],
    ),
    (
        "home automation",
        &["home-assistant"],
        &["state", "device", "entity", "area"],
    ),
    ("forms", &["openform"], &["form", "submission"]),
    (
        "domains",
        &["namecheap", "cloudflare-bindings", "vercel"],
        &["domain", "dns"],
    ),
];

pub fn labels<'a>(
    id: &'a str,
    operation: Option<&'a str>,
) -> impl Iterator<Item = &'static str> + 'a {
    let base = id.split("--").next().unwrap_or(id);
    RULES
        .iter()
        .filter(move |(_, ids, words)| {
            ids.contains(&base) && operation.is_none_or(|op| words.iter().any(|w| op.contains(w)))
        })
        .map(|r| r.0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constrain_aliases() {
        assert!(
            labels("stripe--work", Some("list_subscriptions")).any(|x| x == "subscription revenue")
        );
        assert_eq!(labels("stripe", Some("create_link")).count(), 0);
        assert_eq!(labels("unknown", None).count(), 0);
    }
}
