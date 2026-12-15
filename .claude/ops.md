# Operasyon notları (ilgili işte oku)
<!-- AGENTS.md'den taşındı (2026-12-06): her oturumda yüklenmesi gerekmeyen, duruma özgü ayrıntı. -->

## Docker / colima
- colima yalnız `$HOME`'u bağlar: bind-mount edilecek geçici kopya/worktree `/tmp` değil `~/.cache/<ad>` altında açılır.
- VM belleği paylaşılır: paralel test koşusunda MySQL 137 ile ölür. db'ye `restart: unless-stopped` ve küçük `--innodb-buffer-pool-size`.
- Ağır kapı hedefleri (`qa`/`test`/`e2e`) çekirdek kilidiyle sıralanır: Linux `flock ~/.cache/<proje>/qa.flock <komut>`, macOS `lockf ~/.cache/<proje>/qa.flock <komut>`. `mkdir` + `trap rmdir` kilidi kullanma: sarmalayıcı ölünce kilit bırakılır ama kapı yetim koşar, biten koşu başkasının kilidini siler (2026-12-11 Yadigar: üç `make qa` aynı anda). Kilidi elle silme. Arka plan timeout ≥30 dk.
- bb worktree'inde açılan stack iş bitince `docker compose -p <ad> down -v`; root sahipli `vendor/`, `node_modules`, build konteyner içinden silinir (kalıcısı `.bb-env-teardown.sh`). Yoksa bb teardown `EACCES` ile takılır.
- colima DNS'i konteynerde `SERVFAIL`/`EAI_AGAIN` verirse konteynere `--dns 1.1.1.1` ver; ağ kaynaklı kapı hatası kod hatası değildir. <!-- O-c0d5eebf, onay 2026-12-10 -->
- Toplu `docker ps -q | xargs docker kill` yasak: makinedeki diğer projeleri de durdurur.

## Worktree / git
- Alt ajan worktree'sini ana oturum açar: `git worktree add .wt/<is> -b <dal> <taban>` (sandbox dışı). `.wt/` → `$(git rev-parse --git-common-dir)/info/exclude`. Merge sonrası kaldırılır.
- bb dalı adı uzaktakinden farklıysa `git push origin HEAD:<uzak-dal>`.
- Yeni projede özel uzak repo ilk commit'le açılır. Uzak repo yoksa her birleştirmeden sonra `git bundle create` çıktısı ikinci makineye kopyalanır.
- Uzun orkestrasyonda durum, brief ve işçi çıktısı `plans/` altında; `/tmp` yeniden başlatmada silinir.
- Taşıma/yeniden yazımda eski uygulama referans konteyner olarak kalır; aynı tohum veriyle aynı istekler ikisine atılıp fark ölçülür.

## Gizli bilgi
- Anahtar: `security find-generic-password -s <tam-servis-adi> -w`. Sormadan önce Keychain'e ve proje dizinine (`.env`, deploy bilgi dosyası) bak.
- Değer ekrana/loga/commit'e basılmaz; repoda yalnız `.env.example`. Anahtar gösteren panelin ekran görüntüsü alınmaz; değer betikle Keychain'e yazılır, yalnız uzunluk/önek doğrulanır.
- Repo public olacaksa geçmiş ayrı klonda filtrelenir; force push eski commit'i SHA ile erişilebilir bırakır, repo silinip yeniden açılır.
