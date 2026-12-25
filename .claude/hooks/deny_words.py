#!/usr/bin/env python3
"""公開リポへ、人の名前・社内の呼び名・「誰が言ったか」を書かせない。

このリポは誰でも読め、commit の文は履歴を書き換えない限り消えない。
書いてから見つけるのでは遅いので、書く手前の 3 か所で止める。

    （標準入力に Claude Code の PreToolUse の JSON）  書き込む中身を見る。当たれば 2 で終わる
    --staged                                       git に積んだ差分の、足した行を見る
    --message-file <path>                          commit の文を見る（積んだ差分のコメントと合わせて）

禁止語の一覧はリポの外（既定 ~/.claude/deny-words.txt・1 行 1 語・grep -E の正規表現）。
一覧そのものが人の名前なので、リポに入れない。一覧が無い席（外の貢献者）では語を見ず、
CI が最終の検査になる。止めたときも語そのものは出さない（画面や記録へ写すと漏れ口になる）。
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIST = Path(os.environ.get("SSHBOARD_DENY_WORDS_FILE") or Path.home() / ".claude" / "deny-words.txt")

# 「誰が言ったか」は理由にならない。理由を書けば、出どころは要らない。
SOURCE = re.compile(r"の(指示|依頼|要望|指摘)")
# 日付だけの括弧は、履歴を書いているだけ（履歴は commit の文が持つ）。
DATE_ONLY = re.compile(r"[（(]\d{4}-\d{2}-\d{2}[）)]")

# この検査の決まりそのものを書いたファイル。決まりの語（「〜の指示」など）を例として持つので外す。
EXEMPT = {
    ".claude/hooks/deny_words.py",
    ".claude/hooks/deny-words.sh",
    "tools/test-deny-words.sh",
}

SLASH = {".rs", ".ts", ".js", ".mjs", ".cjs", ".svelte", ".css", ".scss", ".go", ".swift", ".kt", ".java", ".c", ".h"}
HASH = {".sh", ".py", ".yml", ".yaml", ".toml", ".rb", ""}
MARKUP = {".html", ".svelte", ".xml", ".svg"}
TRAILER = re.compile(r"^[A-Z][A-Za-z-]+: ")
INTENT_HEAD = "コメントの意図:"


def deny_words():
    if not LIST.is_file():
        return []
    words = []
    for n, line in enumerate(LIST.read_text(encoding="utf-8").splitlines(), 1):
        if line.strip():
            words.append((n, re.compile(line.strip())))
    return words


def problems(text):
    """当たった決まりを、語を出さずに返す。"""
    found = [f"禁止語の一覧の {n} 行目" for n, rx in deny_words() if rx.search(text)]
    if SOURCE.search(text):
        found.append("出どころの書き方（「〜の指示」「〜の依頼」など）。誰が言ったかでなく、なぜ要るかを書く")
    if DATE_ONLY.search(text):
        found.append("日付だけの括弧。いつ直したかは commit の文が持つ。理由が無ければ括弧ごと要らない")
    return found


def watched(path):
    """このリポの、git に入りうるファイルか。手元の記録や記憶は見ない。"""
    try:
        rel = Path(path).resolve().relative_to(ROOT)
    except ValueError:
        return False
    if rel.as_posix() in EXEMPT:
        return False
    ignored = subprocess.run(["git", "-C", str(ROOT), "check-ignore", "-q", str(rel)], capture_output=True)
    return ignored.returncode != 0


def from_tool():
    event = json.loads(sys.stdin.buffer.read().decode("utf-8"))
    given = event.get("tool_input") or {}
    if not watched(given.get("file_path", "")):
        return 0
    texts = [given.get("content", ""), given.get("new_string", "")]
    texts += [e.get("new_string", "") for e in given.get("edits") or []]
    found = problems("\n".join(t for t in texts if t))
    if not found:
        return 0
    print("公開リポへ書けない中身です：", file=sys.stderr)
    for f in found:
        print(f"- {f}", file=sys.stderr)
    return 2


def staged_lines():
    """積んだ差分の (ファイル, 足した行 or None) を順に返す。None は塊の切れ目。"""
    out = subprocess.run(
        ["git", "diff", "--cached", "-U0", "--no-color"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=True,
    ).stdout
    path = None
    for line in out.splitlines():
        if line.startswith("+++ "):
            path = line[6:] if line.startswith("+++ b/") else None
        elif line.startswith("@@"):
            yield path, None
        elif line.startswith("+") and path:
            yield path, line[1:]


def from_staged():
    bad = []
    for path, line in staged_lines():
        if line is None or path in EXEMPT:
            continue
        for f in problems(line):
            bad.append(f"{path}: {f}")
    for b in sorted(set(bad)):
        print(f"NG {b}", file=sys.stderr)
    if bad:
        print("commit の前に止めました。直して積み直してください。", file=sys.stderr)
    return 1 if bad else 0


def is_comment(path, line):
    ext = Path(path).suffix
    s = line.strip()
    if ext in SLASH and (s.startswith("//") or s.startswith("/*") or s.startswith("*")):
        return True
    if ext in HASH and s.startswith("#") and not s.startswith(("#!", "#[", "#{")):
        return True
    return ext in MARKUP and s.startswith("<!--")


def added_comments():
    """足したコメントの塊の数。続いたコメント行は 1 つに数える。"""
    count = 0
    inside = False
    for path, line in staged_lines():
        if line is None or path in EXEMPT:
            inside = False
            continue
        if is_comment(path, line):
            count += 0 if inside else 1
            inside = True
        else:
            inside = False
    return count


def from_message(path):
    text = Path(path).read_text(encoding="utf-8")
    lines = [l for l in text.splitlines() if not l.startswith("#")]
    bad = problems("\n".join(lines))
    body, intents, in_intent = [], 0, False
    for l in lines[1:]:
        if l.strip() == INTENT_HEAD:
            in_intent = True
        elif in_intent and l.startswith("- "):
            intents += 1
        elif l.strip() and not TRAILER.match(l):
            in_intent = False
            body.append(l)
    if not body:
        bad.append("本文がありません。何をしたかだけでなく、なぜ要るかを書く")
    wanted = added_comments()
    if intents < wanted:
        bad.append(
            f"足したコメントが {wanted} つ、「{INTENT_HEAD}」の行が {intents} つ。"
            "コメント 1 つごとに「どのファイルのどれ → なぜ要るか」を 1 行。言えないコメントは消す"
        )
    for b in bad:
        print(f"NG commit の文: {b}", file=sys.stderr)
    return 1 if bad else 0


def main():
    # Windows の既定の文字コード（cp1252）では、日本語を 1 字出した所で落ちる。
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    args = sys.argv[1:]
    if args[:1] == ["--staged"]:
        return from_staged()
    if args[:1] == ["--message-file"] and len(args) > 1:
        return from_message(args[1])
    return from_tool()


if __name__ == "__main__":
    sys.exit(main())
