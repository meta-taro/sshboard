#!/bin/sh
# **Linux で、アプリが立ち上がり、MCP の中継が答えるか**を、画面の無い X の上で確かめる。
#
#   sh tools/smoke-linux-app.sh <起動するもの> <期待する版>
#
# <起動するもの> は、建てた実行ファイル（target/debug/sshboard-desktop など）か、
# 配る AppImage。AppImage は FUSE の無い機械でも走るよう、展開して走らせます。
#
# やること
# 1. 使い捨ての HOME の下で、アプリを xvfb の上に起こす
# 2. 同じものを `--mcp-stdio-proxy`（AI のクライアントが繋ぐ口）で起こし、
#    initialize → about_sshboard を送る
# 3. 返事に <期待する版> が出れば通り。20 回（数分）試して出なければ落ち
#
# 接続は 1 本も作りません（接続一覧は空のまま）。人の設定にも触りません。
set -eu

app="${1:?起動するもの（実行ファイルか AppImage）を指してください}"
want="${2:?期待する版を渡してください}"
[ -x "$app" ] || { echo "::error::${app} は実行できません"; exit 1; }

work="$(mktemp -d)"
log="$work/app.log"
# 片付けで試験の結果を変えない。WebKitGTK が起こす文書の口（xdg-document-portal）は
# XDG_RUNTIME_DIR/doc を FUSE で掴むので、外してから消す。外せなくても結果は変えない。
cleanup() {
  status=$?
  [ -n "${pid:-}" ] && kill "$pid" 2>/dev/null || true
  fusermount -u "$work/run/doc" 2>/dev/null || true
  rm -rf "$work" 2>/dev/null || true
  exit "$status"
}
trap cleanup EXIT

# 人の設定と混ざらないよう、置き場所を全部この中へ向ける。
export HOME="$work/home"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
export XDG_CACHE_HOME="$HOME/.cache" XDG_RUNTIME_DIR="$work/run"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
# 既定の番号が CI の機械で塞がっていても試験が揺れないよう、離れた番号にする。
export SSHBOARD_MCP_PORT=38917
export APPIMAGE_EXTRACT_AND_RUN=1
# WebKitGTK が GPU を探して止まらないように（画面の無い機械）。
export WEBKIT_DISABLE_COMPOSITING_MODE=1 LIBGL_ALWAYS_SOFTWARE=1

xvfb-run -a dbus-run-session -- "$app" > "$log" 2>&1 &
pid=$!

# 中継は行を並べて送るので、**前の返事が戻るまで間を置く**（初期化より先に呼ばない）。
# 送り終えても少し開けておく —— 入力が閉じると、中継は返事を待たずに終わることがある。
requests() {
  echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"sshboard-smoke","version":"0"}}}'
  sleep 2
  echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  sleep 1
  echo '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"about_sshboard","arguments":{}}}'
  sleep 4
}

# 本体がまだ立っていない間、中継は「本体が居ない」旨の代わりの返事を返す。
# だから版が出るまで繰り返し、最後の返事を落ちたときに見せる。
reply=""
i=0
while [ "$i" -lt 20 ]; do
  i=$((i + 1))
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "::error::アプリが立ち上がってすぐ終わりました"
    cat "$log"
    exit 1
  fi
  reply="$(requests | timeout 15 "$app" --mcp-stdio-proxy 2>&1 || true)"
  case "$reply" in
    *'"id":2'*"$want"*)
      echo "立ち上がり、MCP の中継が about_sshboard に ${want} で答えました（${i} 回目）"
      exit 0 ;;
  esac
  sleep 2
done

echo "::error::繰り返しても、MCP の中継が about_sshboard に ${want} で答えませんでした"
echo "--- 最後の返事"
printf '%s\n' "$reply" | head -c 3000
echo "--- アプリの出力"
cat "$log"
exit 1
