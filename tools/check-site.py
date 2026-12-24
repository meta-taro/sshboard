#!/usr/bin/env python3
"""配布ページ（`site/`）の検め。**書き忘れと、書いてはいけないものを、出す前に落とす。**

紹介ページの構成（oss-notes `shared/lp-structure.md`・2026-11-09）で足した
過去の版・事例・ロードマップ・よくある質問が、**どれか 1 つだけ古くなる**のを防ぎます。

見るもの:
1. 必要なページが在り、どれも題・説明・正規の URL・CSP を持つ
2. sitemap.xml と llms.txt が、在るページを全部（だけ）指している
3. 構造化データ（JSON-LD）が読める。表紙は SoftwareApplication と FAQPage を持ち、
   FAQPage の問いは**画面にも出ている**（画面に無い問いを検索にだけ見せない）
4. 事例のページは、頭に「使うもの・見つかるもの・直し方」の要約を置く
5. 本文に版の数字を書かない（書いた翌日に古くなる・版はリリースから読む）
6. 個人の手がかり（手元のパス・個人のメール）を書かない
7. アクセス解析（2026-12-24・PdM の頼み）：どのページも解析の札を読み込み、
   **使っていることを画面に書き**（class="analytics-note"）、CSP がその読み込み先だけを通す。
   表紙は Search Console の確認タグを持つ。**入れたのに書かない・書いたのに入っていない**を落とす
8. ページの頭（2026-12-24・PdM の頼み）：どのページも robots・sitemap と llms.txt への道・
   og（url は canonical と同じ・題・説明・絵・絵の説明）・twitter のカードを持つ。
   **名乗りは 1 つ**：表紙の題・og・twitter・llms.txt・README・server.json が同じ一行（TAGLINE）を、
   表紙の説明・og・twitter・構造化データが同じ説明（DESCRIPTION）を使う。表紙の構造化データは WebSite と無料の Offer を持つ
9. 日本語の表紙（`ja/index.html`・2026-12-24）：`tools/build-site-ja.py` の生成物が最新で、
   英日の表紙が hreflang（en・ja・x-default）で互いを指し、sitemap が xhtml:link で対応を持つ
10. 速さ（2026-12-25・Lighthouse の初回）：札は defer で描くのを止めない。写真は WebP で配る
   （`tools/build-site-images.sh`）。指した絵はどれも在る
"""

import json
import re
import sys
from html.parser import HTMLParser
from pathlib import Path

for _stream in (sys.stdout, sys.stderr):
    _reconfigure = getattr(_stream, "reconfigure", None)
    if _reconfigure is not None:
        _reconfigure(encoding="utf-8")

ROOT = Path(__file__).resolve().parent.parent
SITE = ROOT / "site"
BASE = "https://meta-taro.github.io/sshboard/"

REQUIRED = [
    "index.html",
    "ja/index.html",
    "archive.html",
    "roadmap.html",
    "cases/certificates.html",
    "cases/mail.html",
    "cases/fence.html",
]
CASES = [page for page in REQUIRED if page.startswith("cases/")]

# 解析の読み込み先。**ここに無い所は CSP で通さない。**
ANALYTICS_SCRIPT = "analytics.js"
ANALYTICS_HOST = "https://www.googletagmanager.com"
VERIFICATION = "google-site-verification"

# **名乗り。**ここを変えたら、下の検めが README・llms.txt・server.json まで揃っているかを見ます。
TAGLINE = "You and your AI agent on one SSH session"
DESCRIPTION = (
    "A desktop SSH client with an MCP server built in. You and your AI agent share one SSH "
    "session on the same screen; the agent has no run_command tool and writes only inside "
    "directories you listed."
)
ROBOTS = "index,follow,max-image-preview:large"
MIN_DESCRIPTION = 70

VERSION = re.compile(r"\b0\.\d+\.\d+\b|\bv\d+\.\d+\.\d+\b")
PERSONAL = re.compile(r"/Users/[A-Za-z]|/home/(?!someone\b)[a-z]+/|@gmail\.com|C:\\\\Users\\\\")


class Page(HTMLParser):
    """題・説明・正規の URL・CSP・JSON-LD・見える字を集める。"""

    def __init__(self):
        super().__init__()
        self.meta = {}
        self.canonical = None
        self.title = ""
        self.ld = []
        self.text = []
        self.classes = set()
        self.scripts = []
        self.images = []
        self.blocking = []
        self.links = []
        self.hreflang = []
        self._in = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        self._in.append((tag, a.get("type")))
        if tag == "meta":
            key = a.get("name") or a.get("property") or a.get("http-equiv")
            if key:
                self.meta[key.lower()] = a.get("content", "")
        if tag == "img":
            self.images.append((a.get("src", ""), a.get("srcset", "")))
        if tag == "script" and a.get("src"):
            self.scripts.append(a["src"])
            if "defer" not in a and "async" not in a:
                self.blocking.append(a["src"])
        if tag == "link" and a.get("rel") == "canonical":
            self.canonical = a.get("href")
        if tag == "link" and a.get("rel") == "alternate" and a.get("hreflang"):
            self.hreflang.append((a["hreflang"], a.get("href") or ""))
        elif tag == "link" and a.get("rel") in ("sitemap", "alternate"):
            self.links.append((a.get("rel"), a.get("href") or ""))
        for cls in (a.get("class") or "").split():
            self.classes.add(cls)

    def handle_endtag(self, tag):
        while self._in:
            if self._in.pop()[0] == tag:
                break

    def handle_data(self, data):
        if not self._in:
            self.text.append(data)
            return
        tag, kind = self._in[-1]
        if tag == "title":
            self.title += data
        elif tag == "script" and kind == "application/ld+json":
            self.ld.append(data)
        elif tag not in ("script", "style"):
            self.text.append(data)


def analytics_problems(page, p):
    """解析を読み込み、使っていると書き、CSP がそれを通しているか。"""
    found = []
    if not any(src.endswith(ANALYTICS_SCRIPT) for src in p.scripts):
        found.append(f"{page}: 解析の札（{ANALYTICS_SCRIPT}）を読み込んでいません")
    if "analytics-note" not in p.classes:
        found.append(f"{page}: 解析を使っていることを書いていません（class=\"analytics-note\"）")
    csp = p.meta.get("content-security-policy", "")
    script_src = next((d for d in csp.split(";") if d.strip().startswith("script-src")), "")
    if ANALYTICS_HOST not in script_src:
        found.append(f"{page}: CSP の script-src が {ANALYTICS_HOST} を通していません")
    if page == "index.html" and not p.meta.get(VERIFICATION):
        found.append(f"{page}: Search Console の確認タグ（{VERIFICATION}）がありません")
    return found


def blocking_problems(page, p):
    """札が描くのを止めていないか。

    `defer` の無い札は、読み終わって走り終わるまで、最初に描くのを待たせる
    （訳の表は 19 万字あり、モバイルで最初の文が 5 秒を超えて出ていた）。
    """
    return [f"{page}: {src} に defer がありません（描くのを止める）" for src in p.blocking]


def image_problems(page, p):
    """本文の写真は WebP で、指した絵がどれも在るか。"""
    found = []
    base = (SITE / page).parent
    for src, srcset in p.images:
        if "shots/" not in src:
            continue
        if not src.endswith(".webp"):
            found.append(f"{page}: 写真 {src} が WebP ではありません（tools/build-site-images.sh）")
        for ref in [src] + [part.split()[0] for part in srcset.split(",") if part.strip()]:
            if not (base / ref).resolve().is_file():
                found.append(f"{page}: 指した絵がありません（{ref}）")
    return found


def shot_pair_problems():
    """PNG の写真ごとに、揃いの WebP が在るか。撮り直して作り忘れるのを落とす。"""
    found = []
    for png in sorted((SITE / "shots").glob("*/*.png")):
        for twin in (png.with_suffix(".webp"),):
            # 古さは日時で見ない（git は取り出した時刻を書くので、CI では前後が当てにならない）。
            if not twin.is_file():
                found.append(f"shots/{png.parent.name}/{twin.name} がありません（tools/build-site-images.sh）")
    return found


def head_problems(page, p):
    """robots・道・og・twitter が揃っているか。"""
    found = []
    if p.meta.get("robots") != ROBOTS:
        found.append(f"{page}: meta robots が {ROBOTS} ではありません（{p.meta.get('robots')}）")
    hrefs = {rel: href for rel, href in p.links}
    if not hrefs.get("sitemap", "").endswith("sitemap.xml"):
        found.append(f"{page}: head に <link rel=\"sitemap\"> がありません")
    if not any(rel == "alternate" and href.endswith("llms.txt") for rel, href in p.links):
        found.append(f"{page}: head から llms.txt への道（rel=\"alternate\"）がありません")
    if p.meta.get("og:url") != p.canonical:
        found.append(f"{page}: og:url が canonical と違います（{p.meta.get('og:url')}）")
    for key in ("og:title", "og:description", "og:image", "og:image:alt", "twitter:card"):
        if not p.meta.get(key):
            found.append(f"{page}: {key} がありません")
    if len(p.meta.get("description", "")) < MIN_DESCRIPTION:
        found.append(f"{page}: 説明が {MIN_DESCRIPTION} 字に足りません")
    return found


def naming_problems(index):
    """表紙・README・llms.txt・server.json が同じ名乗りか。"""
    found = []
    for key, value in (("<title>", index.title), ("og:title", index.meta.get("og:title", "")),
                       ("twitter:title", index.meta.get("twitter:title", ""))):
        if TAGLINE.lower() not in value.lower():
            found.append(f"index.html: {key} に名乗り「{TAGLINE}」がありません（{value}）")
    for key in ("description", "og:description", "twitter:description"):
        if index.meta.get(key) != DESCRIPTION:
            found.append(f"index.html: {key} が名乗りの説明と違います")
    for name in ("README.md", "site/llms.txt"):
        if TAGLINE not in (ROOT / name).read_text(encoding="utf-8"):
            found.append(f"{name}: 名乗り「{TAGLINE}」がありません")
    server = json.loads((ROOT / "server.json").read_text(encoding="utf-8"))
    if TAGLINE not in server.get("description", ""):
        found.append(f"server.json: description に名乗り「{TAGLINE}」がありません")
    kinds = {}
    for block in index.ld:
        try:
            data = json.loads(block)
        except json.JSONDecodeError:
            continue
        for item in data if isinstance(data, list) else [data]:
            kinds[item.get("@type")] = item
    if "WebSite" not in kinds:
        found.append("index.html: 構造化データに WebSite がありません")
    app = kinds.get("SoftwareApplication", {})
    if app.get("description") != DESCRIPTION:
        found.append("index.html: SoftwareApplication の説明が名乗りの説明と違います")
    if str(app.get("offers", {}).get("price")) != "0":
        found.append("index.html: SoftwareApplication の Offer が無料（0）ではありません")
    return found


def url_of(page):
    if page.endswith("index.html"):
        return BASE + page[: -len("index.html")]
    return BASE + page


# 英日の表紙。**互いを指し合う**（片方だけだと検索は対応を信じない）。
FRONTS = {"en": "index.html", "ja": "ja/index.html"}
HREFLANG = {"en": url_of("index.html"), "ja": url_of("ja/index.html"), "x-default": url_of("index.html")}


def hreflang_problems(page, p):
    found = []
    said = {lang: href for lang, href in p.hreflang}
    if said != HREFLANG:
        found.append(f"{page}: hreflang が {HREFLANG} ではありません（{said}）")
    return found


def sitemap_pair_problems(sitemap):
    found = []
    for page in FRONTS.values():
        m = re.search(r"<url>\s*<loc>" + re.escape(url_of(page)) + r"</loc>(.*?)</url>", sitemap, re.S)
        if not m:
            continue
        pairs = dict(re.findall(r'<xhtml:link rel="alternate" hreflang="([^"]+)" href="([^"]+)"', m.group(1)))
        if pairs != HREFLANG:
            found.append(f"sitemap.xml: {url_of(page)} の xhtml:link が {HREFLANG} ではありません（{pairs}）")
    return found


def ja_front_problems():
    """日本語の表紙が、英語の表紙と訳から作り直したものと同じか。"""
    import importlib.util

    spec = importlib.util.spec_from_file_location("build_site_ja", ROOT / "tools" / "build-site-ja.py")
    if spec is None or not (ROOT / "tools" / "build-site-ja.py").is_file():
        return ["tools/build-site-ja.py がありません"]
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    target = SITE / FRONTS["ja"]
    if not target.is_file() or target.read_text(encoding="utf-8") != module.build():
        return ["ja/index.html が古いままです（python3 tools/build-site-ja.py で作り直す）"]
    return []


def main():
    problems = []
    parsed = {}

    for page in REQUIRED:
        path = SITE / page
        if not path.is_file():
            problems.append(f"{page} がありません")
            continue
        p = Page()
        p.feed(path.read_text(encoding="utf-8"))
        parsed[page] = p
        if not p.title.strip():
            problems.append(f"{page}: <title> が空です")
        if not p.meta.get("description"):
            problems.append(f"{page}: 説明（meta description）がありません")
        if p.canonical != url_of(page):
            problems.append(f"{page}: 正規の URL が {url_of(page)} ではありません（{p.canonical}）")
        if "content-security-policy" not in p.meta:
            problems.append(f"{page}: CSP がありません（鍵を扱う道具の入口）")
        problems.extend(analytics_problems(page, p))
        problems.extend(blocking_problems(page, p))
        problems.extend(image_problems(page, p))
        problems.extend(head_problems(page, p))
        for block in p.ld:
            try:
                json.loads(block)
            except json.JSONDecodeError as error:
                problems.append(f"{page}: 構造化データが読めません: {error}")
        text = " ".join(p.text)
        if VERSION.search(text):
            problems.append(f"{page}: 本文に版の数字があります（{VERSION.search(text).group(0)}）。版はリリースから読みます")
        if PERSONAL.search(text):
            problems.append(f"{page}: 個人の手がかりがあります（{PERSONAL.search(text).group(0)}）")

    # 表紙の構造化データ（英日とも）
    index = parsed.get("index.html")
    if index:
        problems.extend(naming_problems(index))
    for front in FRONTS.values():
        if front in parsed:
            problems.extend(hreflang_problems(front, parsed[front]))
    problems.extend(ja_front_problems())
    problems.extend(shot_pair_problems())
    for front in FRONTS.values():
        index = parsed.get(front)
        if not index:
            continue
        kinds = set()
        faq = []
        for block in index.ld:
            try:
                data = json.loads(block)
            except json.JSONDecodeError:
                continue
            for item in data if isinstance(data, list) else [data]:
                kinds.add(item.get("@type"))
                if item.get("@type") == "FAQPage":
                    faq = [q.get("name", "") for q in item.get("mainEntity", [])]
        for wanted in ("SoftwareApplication", "FAQPage"):
            if wanted not in kinds:
                problems.append(f"{front}: 構造化データに {wanted} がありません")
        visible = " ".join(index.text)
        for question in faq:
            if question not in visible:
                problems.append(f"{front}: よくある質問「{question}」が画面に出ていません")

    # 事例の要約
    for page in CASES:
        p = parsed.get(page)
        if p and "summary" not in p.classes:
            problems.append(f"{page}: 頭に要約の箱（class=\"summary\"）がありません")

    # sitemap と llms.txt
    sitemap = (SITE / "sitemap.xml").read_text(encoding="utf-8")
    listed = set(re.findall(r"<loc>([^<]+)</loc>", sitemap))
    wanted_urls = {url_of(page) for page in REQUIRED}
    for missing in sorted(wanted_urls - listed):
        problems.append(f"sitemap.xml に {missing} がありません")
    problems.extend(sitemap_pair_problems(sitemap))
    for extra in sorted(listed - wanted_urls):
        problems.append(f"sitemap.xml の {extra} は在りません")
    llms = (SITE / "llms.txt").read_text(encoding="utf-8")
    for page in REQUIRED[1:]:
        if url_of(page) not in llms:
            problems.append(f"llms.txt に {url_of(page)} がありません")

    for problem in problems:
        print(f"::error::{problem}")
    if problems:
        sys.exit(1)
    print(f"配布ページ {len(REQUIRED)} 枚を検めました（問題なし）")


if __name__ == "__main__":
    main()
