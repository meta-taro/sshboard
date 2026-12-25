#!/bin/sh
# `.claude/hooks/deny-words.sh` の試験。
#
# 一覧はリポの外に置く決まりなので、ここでは架空の語だけで一覧を作る。
# 本物の一覧の語をこの試験に書くと、試験そのものが漏れ口になる。
#
#   sh tools/test-deny-words.sh
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOOK="$ROOT/.claude/hooks/deny-words.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Windows の Git Bash は /d/a/... の形で渡す。Claude Code と Python は D:/a/... で読むので、そろえる。
if command -v cygpath >/dev/null 2>&1; then
  ROOT="$(cygpath -m "$ROOT")"
  WORK="$(cygpath -m "$WORK")"
fi
LIST="$WORK/deny-words.txt"
printf '%s\n' 'zzbannedzz' 'qq[.]example[.]invalid' > "$LIST"
export SSHBOARD_DENY_WORDS_FILE="$LIST"

pass=0
fail=0
check() {
  # check <説明> <期待する終わり方> <実際の終わり方>
  if [ "$2" = "$3" ]; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    echo "NG $1: 期待 $2・実際 $3"
  fi
}

hook() {
  # 試験の JSON に書いた @ROOT@ を、このリポの頭に替える（リポの中のファイルだけを見るため）。
  printf '%s' "$1" | sed "s#@ROOT@#$ROOT#g" | sh "$HOOK" >/dev/null 2>&1
  echo $?
}

check "Write に禁止語" 2 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"// zzbannedzz の頼み"}}')"
check "Write に禁止語なし" 0 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"// 理由だけ"}}')"
check "Edit の new_string に禁止語" 2 "$(hook '{"tool_name":"Edit","tool_input":{"file_path":"@ROOT@/a.ts","old_string":"x","new_string":"y zzbannedzz"}}')"
check "Edit で消すだけ（old_string にある）" 0 "$(hook '{"tool_name":"Edit","tool_input":{"file_path":"@ROOT@/a.ts","old_string":"zzbannedzz","new_string":"理由"}}')"
check "MultiEdit の 2 つ目に禁止語" 2 "$(hook '{"tool_name":"MultiEdit","tool_input":{"file_path":"@ROOT@/a.ts","edits":[{"old_string":"a","new_string":"b"},{"old_string":"c","new_string":"mail qq.example.invalid"}]}}')"
check "正規表現として読む（. は [.] で 1 字だけ）" 0 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"qqXexampleXinvalid"}}')"
own_list='{"tool_name":"Write","tool_input":{"file_path":"@LIST@","content":"zzbannedzz"}}'
check "一覧そのものの編集は止めない" 0 "$(hook "$(printf '%s' "$own_list" | sed "s#@LIST@#$LIST#")")"
check "出どころの書き方（〜の指示）" 2 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"// 色は緑（オーナーの指示）"}}')"
check "出どころの書き方（〜の依頼）" 2 "$(hook '{"tool_name":"Edit","tool_input":{"file_path":"@ROOT@/a.rs","old_string":"x","new_string":"//! 誰かの依頼で足した"}}')"
check "日付だけの括弧" 2 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"// 直した（2026-12-25）"}}')"
check "日付に理由が続く括弧は通す" 0 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"// 直した（2026-12-25・Windows の既定の文字コードで落ちるため）"}}')"

check "リポの外のファイルは見ない（手元の記憶など）" 0 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"/elsewhere/note.md","content":"zzbannedzz の依頼"}}')"
check "git に入らない手元の記録は見ない" 0 "$(hook '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/.claude/roadmap.md","content":"zzbannedzz の依頼"}}')"

banned="$(printf '%s' '{"tool_name":"Write","tool_input":{"file_path":"@ROOT@/a.ts","content":"zzbannedzz"}}' | sed "s#@ROOT@#$ROOT#")"

# 一覧が無い席（外の貢献者）では止めない。CI が最終の検査になる。
check "一覧が無い" 0 "$(printf '%s' "$banned" | SSHBOARD_DENY_WORDS_FILE="$WORK/none.txt" sh "$HOOK" >/dev/null 2>&1; echo $?)"

# 止めたときに語そのものを言わない（画面や記録に写すと漏れ口になる）。
said="$(printf '%s' "$banned" | sh "$HOOK" 2>&1 >/dev/null)"
case "$said" in
  *zzbannedzz*) check "止めた理由に語を出さない" 0 1 ;;
  *) check "止めた理由に語を出さない" 0 0 ;;
esac

# commit の前（git に積んだ差分の、足した行だけ）。
repo="$WORK/repo"
git init -q "$repo"
git -C "$repo" config user.email t@example.com
git -C "$repo" config user.name t
printf 'zzbannedzz\n' > "$repo/old.txt"
git -C "$repo" add old.txt
git -C "$repo" commit -qm init
printf 'clean\n' > "$repo/new.txt"
git -C "$repo" add new.txt
check "積んだ差分に禁止語なし（前からある行は見ない）" 0 "$(cd "$repo" && sh "$HOOK" --staged >/dev/null 2>&1; echo $?)"
printf 'add zzbannedzz\n' > "$repo/bad.txt"
git -C "$repo" add bad.txt
check "積んだ差分に禁止語" 1 "$(cd "$repo" && sh "$HOOK" --staged >/dev/null 2>&1; echo $?)"

git -C "$repo" reset -q bad.txt

# commit の文。積んだ差分（new.txt・コメント無し）と合わせて見る。
msg() {
  printf "$1" > "$WORK/msg"
  (cd "$repo" && sh "$HOOK" --message-file "$WORK/msg" >/dev/null 2>&1; echo $?)
}
check "commit の文に禁止語" 1 "$(msg 'fix: zzbannedzz の件\n\n落ちるため直す。\n')"
check "commit の文に出どころ（〜の指示）" 1 "$(msg 'fix: 色を直す\n\nオーナーの指示で直す。\n')"
check "題だけの commit の文" 1 "$(msg 'fix: 色を直す\n')"
check "題と署名だけ（署名は本文に数えない）" 1 "$(msg 'fix: 色を直す\n\nCo-Authored-By: x <noreply@example.com>\n')"
check "理由のある commit の文" 0 "$(msg 'fix: 色を直す\n\n字と地の対比が足りず、読めなかったため。\n# zzbannedzz（コメント行は message に残らない）\n')"

# 足したコメントには、1 つごとに「なぜ要るか」を 1 行。
printf 'let a = 1;\n// 1 つ目のコメント\n// 同じ塊の 2 行目\nlet b = 2;\n/* 2 つ目のコメント */\n' > "$repo/code.rs"
printf 'x = 1\n' > "$repo/doc.md"
git -C "$repo" add code.rs doc.md
check "コメントを足したのに意図の節が無い" 1 "$(msg 'feat: 足す\n\n要るため。\n')"
check "意図の節の行が足りない" 1 "$(msg 'feat: 足す\n\n要るため。\n\nコメントの意図:\n- code.rs の 1 つ目 → 順番を変えると壊れるため\n')"
check "意図の節の行が合う" 0 "$(msg 'feat: 足す\n\n要るため。\n\nコメントの意図:\n- code.rs の 1 つ目 → 順番を変えると壊れるため\n- code.rs の 2 つ目 → 外の仕様で 0 を返すため\n')"

echo "deny-words: 通った ${pass}・落ちた ${fail}"
[ "$fail" -eq 0 ]
