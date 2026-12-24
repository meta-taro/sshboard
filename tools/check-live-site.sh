#!/bin/sh
# 出した配布ページを、**本番の URL で**確かめる（2026-12-24）。
#
# `tools/check-site.py` は手元のファイルを見ます。こちらは GitHub Pages に出たあとの実物を
# curl で取り、解析・確認タグ・robots・sitemap への道・構造化データが**届いているか**を見ます。
# 出したつもりで古いものが配られている、を拾うためのものです。
#
#   sh tools/check-live-site.sh            # 本番
#   sh tools/check-live-site.sh <base-url> # ほかの住所（末尾の / まで）
set -eu

BASE="${1:-https://meta-taro.github.io/sshboard/}"
PAGES="index.html ja/index.html archive.html roadmap.html cases/certificates.html cases/mail.html cases/fence.html"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
FAILED=0

say_bad() {
  echo "NG  $1"
  FAILED=1
}

for page in $PAGES; do
  url="$BASE$page"
  [ "$page" = index.html ] && url="$BASE"
  out="$WORK/page.html"
  if ! curl -fsSL "$url" -o "$out"; then
    say_bad "$page: 取れません（${url}）"
    continue
  fi
  grep -q 'analytics.js' "$out" || say_bad "$page: 解析（analytics.js）がありません"
  grep -q 'googletagmanager.com' "$out" || say_bad "$page: CSP に解析の読み込み先がありません"
  grep -q 'name="robots" content="index,follow,max-image-preview:large"' "$out" || say_bad "$page: meta robots がありません"
  grep -q 'rel="sitemap"' "$out" || say_bad "$page: sitemap への道がありません"
  grep -q 'property="og:image"' "$out" || say_bad "$page: og:image がありません"
  if [ "$page" = index.html ]; then
    grep -q 'name="google-site-verification"' "$out" || say_bad "$page: Search Console の確認タグがありません"
  fi
  python3 - "$out" "$page" <<'PY' || FAILED=1
import json, re, sys
text = open(sys.argv[1], encoding="utf-8").read()
blocks = re.findall(r'<script type="application/ld\+json">(.*?)</script>', text, re.S)
if not blocks:
    print(f"NG  {sys.argv[2]}: 構造化データがありません")
    sys.exit(1)
for block in blocks:
    try:
        json.loads(block)
    except json.JSONDecodeError as error:
        print(f"NG  {sys.argv[2]}: 構造化データが読めません: {error}")
        sys.exit(1)
PY
  [ "$FAILED" = 0 ] && echo "OK  $page"
done

curl -fsSL "${BASE}analytics.js" | grep -q 'G-NQTG8SG4W4' || say_bad "analytics.js に測定 ID がありません"
curl -fsSL "${BASE}sitemap.xml" | grep -q '<urlset' || say_bad "sitemap.xml が取れません"

if [ "$FAILED" = 0 ]; then
  echo "本番の配布ページ: 問題なし（${BASE}）"
else
  exit 1
fi
