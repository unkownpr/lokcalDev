#!/usr/bin/env python3
"""Test kalitesi kapısı: testin içi dolu mu, gerçekten bir şey doğruluyor mu.

Kullanım: python3 .claude/test-kalitesi.py [dizin ...]   (varsayılan: tests test __tests__ spec)
          python3 .claude/test-kalitesi.py --self-test
Çıkış 0 = GEÇTİ, 1 = KALDI. Son satır karar satırıdır; "make olc" bunu çağırır.

Yakaladığı (her biri sorun sayılır):
  assert-yok   test gövdesinde hiç assert/expect yok
  sabit-assert her koşulda doğru assert: assertTrue(true), expect(true).toBe(true), assert True
  yalniz-mock  tek doğrulama mock çağrı sayımı (toHaveBeenCalled, assert_called, shouldReceive);
               spy ile yan etki doğrulamak meşruysa yoksay işaretiyle gerekçelendir
  only         it.only/test.only diğer testleri susturur
  0 test       hiç test bulunmazsa (yanlış dizin, desteklenmeyen biçim) kapı kalır
  atlanmis     skip/todo/incomplete işaretli test
Bilerek istisna: test gövdesine "test-kalitesi: yoksay <gerekçe>" yorumu yaz.
Sınır: regex + parantez sayımı (Python'da ast). Dize içindeki süslü parantez sayımı bozabilir;
yanlış alarmda yoksay işaretini kullan.
Yalnız TEST dosyalarının olduğu dizini ver: betik verilen dizindeki her dosyadan "assert içeren yardımcı" adı toplar;
üretim kodu da taranırsa oradaki adlar (api, call, _login…) boş testi geçmiş gösterir. Karışık dizinde test dosyalarını
geçici dizine kopyalayıp onu ver. JS regex değişmezindeki tek tırnak (/['"]/) gövdeyi erken keser: yanlış assert-yok.
"""
import ast
import os
import re
import sys

ASSERT_TEMEL = r"\w*(?:assert|Assert)\w*\s*\(|\b\w*(?:expect|Expect)\w*\s*\(|\$this->see\w*\(|\b\w*(?:fail|Fail)\s*\(|\bpytest\.raises\b|\bassert\b|\.should\w*\b|\bt\.(?:is|deepEqual|throws\w*|true|false)\("
# Projeye özgü doğrulayıcı (trait/ortak helper başka dosyadaysa): TEST_KALITESI_ASSERT='\bkontrolEt\('
ASSERT = re.compile(ASSERT_TEMEL + ("|" + os.environ["TEST_KALITESI_ASSERT"] if os.environ.get("TEST_KALITESI_ASSERT") else ""))
MOCK = re.compile(r"(?:expect\s*\([^()]*\)\s*\.\s*(?:not\s*\.\s*)?)?toHaveBeenCalled\w*\([^()]*\)|\w+\.assert_called\w*\([^()]*\)|\w+\.assert_any_call\([^()]*\)|\w+\.assert_has_calls\([^()]*\)|->shouldReceive\(|->shouldHaveReceived\(|->expects\(|Mockery::")
SABIT = re.compile(
    r"(?:\$this->|self\.)?assert(?:True|Equals|Same)?\s*\(\s*(?:true|(\d+)\s*,\s*\1|true\s*,\s*true)\s*(?:,\s*(?:''|\"\"))?\s*\)\s*;?"
    r"|expect\s*\(\s*(?:true|1)\s*\)\s*\.\s*(?:toBe|toEqual|toBeTruthy)\s*\(\s*(?:true|1)?\s*\)\s*;?"
    r"|^\s*assert\s+(?:True|1|not\s+False)\s*$",
    re.I | re.M,
)
ATLA = re.compile(r"markTestSkipped|markTestIncomplete|\b(?:it|test|describe)\.(?:skip|todo)\b|\bx(?:it|test|describe)\s*\(|@pytest\.mark\.(?:skip|xfail)\b|@unittest\.skip|#\[\s*Skip")
YOKSAY = "test-kalitesi: yoksay"
TEST_DOSYA = re.compile(r"(Test\.php|\.test\.[jt]sx?|\.spec\.[jt]sx?|_test\.py|^test_.*\.py)$")
JS_TEST = re.compile(r"(?<![\w.])x?(?:it|test)(?:\.(?:skip|todo|only))?\s*\(\s*['\"\x60]")
PHP_TEST = re.compile(r"(?:public|protected|private)?\s*(?:static\s+)?function\s+(\w+)\s*\([^)]*\)[^{;]*\{")


def govde(metin, bas):
    """bas'tan sonraki ilk süslü parantezle eşleşen kapanışa kadar."""
    i = metin.find("{", bas)
    if i < 0:
        return ""
    d, j, n = 0, i, len(metin)
    while j < n:
        c = metin[j]
        if c in "'\"\x60":  # dize içini atla (kaçışlı karakter dahil)
            j += 1
            while j < n and metin[j] != c:
                j += 2 if metin[j] == "\\" else 1
        elif c == "/" and metin[j + 1 : j + 2] == "*":
            j = metin.find("*/", j + 2)
            j = n if j < 0 else j + 2
            continue
        elif c == "/" and metin[j + 1 : j + 2] == "/":
            j = metin.find("\n", j)
            j = n if j < 0 else j
            continue
        elif c == "#" and metin[j + 1 : j + 2] != "[":
            j = metin.find("\n", j)
            j = n if j < 0 else j
            continue
        elif c == "{":
            d += 1
        elif c == "}":
            d -= 1
            if d == 0:
                return metin[i : j + 1]
        j += 1
    return metin[i:]


ORTAK = None
ORTAK_ADLAR = set()


def temizle(g):
    """Yorumları siler, dize içeriğini boşaltır (yorumdaki "assert" doğrulama sayılmasın)."""
    out, j, n = [], 0, len(g)
    while j < n:
        c = g[j]
        if c in "'\"\x60":
            k = j + 1
            while k < n and g[k] != c:
                k += 2 if g[k] == "\\" else 1
            out.append(c + c)
            j = k + 1
        elif g.startswith("/*", j):
            k = g.find("*/", j + 2)
            j = n if k < 0 else k + 2
        elif g.startswith("//", j) or (c == "#" and not g.startswith("#[", j)):
            k = g.find("\n", j)
            j = n if k < 0 else k
        else:
            out.append(c)
            j += 1
    return "".join(out)


def sinifla(g, onceki="", yardimci=None):
    yardimci = yardimci or ORTAK
    if YOKSAY in g:
        return None
    g = temizle(g)
    if YOKSAY in g:
        return None
    atla = ATLA.search(re.sub(r"\b(?:test|it)\.skip\s*\(", "", g))  # gövde içi test.skip(koşul) koşulludur
    # koşullu atlama (if ... markTestSkipped) meşru: yalnız koşulsuz atlama sayılır
    if (atla and not re.search(r"\bif\b", g[: atla.start()])) or ATLA.search(onceki):
        return "atlanmis"
    sabitsiz = SABIT.sub("", g)
    if SABIT.search(g) and not ASSERT.search(sabitsiz) and not MOCK.search(sabitsiz):
        return "sabit-assert"
    mocksuz = MOCK.sub("", g)
    if MOCK.search(g) and not ASSERT.search(mocksuz) and not (yardimci and yardimci.search(mocksuz)):
        return "yalniz-mock"
    if not ASSERT.search(g) and not (yardimci and yardimci.search(g)):
        return "assert-yok"
    return None


def satir(metin, i):
    return metin.count("\n", 0, i) + 1


def yardimcilar(adlar_govdeler):
    """Testin çağırdığı, içinde assert olan aynı dosyadaki yardımcı fonksiyonlar."""
    adlar = [re.escape(a) for a, g in adlar_govdeler if ASSERT.search(g)]
    return re.compile(r"\b(?:" + "|".join(adlar) + r")\s*\(") if adlar else None


def tara_php(metin):
    yrd = yardimcilar(
        (m.group(1), govde(metin, m.end() - 1)) for m in PHP_TEST.finditer(metin) if not m.group(1).startswith("test")
    )
    for m in PHP_TEST.finditer(metin):
        onceki = metin[max(0, m.start() - 200) : m.start()]
        onceki = onceki[onceki.rfind("}") + 1 :]
        if not (m.group(1).startswith("test") or re.search(r"(?:@test\b[^/]*\*/|#\[Test\])\s*$", onceki)):
            continue
        yield satir(metin, m.start()), m.group(1), sinifla(govde(metin, m.end() - 1), onceki, yrd)


JS_FN = re.compile(r"(?:function\s+(\w+)\s*\(|(?:const|let)\s+(\w+)\s*=\s*(?:async\s*)?(?:\([^)]*\)|\w+)\s*=>)")


def js_govde(metin, bas):
    """Test adından sonraki fonksiyon gövdesi; süslü parantezsiz arrow ifadesini de alır."""
    k = metin.find("=>", bas)
    f = metin.find("function", bas)
    adaylar = [x for x in (k, f) if x >= 0]
    if not adaylar:
        return ""
    i = min(adaylar)
    if i == k:
        j = k + 2
        while j < len(metin) and metin[j] in " \t\r\n":
            j += 1
        if metin[j : j + 1] != "{":  # ifade gövdesi: dengeli parantez kapanışına kadar
            d, e = 0, j
            while e < len(metin):
                if metin[e] in "([{":
                    d += 1
                elif metin[e] in ")]}":
                    if d == 0:
                        break
                    d -= 1
                e += 1
            return metin[j:e]
    return govde(metin, i)


def tara_js(metin):
    yrd = yardimcilar((m.group(1) or m.group(2), govde(metin, m.end() - 1)) for m in JS_FN.finditer(metin))
    for m in JS_TEST.finditer(metin):
        bas = m.start()
        son = metin.find("\n", bas)
        ad = metin[bas : son if son >= 0 else len(metin)].strip()[:60]
        if ".todo" in m.group(0) or ".skip" in m.group(0) or m.group(0).startswith("x"):
            yield satir(metin, bas), ad, "atlanmis"
            continue
        if ".only" in m.group(0):
            yield satir(metin, bas), ad, "only (diğer testleri susturur)"
            continue
        g = js_govde(metin, m.end())
        yield satir(metin, bas), ad, sinifla(g, "", yrd)


PY_ASSERT_AD = re.compile(r"assert|expect|raises|fail|warns", re.I)
PY_MOCK_AD = re.compile(r"^assert_(?:called|any_call|has_calls|not_called)")


def _ad(d):
    """Name/Attribute zincirini noktalı ada çevirir (Python 3.8'de ast.unparse yok)."""
    if isinstance(d, ast.Name):
        return d.id
    if isinstance(d, ast.Attribute):
        return _ad(d.value) + "." + d.attr
    return ""


def _kosul_icinde(fn, hedef):
    return any(isinstance(d, ast.If) and any(x is hedef for x in ast.walk(d)) for d in ast.walk(fn))


def _sabit_mi(d):
    """assert True / assert 1 == 1 / assert x or True gibi her koşulda doğru ifade."""
    if isinstance(d, ast.Constant):
        return bool(d.value)
    if isinstance(d, ast.Compare) and len(d.ops) == 1 and isinstance(d.ops[0], (ast.Eq, ast.Is)):
        a, b = d.left, d.comparators[0]
        return isinstance(a, ast.Constant) and isinstance(b, ast.Constant) and a.value == b.value
    if isinstance(d, ast.BoolOp) and isinstance(d.op, ast.Or):
        return any(_sabit_mi(v) for v in d.values)
    return False


def sinifla_py(fn, yrd_adlar):
    gercek = sabit = mock = 0
    for d in ast.walk(fn):
        if isinstance(d, ast.Assert):
            if _sabit_mi(d.test):
                sabit += 1
            else:
                gercek += 1
        elif isinstance(d, ast.Call):
            ad = d.func.attr if isinstance(d.func, ast.Attribute) else d.func.id if isinstance(d.func, ast.Name) else ""
            if PY_MOCK_AD.match(ad):
                mock += 1
            elif ad.startswith("assert") and len(d.args) == 1 and _sabit_mi(d.args[0]):
                sabit += 1  # self.assertTrue(True)
            elif PY_ASSERT_AD.search(ad) or ad in yrd_adlar:
                gercek += 1
    # koşulsuz atlama: @pytest.mark.skip, @pytest.mark.skip(...), @unittest.skip(...); skipIf/skipUnless/xfail koşulludur
    if any(_ad(x.func if isinstance(x, ast.Call) else x).split(".")[-1] == "skip" for x in fn.decorator_list):
        return "atlanmis"
    if any(isinstance(d, ast.Call) and _ad(d.func).endswith(("skipTest", "pytest.skip")) and not _kosul_icinde(fn, d) for d in ast.walk(fn)):
        return "atlanmis"
    if gercek:
        return None
    if sabit:
        return "sabit-assert"
    if mock:
        return "yalniz-mock"
    return "assert-yok"


def tara_py(metin):
    try:
        agac = ast.parse(metin)
    except SyntaxError as e:
        yield e.lineno or 1, "sözdizimi-hatası (bu Python ile ayrıştırılamadı)", "atlandi"
        return
    for d in ast.walk(agac):
        if isinstance(d, (ast.FunctionDef, ast.AsyncFunctionDef)) and d.name.startswith("test"):
            yoksay = YOKSAY in "\n".join(metin.splitlines()[d.lineno - 1 : d.end_lineno])
            yield d.lineno, d.name, None if yoksay else sinifla_py(d, ORTAK_ADLAR)


def yardimci_adlari(metin, py):
    """Dosyadaki test olmayan, içinde assert geçen fonksiyon adları (trait/base sınıf dahil)."""
    if py:
        try:
            agac = ast.parse(metin)
        except SyntaxError:
            return []
        sat = metin.splitlines()
        return [(d.name, "\n".join(sat[d.lineno - 1 : d.end_lineno])) for d in ast.walk(agac)
                if isinstance(d, (ast.FunctionDef, ast.AsyncFunctionDef)) and not d.name.startswith("test")]
    adlar = [(m.group(1), m.end() - 1) for m in PHP_TEST.finditer(metin) if not m.group(1).startswith("test")]
    adlar += [(m.group(1) or m.group(2), m.end() - 1) for m in JS_FN.finditer(metin)]
    return [(a, govde(metin, i)) for a, i in adlar]


def tara(dizinler):
    sorunlar, toplam = [], 0
    dosyalar_ = []
    for kok in dizinler:
        for yer, alt, dosyalar in os.walk(kok):
            alt[:] = [a for a in alt if a not in ("node_modules", "vendor", ".git", ".wt", "dist", "build")]
            dosyalar_ += [os.path.join(yer, f) for f in sorted(dosyalar) if f.endswith((".php", ".py", ".js", ".ts", ".jsx", ".tsx"))]
    fonk = []
    for yol in dosyalar_:
        fonk += yardimci_adlari(open(yol, encoding="utf-8", errors="replace").read(), yol.endswith(".py"))
    # assert içeren yardımcı + onu çağıran yardımcı (zincir: adminGiris -> adminGirisYap -> assert)
    adlar = {a for a, g in fonk if ASSERT.search(g)}
    while True:
        rx = re.compile(r"\b(?:" + "|".join(map(re.escape, sorted(adlar))) + r")\s*\(") if adlar else None
        yeni = {a for a, g in fonk if a not in adlar and rx and rx.search(g)}
        if not yeni:
            break
        adlar |= yeni
    global ORTAK, ORTAK_ADLAR
    ORTAK_ADLAR = adlar
    ORTAK = re.compile(r"\b(?:" + "|".join(map(re.escape, sorted(adlar))) + r")\s*\(") if adlar else None
    for kok in dizinler:
        for yer, alt, dosyalar in os.walk(kok):
            alt[:] = [a for a in alt if a not in ("node_modules", "vendor", ".git", ".wt", "dist", "build")]
            for f in sorted(dosyalar):
                if not TEST_DOSYA.search(f):
                    continue
                yol = os.path.join(yer, f)
                metin = open(yol, encoding="utf-8", errors="replace").read()
                tarayici = tara_py if f.endswith(".py") else tara_php if f.endswith(".php") else tara_js
                for no, ad, tur in tarayici(metin):
                    toplam += 1
                    if tur:
                        sorunlar.append(f"{yol}:{no} {tur} {ad}")
    return toplam, sorunlar


def self_test():
    import tempfile

    ornek = {
        "BadTest.php": "<?php class BadTest { public function testBos() { $x = 1; }\n"
        " public function testSabit() { $this->assertTrue(true); }\n"
        " public function testMock() { $m->shouldReceive('x')->once(); }\n"
        " public function testAtla() { $this->markTestSkipped('x'); }\n"
        " public function testIyi() { $this->assertSame(3, topla(1, 2)); }\n"
        " public function testYoksay() { // test-kalitesi: yoksay duman testi\n }\n"
        " private function yardimci() { return 1; }\n"
        " public function testIstisna() { $this->expectException(E::class); f(); }\n"
        " public function testYardimciyla() { $this->kontrol(1); }\n"
        " public function testMesajli() { $this->assertTrue(true, 'tamam'); }\n"
        " private function kontrol($x) { $this->assertSame(1, $x); } }",
        "x.test.ts": "it('bos', () => { const a = 1 })\nit('iyi', () => { expect(f(2)).toBe(4) })\n"
        "it('sabit', () => { expect(true).toBe(true) })\nit('mock', () => { f(); expect(spy).toHaveBeenCalled() })\n"
        "it.todo('sonra')\nit('ikisi', () => { expect(spy).toHaveBeenCalledWith(1); expect(r).toBe(2) })\n"
        "it('dize', () => { const s = '}'; expect(s.replace('}', 'x')).toBe('x') })\n"
        "async function failsWith(p, re) { await expect(p).rejects.toThrow(re) }\nit('yardimci', async () => { await failsWith(f(), /x/) })\n"
        "it('ifade', () => expect(f()).toBe(1))\nxit('x', () => { expect(1).toBe(2) })\nit.only('o', () => { expect(f()).toBe(1) })\n"
        "it('yorum', () => { f() // expect(f()).toBe(1)\n })\nit('kosul', () => { test.skip(isCI, 'ci'); expect(f()).toBe(1) })",
        "test_x.py": "import pytest\ndef test_bos():\n    x = 1\ndef test_iyi():\n    assert f(2) == 4\n"
        "def test_sabit():\n    assert True\n@pytest.mark.skip\ndef test_atla():\n    assert f(1)\n"
        "def test_mock():\n    m.assert_called_once()\ndef test_raises():\n    with pytest.raises(ValueError):\n        f(-1)\n"
        "@unittest.skipIf(X, 'y')\ndef test_kosullu():\n    assert f(1) == 2\ndef test_yorum():\n    f()  # assert f() later\n"
        "def test_esit():\n    assert 1 == 1, 'msg'\nclass T:\n    def test_self(self):\n        self.assertTrue(True)\n",
    }
    beklenen = {
        "BadTest.php:1 assert-yok", "BadTest.php:2 sabit-assert", "BadTest.php:3 yalniz-mock", "BadTest.php:4 atlanmis",
        "BadTest.php:11 sabit-assert",
        "x.test.ts:1 assert-yok", "x.test.ts:3 sabit-assert", "x.test.ts:4 yalniz-mock", "x.test.ts:5 atlanmis",
        "x.test.ts:11 atlanmis", "x.test.ts:12 only", "x.test.ts:13 assert-yok",
        "test_x.py:2 assert-yok", "test_x.py:6 sabit-assert", "test_x.py:9 atlanmis", "test_x.py:11 yalniz-mock",
        "test_x.py:19 assert-yok", "test_x.py:21 sabit-assert", "test_x.py:24 sabit-assert",
    }
    with tempfile.TemporaryDirectory() as t:
        for ad, icerik in ornek.items():
            open(os.path.join(t, ad), "w").write(icerik)
        toplam, sorunlar = tara([t])
    bulunan = {s.split(" ")[0].rsplit("/", 1)[-1] + " " + s.split(" ")[1] for s in sorunlar}
    assert bulunan == beklenen, ("eksik", beklenen - bulunan, "fazla", bulunan - beklenen)
    assert toplam == len(beklenen) + 13, (toplam, sorunlar)
    with tempfile.TemporaryDirectory() as t:
        assert tara([t]) == (0, []), "boş dizin 0 test döner; ana akış bunu KALDI sayar"
    print(f"self-test: GEÇTİ ({len(beklenen)} kötü test yakalandı, 13 iyi/istisna test geçti)")


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        self_test()
        sys.exit(0)
    verilen = sys.argv[1:]
    eksik = [d for d in verilen if not os.path.isdir(d)]
    if eksik:
        print("TEST-KALİTESİ: KALDI (dizin yok: " + ", ".join(eksik) + ")")
        sys.exit(1)
    dizinler = [d for d in (verilen or ["tests", "test", "__tests__", "spec"]) if os.path.isdir(d)]
    toplam, sorunlar = tara(dizinler)
    if toplam == 0:
        print("TEST-KALİTESİ: KALDI (0 test bulundu; dizini ver ya da test biçimi desteklenmiyor: Pest/it.each)")
        sys.exit(1)
    uyari = [s for s in sorunlar if " atlandi " in s]
    sorunlar = [s for s in sorunlar if s not in uyari]
    for s in uyari:
        print("uyarı:", s)
    for s in sorunlar:
        print(s)
    if sorunlar:
        print(f"TEST-KALİTESİ: KALDI ({len(sorunlar)} sorun / {toplam} test, {len(uyari)} uyarı)")
        sys.exit(1)
    print(f"TEST-KALİTESİ: GEÇTİ ({toplam} test, {len(dizinler)} dizin, {len(uyari)} uyarı)")
