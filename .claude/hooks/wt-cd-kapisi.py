#!/usr/bin/env python3
"""Ana oturumun kabukta worktree dizinine `cd` yapmasını reddeder.

Gerekçe (2026-12-04, checkpage): ana oturumda `cd <worktree>` kalıcıdır; sonraki
`git`/`make` komutları yanlış ağaçta koşar. Prose kural 5 kez çiğnendi.
Alt ajanın (agent_id var) kabuğu kendi işidir, engellenmez.

Öz sınama: python3 wt-cd-kapisi.py --test
"""
import json
import re
import sys

YASAK = re.compile(
    r"(?:^|[;&|({]|\$\(|`)\s*(?:cd|pushd)\s+[\"']?\S*(?:\.wt|\.claude/worktrees)(?:/|[\"']?(?:\s|[;&|)]|$))",
    re.MULTILINE,
)

if "--test" in sys.argv:
    engel = ["cd .wt/oauth", "cd /a/b/.wt/oauth && make qa", "ls; cd \"$K/.wt/x\"", "(cd .claude/worktrees/a && ls)", "pushd .wt"]
    serbest = ["git -C .wt/oauth status", "make -C /a/.wt/oauth qa", "cd src && ls", "echo 'cd .wtf'", "ls .wt/"]
    assert all(YASAK.search(k) for k in engel), [k for k in engel if not YASAK.search(k)]
    assert not any(YASAK.search(k) for k in serbest), [k for k in serbest if YASAK.search(k)]
    print("wt-cd-kapisi: öz sınama geçti")
    sys.exit(0)

try:
    girdi = json.load(sys.stdin)
except Exception:
    sys.exit(0)

if girdi.get("agent_id") or girdi.get("tool_name") != "Bash":
    sys.exit(0)

if not YASAK.search((girdi.get("tool_input") or {}).get("command", "")):
    sys.exit(0)

print(
    "wt-cd-kapisi: ana oturumda worktree dizinine `cd` kapalı (dizin kalıcı kayar).\n"
    "Yerine: `git -C <worktree> …`, `make -C <worktree> …`, mutlak yol.",
    file=sys.stderr,
)
sys.exit(2)
