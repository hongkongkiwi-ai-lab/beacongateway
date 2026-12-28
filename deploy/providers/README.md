# Optional read-only providers

Run one provider per installation using a Python 3.12 virtual environment with
`fastmcp>=4,<5`, `google-auth>=2,<3` and `requests>=2,<3`. Use the absolute
Python executable as the command and `-I /absolute/path/readers.py <id>` as
arguments. Run `python -B -m unittest test_readers` from this directory to check
the adapters without an account. Keep these installations local to the host.
Supply credentials through encrypted server inputs. A successful MCP handshake
only validates the local process. Test account access with a read after setup.

| ID | Configuration | Scope |
| --- | --- | --- |
| app-store-connect | ASC_BIN pointing to an authenticated asc executable | Apps, builds, versions and reviews |
| google-play | Google application credentials with androidpublisher and Play Console permissions | Recent app reviews |
| google-analytics | Google application credentials with analytics.readonly | Account summaries and weekly channel report |
| search-console | Google application credentials with webmasters.readonly | Sites and top queries |
| youtube | YOUTUBE_API_KEY | Public video search and channel statistics |
| google-maps | MAPS_API_KEY with Places API enabled | Places text search |
| whatsapp | WHATSAPP_BUSINESS_ID and WHATSAPP_TOKEN | Business template status |
| home-assistant | HA_URL (HTTPS) and HA_TOKEN | Entity state |

For Google credentials, use GOOGLE_APPLICATION_CREDENTIALS pointing to a protected
file readable by the daemon. Restrict API keys to the intended service. Requests
can consume quota. These adapters have no publish, payment, messaging or device
control operations. Keep approvals enabled for private reads.
