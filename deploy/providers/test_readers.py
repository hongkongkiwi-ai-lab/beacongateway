import unittest
from unittest.mock import patch

import readers


class ReaderTests(unittest.TestCase):
    def test_paths(self):
        with patch.object(readers, "fetch") as fetch, patch.object(readers, "google"):
            with self.assertRaises(ValueError):
                readers.list_play_reviews("../users")
            with self.assertRaises(ValueError):
                readers.traffic_report("123/../../")
            fetch.assert_not_called()
            readers.search_analytics("https://example.com/", "2026-01-01", "2026-01-02")
            self.assertIn("https%3A%2F%2Fexample.com%2F", fetch.call_args.args[0])

    def test_no_token_in_result(self):
        with patch.object(readers, "setting", return_value="123"), patch.object(
            readers, "fetch", return_value={"data": [], "paging": {"next": "private"}}
        ):
            self.assertEqual(readers.list_message_templates(), [])

    def test_home_state(self):
        with patch.dict("os.environ", HA_URL="https://ha.example", HA_TOKEN="test"), patch.object(
            readers, "fetch", return_value=dict(entity_id="lamp.a", state="on", last_changed="now", attributes={})
        ) as fetch:
            with self.assertRaises(ValueError):
                readers.entity_state("../other")
            self.assertNotIn("attributes", readers.entity_state("lamp.a"))
            self.assertEqual(fetch.call_args.args[0], "https://ha.example/api/states/lamp.a")

    def test_secret_not_forwarded(self):
        with patch.object(readers.requests, "request") as send:
            send.return_value.__enter__.return_value.status_code = 302
            with self.assertRaisesRegex(ValueError, "HTTP 302"):
                readers.fetch("https://example.org", token="test")
            self.assertFalse(send.call_args.kwargs["allow_redirects"])

    def test_apple(self):
        with patch.object(readers, "setting", return_value="/bin/asc"), patch.object(
            readers.subprocess, "run"
        ) as run:
            run.return_value.returncode = 0
            run.return_value.stdout = b"{}"
            readers.list_builds("123")
            self.assertEqual(run.call_args.args[0][-2:], ["--app", "123"])
            with self.assertRaises(ValueError):
                readers.list_reviews("--help")


if __name__ == "__main__":
    unittest.main()
