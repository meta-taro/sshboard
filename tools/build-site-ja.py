#!/usr/bin/env python3
"""日本語の表紙 `site/ja/index.html` を、英語の表紙と訳（`site/i18n.js` の ja）から作る（2026-12-24）。

**手で直さない。**英語の表紙か訳を直したら、これを走らせ直す。
`tools/check-site.py` が、作り直したものと置いてあるものが違えば落とします。

なぜ別の住所が要るか：配布ページはブラウザの中で言語を切り替えるので、検索が読むのは英語だけでした。
`/ja/` に最初から日本語で書いたページを置き、hreflang で英語の表紙と互いを指します。
切り替えの仕組みはそのまま残し、`/ja/` は**開いた瞬間から日本語**（`data-page-lang`）。

    python3 tools/build-site-ja.py          # 作る
    python3 tools/build-site-ja.py --check  # 古ければ 1 で終わる
"""

import html
import json
import re
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SITE = ROOT / "site"
SOURCE = SITE / "index.html"
TARGET = SITE / "ja" / "index.html"
BASE = "https://meta-taro.github.io/sshboard/"
JA_URL = BASE + "ja/"

TITLE = "sshboard — あなたと AI エージェントが、1 本の SSH を同じ画面で"
DESCRIPTION = (
    "MCP サーバーを内蔵したデスクトップの SSH クライアント。あなたと AI エージェントが 1 本の SSH を"
    "同じ画面で使います。エージェントには任意のコマンドを打つ道具が無く、書けるのはあなたが並べた"
    "ディレクトリの中だけです。"
)
IMAGE_ALT = "3 台のサーバーをタブで開き、手元とサーバーのファイルの面を左右に並べた sshboard の画面。"
FAQ_COUNT = 5

HEADER = (
    "<!--\n"
    "  **生成物です。手で直さないでください。**\n"
    "  英語の表紙（../index.html）と訳（../i18n.js の ja）から tools/build-site-ja.py が作ります。\n"
    "-->\n"
)


def load_ja():
    """`i18n.js` の ja の表を読む（JS なので node に読ませる）。"""
    script = (
        "const vm=require('vm');const w={};"
        "vm.runInNewContext(require('fs').readFileSync(process.argv[1],'utf8'),{window:w});"
        "process.stdout.write(JSON.stringify(w.SSHBOARD_I18N.ja))"
    )
    out = subprocess.run(
        ["node", "-e", script, str(SITE / "i18n.js")], check=True, capture_output=True, text=True
    )
    return json.loads(out.stdout)


class Spans(HTMLParser):
    """`data-t` の付いた要素の、中身の始まりと終わり（文字の位置）を集める。"""

    VOID = {"img", "br", "hr", "input", "meta", "link", "source", "wbr"}

    def __init__(self, text):
        super().__init__(convert_charrefs=False)
        self._starts = [0]
        for line in text.splitlines(keepends=True):
            self._starts.append(self._starts[-1] + len(line))
        self._open = []
        self.spans = []

    def _offset(self):
        line, col = self.getpos()
        return self._starts[line - 1] + col

    def handle_starttag(self, tag, attrs):
        if tag in self.VOID:
            return
        key = dict(attrs).get("data-t")
        end_of_tag = self._offset() + len(self.get_starttag_text())
        self._open.append((tag, key, end_of_tag))

    def handle_startendtag(self, tag, attrs):
        # `<br />` を開きと閉じの 2 つに読むと、閉じで外側の `<p>` まで畳んでいた
        # （その段だけ英語のまま残った）。中身を持たない札なので何もしない。
        return

    def handle_endtag(self, tag):
        if tag in self.VOID:
            return
        while self._open:
            open_tag, key, start = self._open.pop()
            if open_tag == tag:
                if key:
                    self.spans.append((start, self._offset(), key))
                return


def translate_body(text, ja):
    parser = Spans(text)
    parser.feed(text)
    out = []
    cursor = 0
    for start, end, key in sorted(parser.spans):
        if start < cursor or key not in ja:
            continue  # 外側を訳した中の要素は、外側ごと置き換わっている
        out.append(text[cursor:start])
        out.append(ja[key])
        cursor = end
    out.append(text[cursor:])
    return "".join(out)


def plain(fragment):
    return html.unescape(re.sub(r"<[^>]+>", "", fragment)).strip()


def structured_data(ja):
    faq = [
        {
            "@type": "Question",
            "name": plain(ja[f"faq.q{n}"]),
            "acceptedAnswer": {"@type": "Answer", "text": plain(ja[f"faq.a{n}"])},
        }
        for n in range(1, FAQ_COUNT + 1)
    ]
    data = [
        {
            "@context": "https://schema.org",
            "@type": "WebSite",
            "name": "sshboard",
            "url": JA_URL,
            "description": DESCRIPTION,
            "inLanguage": "ja",
        },
        {
            "@context": "https://schema.org",
            "@type": "SoftwareApplication",
            "name": "sshboard",
            "applicationCategory": "DeveloperApplication",
            "operatingSystem": "macOS, Windows",
            "description": DESCRIPTION,
            "url": JA_URL,
            "downloadUrl": "https://github.com/meta-taro/sshboard/releases/latest",
            "license": "https://opensource.org/licenses/MIT",
            "isAccessibleForFree": True,
            "inLanguage": "ja",
            "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
        },
        {"@context": "https://schema.org", "@type": "FAQPage", "mainEntity": faq},
    ]
    return json.dumps(data, ensure_ascii=False, indent=2)


def set_attr(text, pattern, value):
    """`pattern` の 2 つの組の間を value に替える。見つからなければ止める。"""
    new, count = re.subn(pattern, lambda m: m.group(1) + value + m.group(2), text, count=1)
    if count != 1:
        sys.exit(f"表紙に {pattern} が見つかりません（英語の表紙の形が変わった）")
    return new


def localize_head(head, ja):
    head = head.replace('<html lang="en">', '<html lang="ja" data-page-lang="ja">', 1)
    head = re.sub(r"<title>[^<]*</title>", f"<title>{TITLE}</title>", head, count=1)
    escaped = html.escape(DESCRIPTION, quote=True)
    head = set_attr(head, r'(<meta\s+name="description"\s+content=")[^"]*(")', escaped)
    head = set_attr(head, r'(property="og:description"\s+content=")[^"]*(")', escaped)
    head = set_attr(head, r'(name="twitter:description" content=")[^"]*(")', escaped)
    head = set_attr(head, r'(property="og:title" content=")[^"]*(")', TITLE)
    head = set_attr(head, r'(name="twitter:title" content=")[^"]*(")', TITLE)
    head = set_attr(head, r'(<link rel="canonical" href=")[^"]*(")', JA_URL)
    head = set_attr(head, r'(property="og:url" content=")[^"]*(")', JA_URL)
    head = set_attr(head, r'(property="og:image"\s+content="[^"]*/shots/)en(/)', "ja")
    head = set_attr(head, r'(property="og:image:alt"\s+content=")[^"]*(")', html.escape(IMAGE_ALT))
    head = head.replace(
        '<meta property="og:site_name" content="sshboard" />',
        '<meta property="og:site_name" content="sshboard" />\n    <meta property="og:locale" content="ja_JP" />',
        1,
    )
    # 確認タグは英語の表紙だけで足りる（同じ住所の持ち主の確かめ）。
    head = re.sub(r'\s*<meta name="google-site-verification"[^>]*/>', "", head, count=1)
    return re.sub(
        r'(<script type="application/ld\+json">)\s*\[.*?\]\s*(</script>)',
        lambda m: m.group(1) + "\n" + structured_data(ja) + "\n    " + m.group(2),
        head,
        count=1,
        flags=re.S,
    )


def build():
    source = SOURCE.read_text(encoding="utf-8")
    ja = load_ja()
    head_end = source.index("</head>")
    page = localize_head(source[:head_end], ja) + translate_body(source[head_end:], ja)
    # 1 段下の住所から読むので、隣のファイルへの道を 1 段上げる。写真は日本語の組を最初から出す。
    page = re.sub(r'((?:src|href)=")\./', r"\1../", page)
    page = page.replace("../shots/en/", "../shots/ja/")
    doctype = "<!doctype html>\n"
    if not page.startswith(doctype):
        sys.exit("英語の表紙が <!doctype html> で始まっていません")
    return doctype + HEADER + page[len(doctype):]


def main():
    page = build()
    if "--check" in sys.argv:
        current = TARGET.read_text(encoding="utf-8") if TARGET.is_file() else ""
        if current != page:
            sys.exit("site/ja/index.html が古いままです（python3 tools/build-site-ja.py で作り直す）")
        print("site/ja/index.html は最新です")
        return
    TARGET.parent.mkdir(exist_ok=True)
    TARGET.write_text(page, encoding="utf-8")
    print(f"{TARGET.relative_to(ROOT)} を作りました")


if __name__ == "__main__":
    main()
