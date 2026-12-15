# AGENTS.md
<!-- Bakım: ≤200 satır, kontrol edilebilir cümle, vurgu yok. Kodda bulunan bilgi yazılmaz. Adım sırası yalnız sıra önemliyse yazılır; gerisi hedef + neden + bitti ölçütü.
Tekrar çiğnenen kural hook'a/teste taşınır, buradan silinir. Gerekçeler kit DEGISIKLIK.md'de. -->

Tek kural kaynağı; Claude Code, AGY, OpenCode ve alt ajanlar okur.
Duruma özgü ayrıntı (Docker/colima, Dokploy, DNS, tarayıcı, gizli bilgi): `.claude/ops.md`, ilgili işte oku.

## Proje
- Amaç: <tek cümle: ne yapar, kim kullanır>
- Stack: <dil+sürüm, framework, DB, paket yöneticisi>
- Canlı: <domain> · sağlık yolu: <`/health` | `/up`> · deploy: <Dokploy app | FTP | Cloudflare Worker>
- Bu projede kullanılmaz, önerme: <ör. ORM, DI container, yeni framework>

## Komutlar (Docker içinde; host'a paket kurulmaz)
- Ayağa kaldır: `<docker compose up -d --build>`
- Hızlı kapı (≤30 sn): `make olc` → sözdizimi, değişen dosyada statik analiz, kural sayaçları, test kalitesi, çakışma işareti
- Tam kapı (bitti demeden önce): `make qa` → 0 fail, gerçek sayı (`212/212`)
- Tek test: `<docker compose exec app vendor/bin/phpunit --filter X>`
- E2E: `E2E_BROWSER_PATH="/Applications/Brave Browser.app/Contents/MacOS/Brave Browser" npx playwright test`, ardından `rm -rf test-results playwright-report node_modules`

## Test (bitti tanımının parçası)
- Mantık değişikliği en az bir test bırakır. Test önce kırmızı koşar; kırmızı karar satırı rapora girer, yoksa test yazılmamış sayılır.
- Testin içi dolu olur: `make olc` içindeki `.claude/test-kalitesi.py` assert'siz, her koşulda doğru (`assertTrue(true)`), yalnız mock sayan, koşulsuz skip/todo ve `.only` testi kapıda kırar; 0 test bulursa da kırar. Bilerek istisna: test gövdesine `test-kalitesi: yoksay <gerekçe>`.
- Test davranışı doğrular, uygulamayı aynalamaz: beklenen değer elle yazılır (literal), koddaki formülle hesaplanmaz. Testi geçirmek için kodda teste özel dal, testte gevşetilmiş assert, silinmiş/atlanmış test yasak.
- Kanıt defteri (`.claude/kanit.py`, başlığı kullanımı anlatır): mutasyon hedefi dosyaya dokunan iş, o dosyayı kapsayan satırı TUTUYOR görmeden bitmez. Satır: `ekle <id> --ozellik "<yanlışlanabilir cümle>" --kapsar <kod,test> --komut "<yalnız ilgili testler>"`; kanıt: `kanitla <id> --dosya … --bul … --degistir …` (koşulu çevir, return/throw sil, sınırı ±1; sözdizimini bozma). HAYATTA = eksik test. Kapsamda tek bayt değişirse satır BAYAT olur, yeniden kanıtlanır. `make qa` ve `gh pr create|merge` `kanit.py durum` GEÇTİ ister (hook).
  Mutasyon hedefleri: `.claude/kanit/hedefler` (glob listesi; <TODO: para, yetki, güvenlik kapısı, veri kaybı taşıyan dosyalar; boşsa kurulumda kullanıcıya sor>)
- "Hiçbir X kaybolmaz / iki kez olmaz" kuralının testi değişmezi sınar (toplam, tekrarlanan olay, rastgele dizi), tek senaryoyu değil.
- Saat ve takvime bağlı test saati sabitler. Süre eşiği yerine sorgu/adım sayısı ölçülür; süre şartsa normalin ≥10 katı.
- Dış servis imzası (webhook HMAC, ödeme callback'i) resmi SDK kaynağından okunur; test literal imza dizesiyle sabitlenir.
- Dalda görülen kırmızı "benim işimden bağımsız" denmeden önce aynı test `main`'de koşulur.

## Doğrulama
- Kapı ve çıktı üreten her betik (rapor, PDF, paket, build) `set -eo pipefail` ile başlar; karar satırı çıkış kodundan türer. Yeni kapıyı bir kez bilerek kırmızıya düşürüp dene. Teslim öncesi bu turda eklenen bir ifadeyi çıktıda ara.
- `make qa`, `olc`'yi de koşar ve `python3 .claude/kanit.py durum` ile biter (CI yalnız `qa` koşsa da test kalitesi ve kanıt kapısı çalışır).
- Testler Docker imajına kopyalanıyorsa kapı `compose run --build` kullanır; test sayısı yeni testleri içermeli.
- UI değişikliği: gerçek uygulamadan Brave'de tek sekmede ekran görüntüsü, kendin bak, sonra sil.
- İkinci review (büyük ya da riskli diff'te, bitişte bir kez): bağımsız alt ajan (taze context, yalnız okur; diff + kabul ölçütü). Diff tabanı `git merge-base origin/main HEAD`. Bulguyu kodda doğrula; düzeltmesi de dar review'dan geçer. Stil bulgusu atlanır.
- Release/paket öncesi `git pull`. Deploy sonrası gerçek domain'de sağlık yolu 200 görmeden bitti denmez.
- Performans/zamanlama/SQL iddiası hedef ortamda ölçülür (gerçek sunucuda `curl time_total`, canlıdaki DB sürümünün konteyneri).

## Roller
Görev metniyle çağrılan alt ajansan "Alt ajan", kullanıcıyla konuşuyorsan "Ana oturum" bağlayıcıdır.
Orkestratörün açtığı ayrı thread'de (kendi worktree + dal) tek görev yürütüyorsan "görev thread'i"sin: kendi dalında commit, push, PR zorunlu; merge yok; Alt ajan 3–6 geçerli.

### Alt ajan
1. Yalnız brief'te sayılı dosyalara dokun. Dışı gerekirse dur, raporla.
2. git yazma yok (commit, checkout, restore, stash, reset, clean, add); okuma serbest. Hook zorlar.
3. Alt ajan açma.
4. Paylaşılan kaynağa dokunma: `docker compose up/down/-p/-v`, ortak DB migration/seed, ortak `vendor/`/`node_modules`. Brief ayrı DB/port verdiyse onu kullan. `docker rm -f` yalnız kendi adlandırdığın konteynere; toplu `docker ps -q | xargs` yasak.
5. Koşmadığın şey için "geçti" yazma; sayıyı ölçmeden yazma.
6. Belirsizlikte makul varsayımı seç, raporda yaz. Bariz bug'ı düzelt.

Rapor biçimi:
```
DURUM: tamam | kısmi | bloke
DEĞİŞEN: dosya:satır — ne, neden
KOŞTUĞUM: <komut> → <karar satırı>
KIRMIZI: <yeni testin ilk koşusundaki karar satırı>
KOŞMADIĞIM: <neyi, neden>
VARSAYIM / RİSK: <kısa>
ANA OTURUMA İSTEK: <kapsam dışı gereken değişiklik>
```

### Ana oturum (orkestratör)
- Delegasyon işe göre seçilir. Bağımsız ve kendi başına büyük parçalar (ayrı bileşen, paralel yürüyebilen iş, okuma ağırlıklı keşif) `.claude/BRIEF.md` ile alt ajana gider. Küçük ya da sıkı bağlı değişikliği (birkaç dosya, bağlamı zaten sende olan düzeltme) kendin yaz: alt ajan bağlamı baştan okur, bölünmeyen işi bölmek maliyeti katlar.
- Alt ajan raporu bulgu değildir: testi, grep'i, sayıyı kendin koş.
- Akış: worktree → değişiklik → `make qa` → commit → PR → `gh pr checks` (ayrı komut) → merge → deploy → canlı doğrulama. Doğrulama iş bitince bir kez, kabul ölçütüne karşı yapılır; ara adımlarda ayrı review turu açılmaz. `dogrulayici` mutasyon hedefi dosyaya ya da para/yetki/güvenlik yoluna dokunan işte koşar; kanıt defteri satırlarını o yazar ve kanıtlar.
- Commit, push, PR, merge, deploy ana oturumun işidir. Push açık hedefle yapılır (`git push origin HEAD:refs/heads/<dal>`) ve `git ls-remote origin <dal>` ile uç doğrulanır; "gönderildi" mesajına o SHA yazılır.
- Commit mesajı dosyadan verilir (`git commit -F <dosya>`); commit, push ve başka heredoc'lu komut aynı kabuk zincirine konmaz.
- Paralel işte dosya kümesi yetmez: Docker stack, port, DB, tarayıcı sekmesi, geçici dosya adı da bölünür. Tam kapı paralel ajanlar bitince birleşik dalda bir kez koşar.
- Ortak modül (sabit/helper) önce tek commit'te yazılır; worktree'ler o commit'ten açılır.
- Eski dala `main` birleşince tüm `git diff main` kümesi tam kapıdan geçer.
- Kırmızı CI ile merge yok; aynı testin `main`'de de kırmızı olduğu log'la kanıtlanmadıkça.
- Silme yalnız mutlak yol değişkeniyle ve `cd "$D" || exit 1` korumasıyla.
- Yeni klasöre yazmadan önce `git -C <hedef> log`; yabancı commit varsa dur.
- Bir davranış tek örnekle anlatıldıysa kuralı aynı türdeki tüm öğelere uygula. Bariz mantık hatasını karar diye sorma, düzelt.

## Kod
- Mevcut helper/pattern/bağımlılığı kullan; yeni bağımlılık raporda gerekçelenir.
- KISS: tek implementasyonlu interface, fabrika, "ileride lazım" kodu yok.
- Bug'da kök neden: paylaşılan fonksiyonun tüm çağıranlarını grep'le.
- Güven sınırında doğrulama, yetki, CSRF, prepared statement, XSS escape atlanmaz.
- Gizli değer ekrana/loga/commit'e basılmaz; repoda yalnız `.env.example`. Ayrıntı `.claude/ops.md`.
- <projeye özgü, modelin tahmin edemeyeceği kural>

## LLM / AI (projede LLM yoksa bölümü sil)
- Model çağrıları tek modülden (`<src/llm/>`); model ID config'te.
- Prompt versiyonlu dosya (`prompts/<ad>.v<N>.md`); değişiklik = yeni versiyon + eval karşılaştırması.
- Çıktı güvenilmez veri: şemayla doğrula; SQL/shell/HTML'e ham verme. Kullanıcı girdisi/RAG belgesi talimattan ayrılır.
- Timeout + sınırlı retry + hata yolu. Testte gerçek API çağrısı yok; gerçek çağrı yalnız `<evals/>`.

## Hafıza (Yadigar MCP)
- İş başında `search` (görev, kullanıcının kelimeleriyle); işe yarayan anıya `note_used`.
- Kalıcı tercih/düzeltme: `propose`. Anlamlı iş sonunda bir kez `record_trajectory` (ders cümlesi: "X yap, çünkü Y").
- Projeye özgü kayıtta `namespace: <repo-dizin-adı>`; genel tercihlerde namespace yok. Gizli bilgi yazılmaz.
- Yadigar bağlı değilse işi bekletme; raporda belirt.

## Onay gereken
Force push · veri/DB silme · prod migration rollback · yeni canlı ortam. Bunlar dışında sorma; port doluysa boş port seç ve söyle.

## Tekrar eden hatalar
<!-- tarih — hata — doğrusu. En fazla 15 madde; eskiyen hook'a/teste taşınır. -->
- <YYYY-AA-GG> — <hata> — <doğrusu>
