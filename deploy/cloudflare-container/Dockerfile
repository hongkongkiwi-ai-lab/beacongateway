# syntax=docker/dockerfile:1
# Uses the prebuilt multi-arch (linux/amd64 + linux/arm64) image published by CI so
# `wrangler deploy` works on both Apple Silicon and x86_64 hosts without QEMU emulation.
# To build from local source on an x86_64 host (or with binfmt/QEMU enabled), point
# `containers[0].image` in wrangler.jsonc to `../../Dockerfile` instead.
FROM ghcr.io/hongkongkiwi-ai-lab/beacongateway:latest
