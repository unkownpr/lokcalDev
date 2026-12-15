@AGENTS.md

# Claude Code'a özel

## Ajanlar
- Ne zaman alt ajan: `AGENTS.md` → "Ana oturum". Kod işi `uygulayici`'ye (worktree'de) gider; `dogrulayici` taze context'le yalnız okur ve koşar, mutasyonu o yapar.
- Bağımsız 2+ büyük iş tek mesajda paralel `Agent`. Çok dosyalı geniş arama `Explore`'a gider; hedefi belli arama doğrudan yapılır.
- Brief: `.claude/BRIEF.md`. Alt ajan bu konuşmayı görmez; brief tek başına yeterli olur.
- Oturum proje kökü dışında açıldıysa ajan tipleri ve hook'lar yüklenmez: `general-purpose` + `.claude/agents/*.md` metni prompt başına.
- Model ve sağlayıcı: `~/obsidian-vault/Projects/_sistem/sablonlar/ajan-kiti/MODELLER.md`. Claude'da: arama paralel `haiku`, kod `sonnet`, karmaşık iş `opus`, orkestratör en yeni/en güçlü model.

## Mekanik kapılar
- `git-kapisi.py`: alt ajanın git yazmasını engeller (`agent_id` varsa).
- `ajan-bitince-olc.sh`: alt ajan bitince değişen dosya sayısı + `make olc` karar satırı. Ajan ne derse desin gerçek sayı oradadır.
- `test-kalitesi.py`: boş/sabit/atlanmış testi `make olc` içinde kırar.
- `kanit.py` + `kanit-kapisi.py`: kanıt defteri BAYAT/KANITSIZ ya da değişen hedef kuralsızsa `make qa` ve `gh pr create|merge|ready` kalır.

## Context
- Kalıcı düzeltme aynı turda kurala çevrilir: projeye özgüyse `AGENTS.md` → "Tekrar eden hatalar", genelse Yadigar `propose`.
