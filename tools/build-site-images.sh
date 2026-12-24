#!/bin/sh
# 配布ページの写真（site/shots/*/*.png）から、WebP を作る（2026-12-25）。
#
# **写真そのものは変えません。**形式だけです。`<名前>.webp` は元と同じ 1100 幅・**可逆**で、
# 画素が 1 つも変わりません（cwebp -print_psnr が 99 ＝ 一致）。PNG の 2〜3 割の大きさになります。
#
# 小さい幅の版は作りません。800 幅に縮めると、縮めたときのにじみで可逆の WebP がかえって
# 大きくなり（例：diag 36 KB → 69 KB）、非可逆にすると字がにじむわりに 1 枚 10 KB ほどしか減らないため。
#
# PNG は残します（og:image は PNG のまま。SNS の読み手が WebP を読まないことがあるため）。
# 写真を撮り直したら、これを走らせ直す。`tools/check-site.py` が、PNG に揃いの WebP が無ければ落とします。
#
#   sh tools/build-site-images.sh
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
command -v cwebp >/dev/null || { echo "cwebp がありません（brew install webp）"; exit 1; }

for png in "$ROOT"/site/shots/*/*.png; do
  base="${png%.png}"
  cwebp -quiet -lossless -z 9 "$png" -o "$base.webp"
  echo "$(basename "$(dirname "$png")")/$(basename "$png"): $(wc -c < "$png" | tr -d ' ') → $(wc -c < "$base.webp" | tr -d ' ') バイト"
done
