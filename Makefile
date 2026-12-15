# olc: fast text-level gate, runs on the host (no toolchain needed).
# qa:  full gate inside Docker (Dockerfile.qa). Nothing is installed on the host.
SHELL := /bin/bash
QA_IMAGE := lokcaldev-qa
QA_RUN := docker run --rm -v "$(CURDIR)":/app \
	-v lokcaldev-cargo:/usr/local/cargo/registry -v lokcaldev-target:/app/src-tauri/target \
	-v lokcaldev-node:/app/node_modules -v lokcaldev-dist:/app/dist -v lokcaldev-pnpm:/pnpm-store \
	$(QA_IMAGE)
# One heavy gate at a time (see .claude/ops.md).
QA_LOCK := $(shell command -v flock >/dev/null 2>&1 && echo flock || echo lockf) $(HOME)/.cache/lokcaldev/qa.flock

.PHONY: olc qa

olc:
	@set -eo pipefail; \
	fail() { echo "OLC: KALDI ($$1)"; exit 1; }; \
	! git grep -nE '^(<<<<<<< |>>>>>>> )' -- . ':!Makefile' || fail "conflict marker"; \
	python3 -c "import json,sys; [json.load(open(f)) for f in sys.argv[1:]]" \
		src-tauri/tauri.conf.json src-tauri/capabilities/default.json package.json || fail "invalid JSON"; \
	! grep -nE '"csp": *null' src-tauri/tauri.conf.json || fail "CSP disabled"; \
	! grep -nE '"(shell:allow-(execute|spawn|stdin-write|kill)|fs:[^"]*|shell:default)"' src-tauri/capabilities/*.json \
		|| fail "capability wider than the UI needs"; \
	! grep -nE '^\s*(- )?uses: ' .github/workflows/*.yml | grep -vE '@[0-9a-f]{40}( |$$)' \
		|| fail "GitHub Action not pinned to a commit SHA"; \
	! grep -rnE 'archive/refs/heads/|dangerouslySetInnerHTML|rehype-raw' src-tauri/src src \
		|| fail "unpinned branch download or raw HTML rendering"; \
	python3 .claude/test-kalitesi.py src-tauri/src src; \
	echo "OLC: GEÇTİ"

qa: olc
	@set -eo pipefail; \
	mkdir -p $(HOME)/.cache/lokcaldev; \
	docker build -q -t $(QA_IMAGE) -f Dockerfile.qa . >/dev/null; \
	$(QA_LOCK) $(QA_RUN) bash -eo pipefail -c '\
		pnpm install --frozen-lockfile >/dev/null && pnpm lint && pnpm test && pnpm build >/dev/null && \
		cd src-tauri && cargo clippy --all-targets --locked -- -D warnings && \
		cargo test --locked 2>&1 | tee /tmp/cargo-test.log && \
		grep -E "^test result:" /tmp/cargo-test.log | tail -3'; \
	python3 .claude/kanit.py durum; \
	echo "QA: GEÇTİ"
