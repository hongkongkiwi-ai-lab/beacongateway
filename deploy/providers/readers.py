"""Small read-only stdio providers. One installation and credential scope per service."""
import json
import os
import re
import subprocess
import sys
from urllib.parse import quote, urlsplit

import google.auth
import requests
from google.auth.transport.requests import Request
from fastmcp import FastMCP


def setting(key):
    value = os.getenv(key, "").strip()
    if not value:
        raise ValueError(f"CONFIG_REQUIRED: configure {key} in BeaconGW")
    return value


def fetch(url, *, token=None, params=None, body=None, headers=None):
    h = dict(headers or {})
    if token:
        h["Authorization"] = "Bearer " + token
    try:
        with requests.request("POST" if body is not None else "GET", url,
                              params=params, json=body, headers=h, stream=True,
                              allow_redirects=False, timeout=15) as response:
            if response.status_code in (401, 403):
                raise ValueError("AUTH_REQUIRED: check account, API access and scopes")
            if response.status_code != 200:
                raise ValueError(f"Provider returned HTTP {response.status_code}")
            data = bytearray()
            for block in response.iter_content(65536):
                data.extend(block)
                if len(data) > 2_000_000:
                    raise ValueError("Narrow the request")
            return json.loads(data)
    except (requests.RequestException, json.JSONDecodeError):
        raise ValueError("Provider request failed") from None


def google(scope):
    try:
        creds, _ = google.auth.default(scopes=["https://www.googleapis.com/auth/" + scope])
        creds.refresh(Request())
        if creds.token:
            return creds.token
    except Exception:
        pass
    raise ValueError(f"AUTH_REQUIRED: configure Google application credentials for {scope}")


def digits(value):
    if not re.fullmatch(r"[0-9]{1,24}", value):
        raise ValueError("Expected a numeric identifier")
    return value


def list_apps():
    """List up to ten App Store Connect apps."""
    return apple("apps")


def list_builds(app: str):
    """List TestFlight builds for a numeric app ID."""
    return apple("builds", app)


def list_versions(app: str):
    """List release versions and submission states."""
    return apple("versions", app)


def list_reviews(app: str):
    """List recent iOS customer reviews."""
    return apple("reviews", app)


def apple(resource, app=None):
    args = [setting("ASC_BIN"), resource, "list", "--limit", "10", "--output", "json"]
    if app is not None:
        args.extend(["--app", digits(app)])
    result = subprocess.run(args, capture_output=True, timeout=20, stdin=subprocess.DEVNULL)
    if result.returncode:
        raise ValueError("Check asc auth status and access to this app")
    return json.loads(result.stdout)


def list_play_reviews(package: str):
    """Read recent Play Store reviews for an Android package."""
    if not re.fullmatch(r"[A-Za-z]\w*(?:\.[A-Za-z]\w*)+", package):
        raise ValueError("Expected an Android package name")
    return fetch(f"https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package}/reviews",
                 params={"maxResults": 10}, token=google("androidpublisher"))


def list_search_sites():
    """List sites visible to Google Search Console."""
    return fetch("https://www.googleapis.com/webmasters/v3/sites", token=google("webmasters.readonly"))


def search_analytics(site: str, start: str, end: str):
    """Read top queries between two YYYY-MM-DD dates for a Search Console site."""
    url = "https://www.googleapis.com/webmasters/v3/sites/" + quote(site, safe="") + "/searchAnalytics/query"
    return fetch(url, token=google("webmasters.readonly"),
                 body={"startDate": start, "endDate": end, "dimensions": ["query"], "rowLimit": 20})


def list_analytics_accounts():
    """List Google Analytics accounts and properties."""
    return fetch("https://analyticsadmin.googleapis.com/v1beta/accountSummaries",
                 token=google("analytics.readonly"), params={"pageSize": 10})


def traffic_report(property_id: str):
    """Report users, sessions and key events by channel for the last seven full days."""
    return fetch(f"https://analyticsdata.googleapis.com/v1beta/properties/{digits(property_id)}:runReport",
                 token=google("analytics.readonly"), body={
                     "dateRanges": [{"startDate": "7daysAgo", "endDate": "yesterday"}],
                     "dimensions": [{"name": "sessionDefaultChannelGroup"}],
                     "metrics": [{"name": name} for name in ("activeUsers", "sessions", "keyEvents")],
                     "limit": "20"})


def search_videos(query: str):
    """Find five public YouTube videos by keyword."""
    return fetch("https://www.googleapis.com/youtube/v3/search",
                 headers={"X-Goog-Api-Key": setting("YOUTUBE_API_KEY")},
                 params={"q": query, "type": "video", "part": "snippet", "maxResults": 5})


def channel_statistics(channel_id: str):
    """Return public subscriber, video and view counts for a YouTube channel."""
    return fetch("https://www.googleapis.com/youtube/v3/channels",
                 headers={"X-Goog-Api-Key": setting("YOUTUBE_API_KEY")},
                 params={"id": channel_id, "part": "statistics"})


def search_places(query: str):
    """Find five Google Maps places, their addresses and locations."""
    return fetch("https://places.googleapis.com/v1/places:searchText",
                 headers={"X-Goog-Api-Key": setting("MAPS_API_KEY"),
                          "X-Goog-FieldMask": "places.displayName,places.formattedAddress,places.location"},
                 body={"textQuery": query, "pageSize": 5})


def list_message_templates():
    """List WhatsApp Business message template names and approval status."""
    account = digits(setting("WHATSAPP_BUSINESS_ID"))
    result = fetch(f"https://graph.facebook.com/v25.0/{account}/message_templates",
                   token=setting("WHATSAPP_TOKEN"), params={"fields": "name,language,status", "limit": 20})
    return result["data"]


def entity_state(entity: str):
    """Read the current state of one Home Assistant entity, excluding private attributes."""
    base = setting("HA_URL").rstrip("/")
    url = urlsplit(base)
    if url.scheme != "https" or not url.hostname or url.username or url.query or url.fragment:
        raise ValueError("Configure an HTTPS Home Assistant base URL")
    if not re.fullmatch(r"[a-z0-9_]+\.[a-z0-9_]+", entity):
        raise ValueError("Expected domain.entity")
    result = fetch(base + "/api/states/" + entity, token=setting("HA_TOKEN"))
    return {key: result[key] for key in ("entity_id", "state", "last_changed")}


PROVIDERS = {
    "app-store-connect": [list_apps, list_reviews, list_builds, list_versions],
    "google-play": [list_play_reviews],
    "google-analytics": [list_analytics_accounts, traffic_report],
    "search-console": [list_search_sites, search_analytics],
    "youtube": [search_videos, channel_statistics],
    "google-maps": [search_places],
    "whatsapp": [list_message_templates],
    "home-assistant": [entity_state],
}

if __name__ == "__main__":
    name = sys.argv[1]
    server = FastMCP(name)
    for operation in PROVIDERS[name]:
        server.tool(operation)
    server.run(transport="stdio")
