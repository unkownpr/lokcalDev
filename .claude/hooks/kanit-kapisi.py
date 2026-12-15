#!/usr/bin/env python3
"""PR açma/birleştirme öncesi kanıt defterini denetler; KALDI ise komutu reddeder.

Gerekçe (2026-12-13): "mutasyon sonucu olmadan bitti deme" kuralı prose idi. Bitti anı akışta PR'dır;
`gh pr create|merge|ready` kanit.py durum GEÇTİ demeden geçmez. Ayrıntı: .claude/kanit.py başlığı.
"""
import json
import os
import re
import subprocess
import sys

try:
    girdi = json.load(sys.stdin)
except Exception:
    sys.exit(0)
komut = (girdi.get("tool_input") or {}).get("command", "")
# Komut başındaki gh (zincir, alt kabuk dahil); `gh -R x/y pr merge` da; commit mesajı içindeki metin değil.
# Sınır: `cd başka-repo && gh pr create` hook'un cwd'sine göre denetlenir.
GH_PR = r"(?:^|[;&|(]|\$\()\s*gh\b[^;&|\n\"']*?\bpr\s+(?:create|merge|ready)\b"
if girdi.get("tool_name") != "Bash" or not re.search(GH_PR, komut, re.M):
    sys.exit(0)

# Kök cwd'den bulunur: alt dizinde ya da worktree'de CLAUDE_PROJECT_DIR ana checkout'u gösterebilir.
cwd = girdi.get("cwd") or os.environ.get("CLAUDE_PROJECT_DIR") or "."
r = subprocess.run(["git", "-C", cwd, "rev-parse", "--show-toplevel"], capture_output=True, text=True)
kok = r.stdout.strip() if r.returncode == 0 else os.environ.get("CLAUDE_PROJECT_DIR", cwd)
arac = os.path.join(kok, ".claude", "kanit.py")
if not os.path.exists(arac):
    sys.exit(0)
r = subprocess.run([sys.executable, arac, "durum"], cwd=kok, capture_output=True, text=True)
if r.returncode == 0:
    sys.exit(0)
print(
    f"kanit-kapisi: kanıt defteri KALDI, PR açılmaz.\n{r.stdout}{r.stderr}"
    "BAYAT/KOŞULMADI/KANITSIZ: `python3 .claude/kanit.py kanitla <id> --dosya … --bul … --degistir …`.\n"
    "KURALSIZ: önce `kanit.py ekle <id> --ozellik … --kapsar … --komut …`, sonra kanitla.",
    file=sys.stderr,
)
sys.exit(2)
