#!/usr/bin/env python3
"""Kullanıcının tarayıcısını adla öldüren Bash komutlarını reddeder.

Gerekçe: `pkill -f "Brave Browser"` / `killall Brave` yalnız test tarayıcısını değil,
kullanıcının açık pencerelerini de kapatır. Kural kitte prose olarak vardı; 2026-10-29
istanbul-koy'da görsel kontrol ajanı yine çalıştırdı. Prose yetmedi, mekanik kapı.

Doğrusu: kendi başlattığın sürecin PID'ini sakla, `kill <pid>`; ya da Playwright'ta
`browser.close()`.
"""
import json
import re
import sys

TARAYICI = r"(brave|chrom|google\s*chrome|safari|firefox|arc\b|microsoft\s*edge)"
KOMUT = re.compile(r"\b(pkill|killall)\b[^;&|\n]*" + TARAYICI, re.IGNORECASE)

try:
    girdi = json.load(sys.stdin)
except Exception:
    sys.exit(0)

if girdi.get("tool_name") != "Bash":
    sys.exit(0)

komut = (girdi.get("tool_input") or {}).get("command", "")
if not KOMUT.search(komut):
    sys.exit(0)

print(
    "tarayici-kapisi: tarayıcıyı adla öldürmek kullanıcının pencerelerini de kapatır.\n"
    "Kendi başlattığın sürecin PID'ini `kill <pid>` ile kapat ya da `browser.close()` kullan.",
    file=sys.stderr,
)
sys.exit(2)
