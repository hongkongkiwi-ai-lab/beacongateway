"""Print a dedicated native portal (--space) or Worker vars fragment. Never connects."""
import argparse
import json
import re
from pathlib import Path
from uuid import UUID

docs = Path(__file__).resolve().parents[1] / "docs"
profiles = json.loads((docs / "code-mode-profiles.json").read_text())
writes = json.loads((docs / "code-mode-writes.json").read_text())
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("servers", nargs="*", metavar="ID=PROFILE")
parser.add_argument("--space", type=UUID, help="Generate a compact portal for this space")
parser.add_argument("--write", action="append", default=[], metavar="ID:TOOL",
                    help="Include one approval-required operation in a native portal")
parser.add_argument("--code-only", action="store_true",
                    help="Expose only query_tools and execute_code on a native portal")
parser.add_argument("--read", action="append", default=[], metavar="ID:TOOL",
                    help="Add a reviewed read operation from any installed server")
options = parser.parse_args()
if options.code_only and not options.space:
    parser.error("--code-only requires --space")
if not options.servers and not options.read:
    parser.error("Provide ID=PROFILE or --read ID:TOOL")
selected = {}
for spec in options.servers:
    server, _, profile = spec.partition("=")
    if (profile not in profiles and profile not in writes) or not re.fullmatch(r"[a-zA-Z0-9_-]+", server) or server in selected:
        parser.error(f"Expected unique ID=PROFILE, got {spec!r}. Profiles: {', '.join(sorted(profiles | writes))}")
    selected[server] = profile
reads = {k: profiles[v].copy() for k, v in selected.items() if v in profiles}
for spec in options.read:
    server, _, name = spec.partition(":")
    if not re.fullmatch(r"[a-zA-Z0-9_-]+", server) or not re.fullmatch(r"[a-zA-Z0-9_.-]+", name):
        parser.error(f"Expected --read ID:TOOL, got {spec!r}")
    if any(name in writes.get(profile, []) for profile in (server, selected.get(server))):
        parser.error(f"{spec!r} is a known write, use --write with its profile")
    if name not in reads.setdefault(server, []):
        reads[server].append(name)
approved = {}
for spec in options.write:
    server, _, name = spec.partition(":")
    if not options.space or name not in writes.get(selected.get(server), []):
        parser.error(f"Unknown write or missing --space for {spec!r}")
    approved.setdefault(server, []).append(name)
if selected.keys() - reads.keys() - approved.keys():
    parser.error("This profile requires --space and an explicit --write ID:TOOL")
if options.space:
    tools = [f"{server}_{name}" for group in (reads, approved)
             for server, names in group.items() for name in names]
    output = dict(space_id=str(options.space), mode="compact", servers=list(selected | reads),
                  automatic=[], automatic_all=False, tools=tools,
                  code_reads=reads, code_writes=approved)
    if options.code_only:
        output["code_only"] = True
else:
    output = {"CODE_READS": reads}
print(json.dumps(output, indent=2))
