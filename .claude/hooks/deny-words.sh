#!/bin/sh
# 中身は deny_words.py。Claude Code のフックと git のフックの両方から、同じ 1 本を呼ぶため。
# python3 が無い席では止めずに通す（そう言って通す）。CI が最終の検査になる。
if ! command -v python3 >/dev/null 2>&1; then
  echo "deny-words: python3 が無いので確かめません" >&2
  exit 0
fi
exec python3 "$(dirname "$0")/deny_words.py" "$@"
