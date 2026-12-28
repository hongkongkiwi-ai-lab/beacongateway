//! Discovery hints only. Matches are evaluated after the caller's grants.
//! Keep broad provider aliases tied to relevant operation names.
const RULES: &[(&str, &[&str], &[&str])] = &[
    (
        "subscription revenue",
        &["revenuecat", "stripe"],
        &[
            "revenue",
            "subscription",
            "metrics",
            "balance",
            "transaction",
            "chart",
            "mrr",
        ],
    ),
    (
        "customer entitlements",
        &["revenuecat"],
        &["entitlement", "customer"],
    ),
    (
        "product analytics",
        &["posthog", "google-analytics"],
        &["insight", "query", "report", "funnel", "retention"],
    ),
    (
        "web traffic",
        &["google-analytics", "posthog"],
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
        &["github-mcp-repos", "github-actions", "expo"],
        &["workflow", "action", "run", "job", "build", "logs"],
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
        &["slack", "whatsapp"],
        &["message", "conversation", "search", "template"],
    ),
    (
        "documents",
        &["google-docs", "notion", "lumen", "drive-google-local"],
        &["doc", "note", "page", "file", "search"],
    ),
    (
        "spreadsheets",
        &["google-sheets"],
        &["sheet", "range", "cell"],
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
            "parallel-search",
            "omnisearch",
            "web-search-prime",
            "ddg-search",
        ],
        &["search"],
    ),
    (
        "book search",
        &["audible", "open-library", "hardcover", "goodreads"],
        &["search"],
    ),
    (
        "shopping",
        &["amazon", "iherb", "hktvmall", "carousell"],
        &["search", "product", "listing"],
    ),
    (
        "issues",
        &["linear", "rustrak", "github-mcp-repos"],
        &["issue", "error"],
    ),
    (
        "database",
        &["supabase", "planetscale"],
        &["database", "table", "schema", "sql"],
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
    ("domains", &["namecheap"], &["domain", "dns"]),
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
