# AGENTS.md
<!-- Bakım: ≤200 satır, kontrol edilebilir cümle, vurgu yok. Kodda bulunan bilgi yazılmaz. Adım sırası yalnız sıra önemliyse yazılır; gerisi hedef + neden + bitti ölçütü.
Tekrar çiğnenen kural hook'a/teste taşınır, buradan silinir. Gerekçeler kit DEGISIKLIK.md'de. -->

Tek kural kaynağı; Claude Code, AGY, OpenCode ve alt ajanlar okur.
Duruma özgü ayrıntı (Docker/colima, worktree, gizli bilgi): `.claude/ops.md`, ilgili işte oku.

## Proje
- Amaç: macOS ve Windows'ta yerel PHP / nginx / MariaDB / dnsmasq / mkcert yığınını yöneten masaüstü uygulaması; kullanıcı yerel site geliştiren kişi.
- Stack: Tauri 2 (Rust 2021, `src-tauri/`), React 19 + TypeScript 5.9 + zustand + Tailwind 4 (`src/`), Vite 7, pnpm 10.29.3. Veritabanı yok; ayar `settings.toml`, gizli anahtar işletim sistemi anahtar zincirinde.
- Yayın: `v*` etiketi → `.github/workflows/release.yml` → GitHub Release (macOS ARM64 + Windows x64, updater imzalı). Sürüm dört dosyada artar: `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` (`lokcal-dev` girdisi). Belge sitesi: `docs/` → GitHub Pages.
- Bu projede kullanılmaz, önerme: arayüzü Rust UI kütüphanesine taşımak, kullanılmayan Tauri eklentisi/capability eklemek, indirilen dosyayı SHA-256 sabitlemeden çalıştırmak.

## Komutlar (Docker içinde; host'a paket kurulmaz)
- Hızlı kapı (≤30 sn, host'ta, araç gerektirmez): `make olc` → çakışma işareti, JSON, CSP/capability/action-pin/indirme kuralları, test kalitesi
- Tam kapı (bitti demeden önce): `make qa` → `Dockerfile.qa` içinde lint, vitest, build, clippy `-D warnings`, `cargo test`, kanıt defteri. Ağır koşu Linux worker'da; Mac'te başlatmadan önce sor.
- Tek Rust testi: konteynerde `cd src-tauri && cargo test --locked <ad>` · tek frontend testi: `pnpm test -- <dosya>`
- Linux konteyneri yalnız `not(macos, windows)` dallarını derler; macOS ve Windows kodu CI matrisinde (`.github/workflows/ci.yml`) derlenir ve test edilir. PR'da üç işletim sistemi de yeşil olmadan merge yok.

## Test (bitti tanımının parçası)
- Mantık değişikliği en az bir test bırakır. Test önce kırmızı koşar; kırmızı karar satırı rapora girer, yoksa test yazılmamış sayılır.
- Testin içi dolu olur: `make olc` içindeki `.claude/test-kalitesi.py` assert'siz, her koşulda doğru (`assertTrue(true)`), yalnız mock sayan, koşulsuz skip/todo ve `.only` testi kapıda kırar; 0 test bulursa da kırar. Bilerek istisna: test gövdesine `test-kalitesi: yoksay <gerekçe>`.
- Test davranışı doğrular, uygulamayı aynalamaz: beklenen değer elle yazılır (literal), koddaki formülle hesaplanmaz. Testi geçirmek için kodda teste özel dal, testte gevşetilmiş assert, silinmiş/atlanmış test yasak.
- Kanıt defteri (`.claude/kanit.py`, başlığı kullanımı anlatır): mutasyon hedefi dosyaya dokunan iş, o dosyayı kapsayan satırı TUTUYOR görmeden bitmez. Satır: `ekle <id> --ozellik "<yanlışlanabilir cümle>" --kapsar <kod,test> --komut "<yalnız ilgili testler>"`; kanıt: `kanitla <id> --dosya … --bul … --degistir …` (koşulu çevir, return/throw sil, sınırı ±1; sözdizimini bozma). HAYATTA = eksik test. Kapsamda tek bayt değişirse satır BAYAT olur, yeniden kanıtlanır. `make qa` ve `gh pr create|merge` `kanit.py durum` GEÇTİ ister (hook).
  Mutasyon hedefleri: `.claude/kanit/hedefler` (indirme doğrulama, yol/alan adı doğrulama, anahtar saklama, AI araç onayı)
- "Hiçbir X kaybolmaz / iki kez olmaz" kuralının testi değişmezi sınar (toplam, tekrarlanan olay, rastgele dizi), tek senaryoyu değil.
- Saat ve takvime bağlı test saati sabitler. Süre eşiği yerine sorgu/adım sayısı ölçülür; süre şartsa normalin ≥10 katı.
- Dış servis imzası (webhook HMAC, ödeme callback'i) resmi SDK kaynağından okunur; test literal imza dizesiyle sabitlenir.
- Dalda görülen kırmızı "benim işimden bağımsız" denmeden önce aynı test `main`'de koşulur.

## Doğrulama
- Kapı ve çıktı üreten her betik (rapor, PDF, paket, build) `set -eo pipefail` ile başlar; karar satırı çıkış kodundan türer. Yeni kapıyı bir kez bilerek kırmızıya düşürüp dene. Teslim öncesi bu turda eklenen bir ifadeyi çıktıda ara.
- `make qa`, `olc`'yi de koşar ve `python3 .claude/kanit.py durum` ile biter (CI yalnız `qa` koşsa da test kalitesi ve kanıt kapısı çalışır).
- Rust testleri modül içinde (`#[cfg(test)] mod tests`), frontend testleri `tests/*.test.ts`. `test-kalitesi.py` yalnız `tests/` dizinini tarar; Rust testinin içi review'da okunur.
- UI değişikliği gerçek uygulamada (`pnpm tauri dev`, macOS) görülmeden doğrulanmış sayılmaz; görülemediyse raporda "çalıştırılmadı" yazılır.
- İkinci review (büyük ya da riskli diff'te, bitişte bir kez): bağımsız alt ajan (taze context, yalnız okur; diff + kabul ölçütü). Diff tabanı `git merge-base origin/main HEAD`. Bulguyu kodda doğrula; düzeltmesi de dar review'dan geçer. Stil bulgusu atlanır.
- Release öncesi `git pull`. Etiket sonrası release workflow'u yeşil ve `latest.json` yeni sürümü göstermeden bitti denmez.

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
- Akış: dal → değişiklik → `make qa` → commit → PR → `gh pr checks` (ayrı komut, üç işletim sistemi) → merge → sürüm artışı → etiket → release workflow doğrulaması. Doğrulama iş bitince bir kez, kabul ölçütüne karşı yapılır; ara adımlarda ayrı review turu açılmaz. `dogrulayici` mutasyon hedefi dosyaya ya da para/yetki/güvenlik yoluna dokunan işte koşar; kanıt defteri satırlarını o yazar ve kanıtlar.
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
- Güven sınırı webview'dir: her `#[tauri::command]` argümanı güvenilmez. Kabuk dizesine, `osascript`/PowerShell komutuna, nginx/php/dnsmasq config'ine ya da dosya yoluna giden değer önce doğrulanır (`utils::validate_domain`, `PhpManager::validate_version`, `SiteManager` doğrulayıcıları).
- İndirilip çalıştırılan her dosya sürüm + SHA-256 ile sabitlenir (`DownloadManager::download_file(..., Some(sha256))`); sürüm ve özet birlikte güncellenir.
- Capability ve CSP yalnız arayüzün gerçekten çağırdığı kadar açılır; `make olc` genişlemeyi kırar.
- Platform kodu `#[cfg(target_os)]` ile ayrılır; bir imza değişince üç varyant (macOS, Windows, diğer) birlikte güncellenir.
- Servisler yalnız `127.0.0.1` dinler.
- Gizli değer ekrana/loga/commit'e basılmaz. Ayrıntı `.claude/ops.md`.

## LLM / AI
- Model çağrıları tek modülden (`src-tauri/src/services/ai_service.rs`, OpenRouter); model ID ve sistem istemi ayarlarda.
- Model çıktısı güvenilmez veri: araç argümanı ayrıştırılamıyorsa hata döner, varsayılana düşülmez. Durum değiştiren araç (`start_service`, `stop_service`, `create_site`, `delete_site`, `write_file`, bilinmeyen ad) kullanıcı onayı olmadan çalışmaz (`src/stores/aiStore.ts`). Yeni araç eklenince salt-okur listesi bilinçli güncellenir.
- Markdown çıktısında ham HTML yok; bağlantı sistem tarayıcısında açılır, uzak görsel yüklenmez.
- Bağlantı ve okuma zaman aşımı var. Testte gerçek API çağrısı yok.

## Hafıza (Yadigar MCP)
- İş başında `search` (görev, kullanıcının kelimeleriyle); işe yarayan anıya `note_used`.
- Kalıcı tercih/düzeltme: `propose`. Anlamlı iş sonunda bir kez `record_trajectory` (ders cümlesi: "X yap, çünkü Y").
- Projeye özgü kayıtta `namespace: <repo-dizin-adı>`; genel tercihlerde namespace yok. Gizli bilgi yazılmaz.
- Yadigar bağlı değilse işi bekletme; raporda belirt.

## Onay gereken
Force push · git geçmişi yeniden yazma · updater imza anahtarını değiştirme (eski kurulumlar güncelleme alamaz) · kullanıcı verisi silen değişiklik. Bunlar dışında sorma: düzeltme → PR → merge → sürüm artışı → etiket otonomdur.

## Tekrar eden hatalar
<!-- tarih — hata — doğrusu. En fazla 15 madde; eskiyen hook'a/teste taşınır. -->
- 2026-12-15 — Windows PHP indirme adresleri sabit yama sürümüyle yazılmıştı, dördü de 404 oldu — php.net eski yamayı `releases/archives/` altına taşır; önce `releases/`, sonra `archives/` denenir, sürüm `releases.json`'daki SHA-256 ile birlikte güncellenir.
- 2026-12-15 — Açılışta güncelleme denetimi webview `fetch` ön kontrolüne bağlıydı; GitHub CORS başlığı vermediği için denetim hiç çalışmadı — dış HTTP isteği webview'den değil Rust tarafından yapılır.
- 2026-12-15 — macOS'ta `Command::new("brew")`: Finder'dan açılan uygulamanın PATH'inde Homebrew yok — `utils::brew_path()` kullanılır.
