#!/usr/bin/env python3
"""Kanıt defteri: "bu test bu kodu gerçekten koruyor" iddiasını kayda bağlar, kod değişince bayatlatır.

Kullanım (proje kökünde ya da altında):
  python3 .claude/kanit.py ekle <id> --ozellik "<yanlışlanabilir cümle>" --kapsar <yol>[,<yol>...] --komut "<test komutu>"
  python3 .claude/kanit.py kanitla <id> --dosya <üretim dosyası> --bul "<metin>" --degistir "<metin>" [--sure SN]
  python3 .claude/kanit.py durum
  python3 .claude/kanit.py sil <id>
  python3 .claude/kanit.py --self-test
Çıkış 0 = GEÇTİ, 1 = KALDI, 2 = kullanım hatası. Son satır karar satırıdır.

Dosyalar (.claude/kanit/, git'te izlenir; dal ile taşınır):
  defter.tsv      id, ozellik, kapsar, komut, hash, zaman, commit
  kirmizi/<id>.txt  testin ekilmiş hatada kırmızıya düştüğü koşu: başlık + çıktının son 200 satırı + çıktı özeti
  hedefler        mutasyon hedefi glob'ları (satır başına bir; # yorum). Değişen hedef dosya bir satırca kapsanmalı.

Bir satır TUTUYOR sayılır ancak: kapsamın (dosyalar + komut) özeti defterdekine eşit, kırmızı dosyası aynı komutu ve
aynı özeti taşıyor, çıktı elle düzenlenmemiş. Kapsamdaki tek bayt değişse satır BAYAT olur; yeniden `kanitla` gerekir.
`kanitla` sırası: komut temiz kodda yeşil koşmalı → hata ekilir (bul→degistir, dosyada tek eşleşme) → komut kırmızı
(çıkış ≠ 0 ya da zaman aşımı) koşmalı → dosya geri yüklenir → kanıt yazılır. Hata yakalanmazsa (HAYATTA) kanıt yazılmaz.

Sınırlar: ekilen hatayı ajan seçer; sözdizimini bozan mutasyon her testi kırar ve hiçbir şey kanıtlamaz, seçme.
Koşulu çevir, return/throw sil, sınırı ±1 kaydır. Kanıt imza değildir: elle yazılmış sahte kırmızı dosya ancak okuyan
fark eder. Mutasyon sırasında dosya diskte değişir; aynı ağaçta başka ajan koşmaz. Koşu ölürse sonraki çağrı geri yükler.
"""
import fnmatch
import hashlib
import json
import os
import re
import signal
import subprocess
import sys
import time

ALAN = ["id", "ozellik", "kapsar", "komut", "hash", "zaman", "commit"]
TEST_DOSYA = re.compile(
    r"(^|/)(tests?|__tests__|spec)/|(^|/)conftest\.py$|(^|/)test_[^/]*\.py$"
    r"|(Test\.(php|java|kt)|\.(test|spec)\.[cm]?[jt]sx?|_test\.(py|go)|_spec\.rb)$"
)
KOK = KDIR = ""


def dur(mesaj, kod=2):
    print(f"kanit: {mesaj}", file=sys.stderr)
    sys.exit(kod)


def git(*a):
    return subprocess.run(["git", *a], cwd=KOK, capture_output=True, text=True)


def dosyalar(kapsar):
    r = git("ls-files", "-co", "--exclude-standard", "-z", "--", *kapsar.split(","))
    return sorted(set(f for f in r.stdout.split("\0") if f))


def ozet(satir):
    h = hashlib.sha256(satir["komut"].encode())
    for f in dosyalar(satir["kapsar"]):
        p = os.path.join(KOK, f)
        icerik = open(p, "rb").read() if os.path.isfile(p) else b"<silindi>"
        h.update(f.encode() + b"\0" + hashlib.sha256(icerik).digest())
    return h.hexdigest()[:16]


def oku():
    p = os.path.join(KDIR, "defter.tsv")
    if not os.path.exists(p):
        return []
    satirlar = []
    for line in open(p, encoding="utf-8", newline="").read().split("\n")[1:]:
        if line.strip():
            parca = line.split("\t") + [""] * len(ALAN)
            satirlar.append(dict(zip(ALAN, parca)))
    return satirlar


def yaz(satirlar):
    os.makedirs(KDIR, exist_ok=True)
    temiz = lambda v: re.sub(r"[\t\r\n]+", " ", v)
    metin = "\t".join(ALAN) + "\n" + "".join("\t".join(temiz(s[a]) for a in ALAN) + "\n" for s in satirlar)
    open(os.path.join(KDIR, "defter.tsv"), "w", encoding="utf-8").write(metin)


def bul_satir(satirlar, id_):
    for s in satirlar:
        if s["id"] == id_:
            return s
    dur(f"'{id_}' defterde yok; önce `ekle`")


def kirmizi_oku(id_):
    p = os.path.join(KDIR, "kirmizi", f"{id_}.txt")
    if not os.path.exists(p):
        return None
    bas, _, govde = open(p, encoding="utf-8").read().partition("\n---\n")
    k = dict(line.split(": ", 1) for line in bas.splitlines() if ": " in line)
    k["gercek_ozet"] = hashlib.sha256(govde.encode()).hexdigest()[:16]
    return k


def kos(komut, sure):
    p = subprocess.Popen(["bash", "-c", komut], cwd=KOK, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, errors="replace", start_new_session=True)
    try:
        out, _ = p.communicate(timeout=sure)
        return p.returncode, out, False
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        try:
            out, _ = p.communicate(timeout=5)
        except subprocess.TimeoutExpired:  # setsid'li torun boruyu açık tutuyor; çıktısız dön
            p.stdout.close()
            out = ""
        return -9, out, True
    except BaseException:  # SIGTERM/Ctrl-C: test süreç grubu yetim kalmasın
        os.killpg(p.pid, signal.SIGKILL)
        raise


# Yedek .git içinde durur: izlenmez, worktree başına ayrıdır, .gitignore gerekmez.
YEDEK = lambda: os.path.join(git("rev-parse", "--absolute-git-dir").stdout.strip(), "kanit-yedek.json")


def geri_yukle():
    """Ölen bir mutasyon koşusunun bıraktığı dosyayı geri koyar; o arada elle düzenlendiyse dokunmaz."""
    if not os.path.exists(YEDEK()):
        return
    try:
        y = json.load(open(YEDEK(), encoding="utf-8"))
        yol = os.path.join(KOK, y["dosya"])
        simdi = open(yol, encoding="utf-8", newline="").read() if os.path.exists(yol) else None
    except (ValueError, KeyError, OSError) as e:
        os.replace(YEDEK(), YEDEK() + ".bozuk")
        print(f"kanit: mutasyon yedeği okunamadı ({e}); {YEDEK()}.bozuk dosyasına bakıp elle geri yükle", file=sys.stderr)
        return
    if simdi not in (y["icerik"], y.get("mutasyonlu")):
        os.replace(YEDEK(), YEDEK() + ".eski")
        print(f"kanit: {y['dosya']} mutasyondan sonra elle değişmiş, geri yüklenmedi; asıl içerik {YEDEK()}.eski", file=sys.stderr)
        return
    open(yol, "w", encoding="utf-8", newline="").write(y["icerik"])
    os.remove(YEDEK())
    if simdi != y["icerik"]:
        print(f"kanit: yarım kalmış mutasyon geri yüklendi: {y['dosya']}", file=sys.stderr)


def ekle(a):
    if not re.fullmatch(r"[\w.-]+", a.id):
        dur("id yalnız harf, rakam, . _ - içerir")
    if re.search(r"[\t\r\n\x0b\x0c\x85  ]", a.komut + a.kapsar):
        dur("komut ve kapsar tek satır olur (çok satırlı komutu betiğe ya da make hedefine koy)")
    if not dosyalar(a.kapsar):
        dur(f"kapsar hiçbir dosyaya eşleşmedi: {a.kapsar}")
    satirlar = [s for s in oku() if s["id"] != a.id]
    if len(satirlar) < len(oku()):
        print(f"not: '{a.id}' yeniden tanımlandı; eski kanıt geçersiz, `kanitla` gerekir")
    satirlar.append(dict(id=a.id, ozellik=a.ozellik, kapsar=a.kapsar, komut=a.komut, hash="", zaman="", commit=""))
    yaz(satirlar)
    print(f"KANIT: '{a.id}' eklendi (KOŞULMADI); sıradaki adım: kanitla")


def kanitla(a):
    satirlar = oku()
    s = bul_satir(satirlar, a.id)
    kapsam = dosyalar(s["kapsar"])
    if a.dosya not in kapsam:
        dur(f"{a.dosya} satırın kapsamında değil ({s['kapsar']})")
    if TEST_DOSYA.search(a.dosya):
        dur("hata test dosyasına değil, korunan üretim koduna ekilir")
    yol = os.path.join(KOK, a.dosya)
    asil = open(yol, encoding="utf-8", newline="").read()
    if asil.count(a.bul) != 1:
        dur(f"bul metni {a.dosya} içinde {asil.count(a.bul)} kez geçiyor; tek eşleşme gerekir")
    if a.bul == a.degistir:
        dur("degistir, bul ile aynı")
    once = ozet(s)

    t0 = time.time()
    rc, out, _ = kos(s["komut"], a.sure or 900)
    temiz_sure = time.time() - t0
    if rc != 0:
        print(out[-3000:])
        dur(f"komut temiz kodda kırmızı (çıkış {rc}); önce yeşile çek, kırmızı koşu kanıt sayılmaz", 1)

    sinir = a.sure or int(3 * temiz_sure + 5)
    mutasyonlu = asil.replace(a.bul, a.degistir)
    with open(YEDEK(), "w", encoding="utf-8") as f:
        json.dump({"dosya": a.dosya, "icerik": asil, "mutasyonlu": mutasyonlu}, f)
    try:
        open(yol, "w", encoding="utf-8", newline="").write(mutasyonlu)
        mrc, mout, zaman_asimi = kos(s["komut"], sinir)
    finally:
        open(yol, "w", encoding="utf-8", newline="").write(asil)
        os.remove(YEDEK())
    if hashlib.sha256(open(yol, "rb").read()).digest() != hashlib.sha256(asil.encode()).digest():
        dur(f"{a.dosya} geri yüklenemedi; elle kontrol et", 1)
    if mrc == 0:
        print(f"HAYATTA: '{a.id}' komutu ekilen hatayı yakalamadı ({a.dosya}: {a.bul!r} → {a.degistir!r}).")
        dur("eksik test; kanıt yazılmadı", 1)
    if ozet(s) != once:
        dur("kapsamdaki dosyalar koşu sırasında değişti; yeniden kanitla", 1)

    govde = "\n".join(mout.splitlines()[-200:]) + "\n"
    baslik = {
        "komut": s["komut"], "dosya": a.dosya, "bul": json.dumps(a.bul, ensure_ascii=False),
        "degistir": json.dumps(a.degistir, ensure_ascii=False), "hash": once,
        "temiz_cikis": "0", "kirmizi_cikis": "zaman aşımı" if zaman_asimi else str(mrc),
        "ozet": hashlib.sha256(govde.encode()).hexdigest()[:16],
    }
    os.makedirs(os.path.join(KDIR, "kirmizi"), exist_ok=True)
    metin = "".join(f"{k}: {v}\n" for k, v in baslik.items()) + "---\n" + govde
    open(os.path.join(KDIR, "kirmizi", f"{a.id}.txt"), "w", encoding="utf-8").write(metin)
    s.update(hash=once, zaman=time.strftime("%Y-%m-%dT%H:%M"), commit=git("rev-parse", "--short", "HEAD").stdout.strip())
    yaz(satirlar)
    print(f"KANIT: '{a.id}' TUTUYOR (ekilen hata çıkış {baslik['kirmizi_cikis']} ile yakalandı)")


def degisenler():
    # -z: boşluklu ve ASCII dışı adlar tırnaklanmadan, bölünmeden gelir.
    z = lambda *a: set(f for f in git(*a, "-z").stdout.split("\0") if f)
    ad = z("ls-files", "-o", "--exclude-standard")
    secili = lambda: sorted(f for f in ad if os.path.isfile(os.path.join(KOK, f)))
    for taban in ("origin/main", "origin/master", "main", "master"):
        r = git("merge-base", "HEAD", taban)
        if r.returncode == 0:
            ad |= z("diff", "--name-only", r.stdout.strip())
            return secili(), ""
    ad |= z("diff", "--name-only", "HEAD") if git("rev-parse", "-q", "--verify", "HEAD").returncode == 0 else z("ls-files", "-c")
    return secili(), " (taban dal yok; yalnız çalışma ağacı)"


def eslesir(f, g):
    # fnmatch'te * zaten / geçer; `**/` sıfır dizini de kapsasın diye bir de onsuz denenir.
    return fnmatch.fnmatch(f, g) or fnmatch.fnmatch(f, g.replace("**/", ""))


def durum(_a):
    sayac = {"TUTUYOR": 0, "BAYAT": 0, "KANITSIZ": 0, "KOŞULMADI": 0, "KURALSIZ": 0}
    kapsanan = set()
    for s in oku():
        kapsanan |= set(dosyalar(s["kapsar"]))
        k = kirmizi_oku(s["id"])
        if not s["hash"]:
            d = "KOŞULMADI"
        elif ozet(s) != s["hash"]:
            d = "BAYAT"
        elif not k or k.get("komut") != s["komut"] or k.get("hash") != s["hash"] or k.get("ozet") != k["gercek_ozet"]:
            d = "KANITSIZ"
        else:
            d = "TUTUYOR"
        sayac[d] += 1
        print(f"{d:9} {s['id']} — {s['ozellik']}")
    p = os.path.join(KDIR, "hedefler")
    globlar = [g.strip() for g in open(p, encoding="utf-8")] if os.path.exists(p) else []
    globlar = [g for g in globlar if g and not g.startswith("#")]
    if not globlar:
        print("not: hedef listesi boş (.claude/kanit/hedefler); kuralsız değişiklik denetlenmedi")
    else:
        degisen, not_ = degisenler()
        for f in degisen:
            if any(eslesir(f, g) for g in globlar) and f not in kapsanan:
                sayac["KURALSIZ"] += 1
                print(f"KURALSIZ  {f} — mutasyon hedefi değişti, kapsayan satır yok{not_}")
    kotu = {k: v for k, v in sayac.items() if v and k != "TUTUYOR"}
    if kotu:
        print("KANIT: KALDI (" + ", ".join(f"{v} {k}" for k, v in kotu.items()) + ")")
        sys.exit(1)
    print(f"KANIT: GEÇTİ ({sayac['TUTUYOR']} tutuyor)")


def sil(a):
    satirlar = oku()
    bul_satir(satirlar, a.id)
    yaz([s for s in satirlar if s["id"] != a.id])
    k = os.path.join(KDIR, "kirmizi", f"{a.id}.txt")
    if os.path.exists(k):
        os.remove(k)
    print(f"KANIT: '{a.id}' silindi")


def self_test():
    import shutil
    import tempfile

    d = tempfile.mkdtemp()
    try:
        def cli(*a):
            r = subprocess.run([sys.executable, os.path.abspath(__file__), *a], cwd=d, capture_output=True, text=True)
            return r.returncode, r.stdout + r.stderr

        def esit(beklenen, sonuc, adim):
            assert sonuc[0] == beklenen, f"{adim}: çıkış {sonuc[0]} != {beklenen}\n{sonuc[1]}"
            return sonuc[1]

        subprocess.run("git init -q && git config user.email t@t && git config user.name t", shell=True, cwd=d, check=True)
        os.makedirs(os.path.join(d, "src"))
        open(os.path.join(d, "src/odeme.py"), "w").write("def pay(n):\n    if n <= 0:\n        raise ValueError\n    return n\n")
        open(os.path.join(d, "test_odeme.py"), "w").write(
            "import sys; sys.path.insert(0, 'src')\nfrom odeme import pay\nassert pay(5) == 5\n"
            "try:\n    pay(0)\n    raise SystemExit(1)\nexcept ValueError:\n    pass\n")
        os.makedirs(os.path.join(d, ".claude/kanit"))
        open(os.path.join(d, ".claude/kanit/hedefler"), "w").write("# yorum\nsrc/*\n")
        assert "KURALSIZ" in esit(1, cli("durum"), "taban yok, izlenmeyen dizindeki hedef")
        subprocess.run("git add -A && git commit -qm ilk", shell=True, cwd=d, check=True)
        komut = f"{sys.executable} test_odeme.py"

        esit(0, cli("durum"), "boş defter, değişiklik yok")
        open(os.path.join(d, "src/odeme.py"), "a").write("# dokunuldu\n")
        assert "KURALSIZ" in esit(1, cli("durum"), "hedef değişti, satır yok")
        esit(2, cli("ekle", "x", "--ozellik", "o", "--kapsar", "yok/", "--komut", komut), "boş kapsam")
        esit(0, cli("ekle", "pay", "--ozellik", "pay sıfır ve negatifi reddeder", "--kapsar", "src/odeme.py,test_odeme.py", "--komut", komut), "ekle")
        assert "KOŞULMADI" in esit(1, cli("durum"), "koşulmadı")
        esit(2, cli("kanitla", "pay", "--dosya", "test_odeme.py", "--bul", "5", "--degistir", "6"), "test dosyasına mutasyon")
        esit(2, cli("kanitla", "pay", "--dosya", "src/odeme.py", "--bul", "n", "--degistir", "m"), "çok eşleşme")
        # Hayatta kalan mutasyon: testin denemediği bir dal (n > 100 hiç yok) -> sınırı gevşetmek ölmez.
        open(os.path.join(d, "src/odeme.py"), "a").write("def ust(n):\n    return n > 100\n")
        out = esit(1, cli("kanitla", "pay", "--dosya", "src/odeme.py", "--bul", "n > 100", "--degistir", "n > 101"), "hayatta")
        assert "HAYATTA" in out and "n > 100" in open(os.path.join(d, "src/odeme.py")).read(), "hayatta: geri yüklenmedi"
        assert "KOŞULMADI" in cli("durum")[1], "hayatta kalan mutasyon kanıt yazmamalı"
        assert "TUTUYOR" in esit(0, cli("kanitla", "pay", "--dosya", "src/odeme.py", "--bul", "n <= 0", "--degistir", "n < 0"), "öldü")
        assert "n <= 0" in open(os.path.join(d, "src/odeme.py")).read(), "öldü: geri yüklenmedi"
        assert "GEÇTİ (1 tutuyor)" in esit(0, cli("durum"), "tutuyor")
        open(os.path.join(d, "test_odeme.py"), "a").write("# test zayıfladı\n")
        assert "BAYAT" in esit(1, cli("durum"), "test değişti")
        esit(0, cli("kanitla", "pay", "--dosya", "src/odeme.py", "--bul", "n <= 0", "--degistir", "n < 0"), "yeniden kanıt")
        k = os.path.join(d, ".claude/kanit/kirmizi/pay.txt")
        open(k, "a").write("elle eklendi\n")
        assert "KANITSIZ" in esit(1, cli("durum"), "elle düzenlenmiş kırmızı")
        esit(0, cli("kanitla", "pay", "--dosya", "src/odeme.py", "--bul", "n <= 0", "--degistir", "n < 0"), "kanıt onarıldı")
        # Ölen koşu: yedek kalmış, dosya mutasyonlu -> sonraki çağrı geri yükler.
        yedek = os.path.join(d, ".git/kanit-yedek.json")
        asil = open(os.path.join(d, "src/odeme.py")).read()
        json.dump({"dosya": "src/odeme.py", "icerik": asil, "mutasyonlu": "bozuk\n"}, open(yedek, "w"))
        open(os.path.join(d, "src/odeme.py"), "w").write("bozuk\n")
        assert "geri yüklendi" in esit(0, cli("durum"), "yarım koşu geri yüklendi")
        # Çöküşten sonra elle düzenlenmiş dosyanın üstüne yazılmaz.
        json.dump({"dosya": "src/odeme.py", "icerik": "eski\n", "mutasyonlu": "bozuk\n"}, open(yedek, "w"))
        assert "elle değişmiş" in cli("durum")[1] and open(os.path.join(d, "src/odeme.py")).read() == asil, "elle düzenleme ezildi"
        open(yedek, "w").write('{"dosya": "src/od')
        assert "okunamadı" in cli("durum")[1] and not os.path.exists(yedek), "bozuk yedek kapıyı kilitledi"
        # Boşluklu / Türkçe adlı hedef ve `**/` glob kuralsız değişiklikten kaçmaz.
        open(os.path.join(d, ".claude/kanit/hedefler"), "a").write("lib/**/*.py\n")
        os.makedirs(os.path.join(d, "src/a dir"))
        open(os.path.join(d, "src/a dir/ö.py"), "w").write("x\n")
        os.makedirs(os.path.join(d, "lib"))
        open(os.path.join(d, "lib/c.py"), "w").write("x\n")
        out = esit(1, cli("durum"), "boşluklu/Türkçe ad ve ** glob")
        assert "src/a dir/ö.py" in out and "lib/c.py" in out, out
        shutil.rmtree(os.path.join(d, "src/a dir"))
        shutil.rmtree(os.path.join(d, "lib"))
        esit(2, cli("ekle", "y", "--ozellik", "o", "--kapsar", "src/odeme.py", "--komut", "echo a\nexit 3"), "çok satırlı komut")
        esit(0, cli("ekle", "kirik", "--ozellik", "o", "--kapsar", "src/odeme.py", "--komut", "false"), "kırık ekle")
        esit(1, cli("kanitla", "kirik", "--dosya", "src/odeme.py", "--bul", "n <= 0", "--degistir", "n < 0"), "temiz kodda kırmızı")
        esit(0, cli("sil", "kirik"), "sil")
        assert "GEÇTİ" in esit(0, cli("durum"), "son durum")
    finally:
        shutil.rmtree(d)
    print("KANIT self-test: GEÇTİ")


def main():
    global KOK, KDIR
    import argparse

    if "--self-test" in sys.argv:
        return self_test()
    r = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    if r.returncode:
        dur("git deposu değil")
    KOK = r.stdout.strip()
    KDIR = os.path.join(KOK, ".claude", "kanit")
    geri_yukle()
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda *_: sys.exit(1))  # finally bloğu dosyayı geri koysun

    ap = argparse.ArgumentParser(prog="kanit.py")
    alt = ap.add_subparsers(dest="komut_adi", required=True)
    e = alt.add_parser("ekle")
    e.add_argument("id")
    e.add_argument("--ozellik", required=True)
    e.add_argument("--kapsar", required=True)
    e.add_argument("--komut", required=True)
    k = alt.add_parser("kanitla")
    k.add_argument("id")
    k.add_argument("--dosya", required=True)
    k.add_argument("--bul", required=True)
    k.add_argument("--degistir", required=True)
    k.add_argument("--sure", type=int)
    alt.add_parser("durum")
    alt.add_parser("sil").add_argument("id")
    a = ap.parse_args()
    {"ekle": ekle, "kanitla": kanitla, "durum": durum, "sil": sil}[a.komut_adi](a)


if __name__ == "__main__":
    main()
